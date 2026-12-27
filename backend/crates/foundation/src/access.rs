use super::*;
use sqlx::{Postgres, Transaction};
use subtle::ConstantTimeEq;
use utoipa::IntoParams;

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in=Query)]
pub(super) struct Page {
    page: Option<u32>,
    page_size: Option<u32>,
    q: Option<String>,
    space_id: Option<Uuid>,
    repo_id: Option<Uuid>,
    sort: Option<String>,
}
impl Page {
    // Query text and sort columns are compile-time constants. Bind all client values.
    pub(super) async fn list(
        &self,
        app: &App,
        uid: Uuid,
        sid: Option<Uuid>,
        rid: Option<Uuid>,
        query: &'static str,
    ) -> Reply {
        let size = i64::from(self.page_size.unwrap_or(20).clamp(1, 100));
        let offset = size * i64::from(self.page.unwrap_or(1).saturating_sub(1));
        let order = if self.sort.as_deref() == Some("asc") {
            "ASC"
        } else {
            "DESC"
        };
        let sql=format!("
            WITH args AS (SELECT $1::uuid uid,$2::uuid sid,$3::uuid rid,$4::text q), rows AS ({query})
                SELECT jsonb_build_object('items',coalesce((SELECT jsonb_agg(to_jsonb(p))
            FROM (SELECT *
            FROM rows
            ORDER BY created_at {order},id LIMIT $5 OFFSET $6) p),'[]'),'total',(SELECT count(*)
            FROM rows))
        ");
        Ok(Json(
            sqlx::query_scalar(&sql)
                .bind(uid)
                .bind(sid)
                .bind(rid)
                .bind(format!("%{}%", self.q.as_deref().unwrap_or_default()))
                .bind(size)
                .bind(offset)
                .fetch_one(&app.db)
                .await?,
        ))
    }
}

#[derive(Deserialize, ToSchema)]
struct SpaceInput {
    name: String,
}

#[derive(Deserialize, ToSchema)]
struct InvitationInput {
    email: String,
    role: String,
}

#[derive(Deserialize, ToSchema)]
struct Acceptance {
    token: String,
}

#[derive(Deserialize, ToSchema)]
struct Grant {
    role: String,
    active: bool,
    version: Option<i64>,
}

#[derive(Deserialize, ToSchema)]
struct Transfer {
    user_id: Uuid,
    version: Option<i64>,
}

#[derive(Deserialize, ToSchema)]
struct Matrix {
    role: String,
    permissions: Vec<String>,
    version: i64,
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in=Query)]
struct Preview {
    user_id: Option<Uuid>,
}

fn assignable(role: &str, owner: bool) -> bool {
    matches!(role, "reviewer" | "developer" | "observer") || (owner && role == "admin")
}

fn stale() -> ApiError {
    ApiError::conflict("状态已更新，请刷新后重试")
}

#[utoipa::path(
    get, path = "/api/v1/spaces",
    params(Page),
    responses((status = 200, body = SpaceInfoPage), (status = "default", body = Failure))
)]
async fn spaces(State(app): State<App>, user: User, Query(p): Query<Page>) -> Reply {
    p.list(
        &app,
        user.id,
        None,
        None,
        "
        SELECT s.id,s.kind,s.name,s.owner_id,s.version,s.created_at,m.role
        FROM args a,spaces s
        JOIN memberships m ON s.id=m.space_id
        WHERE m.user_id=a.uid AND m.active AND s.name ILIKE a.q
    ",
    )
    .await
}

#[utoipa::path(
    post, path = "/api/v1/spaces",
    request_body = SpaceInput,
    responses((status = 200, body = SpaceInfo), (status = "default", body = Failure))
)]
async fn create(
    State(app): State<App>,
    user: User,
    h: HeaderMap,
    Json(data): Json<SpaceInput>,
) -> Reply {
    let mut tx = app.db.begin().await?;
    let key = idempotency(&app, &h, user.id, "space")?;
    let id = auth::new_space(&mut tx, user.id, &data.name, "team", key).await?;
    tx.commit().await?;
    Ok(Json(
        json!({"id":id,"name":data.name.trim(),"kind":"team","owner_id":user.id,"role":"owner","version":1}),
    ))
}

fn idempotency(
    app: &App,
    h: &HeaderMap,
    uid: Uuid,
    context: &str,
) -> Result<Option<Uuid>, ApiError> {
    let Some(key) = h.get("idempotency-key") else {
        return Ok(None);
    };
    let bad = || ApiError::bad("Idempotency-Key 无效");
    let key = key.to_str().map_err(|_| bad())?;
    if key.is_empty() || key.len() > 128 {
        return Err(bad());
    }
    let digest = app.digest(&format!("{context}:{uid}"), key);
    Ok(Some(Uuid::parse_str(&digest[..32]).map_err(|_| bad())?))
}

#[utoipa::path(
    get, path = "/api/v1/spaces/{sid}/members",
    params(("sid" = Uuid, Path), Page),
    responses((status = 200, body = MemberInfoPage), (status = "default", body = Failure))
)]
async fn members(
    State(app): State<App>,
    user: User,
    Path(sid): Path<Uuid>,
    Query(p): Query<Page>,
) -> Reply {
    require_space(&app, user.id, sid, "view").await?;
    p.list(
        &app,
        user.id,
        Some(sid),
        None,
        "
        SELECT m.id,m.user_id,coalesce(u.email,'用户-' || left(u.id::text,8)) AS email,
               m.role,m.active,m.version,m.created_at
        FROM args a,memberships m
        JOIN users u ON u.id=m.user_id
        WHERE m.space_id=a.sid AND coalesce(u.email,'用户-' || left(u.id::text,8)) ILIKE a.q
    ",
    )
    .await
}

#[utoipa::path(
    get, path = "/api/v1/repos/{rid}/members",
    params(("rid" = Uuid, Path), Page),
    responses((status = 200, body = MemberInfoPage), (status = "default", body = Failure))
)]
async fn repo_members(
    State(app): State<App>,
    user: User,
    Path(rid): Path<Uuid>,
    Query(p): Query<Page>,
) -> Reply {
    let sid = require_repo(&app, user.id, rid, "view").await?;
    p.list(
        &app,
        user.id,
        Some(sid),
        Some(rid),
        "
        SELECT m.id,m.user_id,coalesce(u.email,'用户-' || left(u.id::text,8)) AS email,
               m.role,m.active,m.version,m.created_at
        FROM args a,repo_members m
        JOIN users u ON u.id=m.user_id
        WHERE m.repo_id=a.rid AND m.space_id=a.sid AND coalesce(u.email,'用户-' || left(u.id::text,8)) ILIKE a.q
    ",
    )
    .await
}

#[utoipa::path(
    get, path = "/api/v1/spaces/{sid}/invitations",
    params(("sid" = Uuid, Path), Page),
    responses((status = 200, body = InvitationInfoPage), (status = "default", body = Failure))
)]
async fn invitations(
    State(app): State<App>,
    user: User,
    Path(sid): Path<Uuid>,
    Query(p): Query<Page>,
) -> Reply {
    require_space(&app, user.id, sid, "invite").await?;
    p.list(
        &app,
        user.id,
        Some(sid),
        None,
        "
        SELECT i.id,i.email,i.role,i.inviter_id,i.created_at,i.expires_at,CASE WHEN i.used_at IS NOT
            NULL THEN 'accepted' WHEN i.revoked_at IS NOT NULL THEN 'revoked' WHEN
            i.expires_at<=now() OR i.attempts>=5 THEN 'expired' ELSE 'pending' END status
        FROM args a,invitations i
        WHERE i.space_id=a.sid AND i.email ILIKE a.q
    ",
    )
    .await
}

type Tx = Transaction<'static, Postgres>;
struct Scope {
    sid: Uuid,
    rid: Option<Uuid>,
    actor: Uuid,
    role: String,
    team: bool,
    version: i64,
}
impl Scope {
    // Serialize space and repo membership edits, then re-read the actor's grant.
    async fn lock(tx: &mut Tx, actor: Uuid, id: Uuid, repo: bool) -> Result<Self, ApiError> {
        let (sid, team, version): (Uuid, bool, i64) = if repo {
            sqlx::query_as(
                "
                SELECT s.id,r.mode='team',r.version
                FROM spaces s
                JOIN repositories r ON r.space_id=s.id
                WHERE r.id=$1
                FOR UPDATE OF s,r
            ",
            )
            .bind(id)
            .fetch_optional(&mut **tx)
            .await?
            .ok_or_else(denied)?
        } else {
            sqlx::query_as("SELECT id,kind='team',version FROM spaces WHERE id=$1 FOR UPDATE")
                .bind(id)
                .fetch_optional(&mut **tx)
                .await?
                .ok_or_else(denied)?
        };
        let rid = repo.then_some(id);
        let role=sqlx::query_scalar("
            SELECT CASE WHEN $3::uuid IS NULL THEN m.role ELSE rm.role END
            FROM memberships m
            LEFT JOIN repo_members rm ON rm.space_id=m.space_id AND rm.user_id=m.user_id AND
                rm.repo_id=$3 AND rm.active
            WHERE m.space_id=$1 AND m.user_id=$2 AND m.active AND ($3 IS NULL OR rm.role IS NOT NULL)
        ")
 .bind(sid).bind(actor).bind(rid).fetch_optional(&mut **tx).await?.ok_or_else(denied)?;
        Ok(Self {
            sid,
            rid,
            actor,
            role,
            team,
            version,
        })
    }
    async fn log(&self, tx: &mut Tx, action: &str, detail: Value) -> Result<(), ApiError> {
        audit(tx, self.sid, self.rid, Some(self.actor), action, detail).await
    }
    async fn refuse(&self, mut tx: Tx, detail: Value) -> Reply {
        self.log(&mut tx, "authorization.denied", detail).await?;
        tx.commit().await?;
        Err(denied())
    }
    fn owner(&self) -> bool {
        self.role == "owner"
    }
}

#[utoipa::path(
    post, path = "/api/v1/spaces/{sid}/invitations",
    params(("sid" = Uuid, Path)),
    request_body = InvitationInput,
    responses((status = 200, body = InvitationInfo), (status = "default", body = Failure))
)]
async fn invite(
    State(app): State<App>,
    user: User,
    Path(sid): Path<Uuid>,
    h: HeaderMap,
    Json(data): Json<InvitationInput>,
) -> Reply {
    let email = auth::normalize(&data.email)?;
    auth::limit(&app, "invitation", &user.id.to_string(), 50, 3600).await?;
    let mut tx = app.db.begin().await?;
    let scope = Scope::lock(&mut tx, user.id, sid, false).await?;
    if !scope.team
        || !(scope.owner() || scope.role == "admin")
        || !assignable(&data.role, scope.owner())
        || email == user.email
    {
        return scope
            .refuse(tx, json!({"operation":"invite","role":data.role}))
            .await;
    }
    let key = idempotency(&app, &h, user.id, &sid.to_string())?;
    if let Some(prev) = sqlx::query_scalar(
        "
        SELECT jsonb_build_object('id',id,'email',email,'role',role,'expires_at',expires_at)
        FROM invitations
        WHERE id=$1 AND space_id=$2 AND email=$3 AND role=$4
    ",
    )
    .bind(key)
    .bind(sid)
    .bind(&email)
    .bind(&data.role)
    .fetch_optional(&mut *tx)
    .await?
    {
        return Ok(Json(prev));
    }
    if sqlx::query(
        "
        SELECT 1
        FROM memberships m
        JOIN users u ON u.id=m.user_id
        WHERE m.space_id=$1 AND m.active AND u.email=$2
    ",
    )
    .bind(sid)
    .bind(&email)
    .fetch_optional(&mut *tx)
    .await?
    .is_some()
    {
        return Err(ApiError::conflict("已经是空间成员"));
    }
    sqlx::query(
        "
        UPDATE invitations SET revoked_at=now(),updated_at=now()
        WHERE space_id=$1 AND email=$2 AND used_at IS NULL AND revoked_at IS NULL AND
            (expires_at<=now() OR attempts>=5)
    ",
    )
    .bind(sid)
    .bind(&email)
    .execute(&mut *tx)
    .await?;
    let token = random();
    let id = key.unwrap_or_else(Uuid::new_v4);
    let item: Value = sqlx::query_scalar(
        "
        INSERT INTO invitations(id,space_id,email,role,inviter_id,digest,expires_at)
            VALUES($1,$2,$3,$4,$5,$6,now()+interval '48 hours')
        RETURNING jsonb_build_object('id',id,'email',email,'role',role,'expires_at',expires_at)
    ",
    )
    .bind(id)
    .bind(sid)
    .bind(&email)
    .bind(data.role)
    .bind(user.id)
    .bind(app.digest("invitation", &token))
    .fetch_one(&mut *tx)
    .await?;
    scope
        .log(&mut tx, "invitation.created", json!({"invitation_id":id}))
        .await?;
    tx.commit().await?;
    let body = format!(
        "您收到 ReviewHub 团队邀请，请在 48 小时内用收件邮箱登录并接受邀请。\n{}/?invite_id={id}#invite_token={token}",
        app.public_url
    );
    if let Err(err) = auth::mail(&app, &email, "ReviewHub 团队邀请", body).await {
        sqlx::query(
            "
            UPDATE invitations SET revoked_at=now(),updated_at=now()
            WHERE id=$1 AND used_at IS NULL
        ",
        )
        .bind(id)
        .execute(&app.db)
        .await?;
        return Err(err);
    }
    Ok(Json(item))
}

#[utoipa::path(
    delete, path = "/api/v1/spaces/{sid}/invitations/{id}",
    params(("sid" = Uuid, Path), ("id" = Uuid, Path)),
    responses((status = 200, body = Success), (status = "default", body = Failure))
)]
async fn revoke(State(app): State<App>, user: User, Path((sid, id)): Path<(Uuid, Uuid)>) -> Reply {
    let mut tx = app.db.begin().await?;
    let scope = Scope::lock(&mut tx, user.id, sid, false).await?;
    if !matches!(scope.role.as_str(), "owner" | "admin") {
        return scope.refuse(tx, json!({"operation":"revoke"})).await;
    }
    sqlx::query(
        "
        UPDATE invitations SET revoked_at=now(),updated_at=now()
        WHERE space_id=$1 AND id=$2 AND used_at IS NULL AND revoked_at IS NULL AND (role<>'admin' OR
            $3)
        RETURNING id
    ",
    )
    .bind(sid)
    .bind(id)
    .bind(scope.owner())
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(stale)?;
    scope
        .log(&mut tx, "invitation.revoked", json!({"invitation_id":id}))
        .await?;
    tx.commit().await?;
    ok()
}

#[utoipa::path(
    post, path = "/api/v1/invitations/{id}/accept",
    params(("id" = Uuid, Path)),
    request_body = Acceptance,
    responses((status = 200, body = Joined), (status = "default", body = Failure))
)]
async fn accept(
    State(app): State<App>,
    user: User,
    Path(id): Path<Uuid>,
    Json(data): Json<Acceptance>,
) -> Reply {
    if user.email.is_empty() {
        return Err(denied());
    }
    auth::limit(&app, "accept", &user.id.to_string(), 25, 600).await?;
    let mut tx = app.db.begin().await?;
    let sid: Uuid = sqlx::query_scalar(
        "
        SELECT s.id
        FROM invitations i
        JOIN spaces s ON s.id=i.space_id
        WHERE i.id=$1 AND i.email=$2 AND s.kind='team'
        FOR UPDATE OF s
    ",
    )
    .bind(id)
    .bind(&user.email)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(denied)?;
    let (role, digest): (String, String) = sqlx::query_as(
        "
        SELECT i.role,i.digest
        FROM invitations i
        JOIN memberships m ON m.space_id=i.space_id AND m.user_id=i.inviter_id
        WHERE i.id=$1 AND m.active AND (m.role='owner' OR (m.role='admin' AND i.role<>'admin')) AND
            i.used_at IS NULL AND i.revoked_at IS NULL AND i.attempts<5 AND
            i.expires_at>clock_timestamp()
        FOR UPDATE OF i
    ",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(stale)?;
    if !bool::from(
        digest
            .as_bytes()
            .ct_eq(app.digest("invitation", &data.token).as_bytes()),
    ) {
        sqlx::query("UPDATE invitations SET attempts=attempts+1,updated_at=now() WHERE id=$1")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        return Err(denied());
    }
    sqlx::query(
        "
        INSERT INTO memberships(space_id,user_id,role) VALUES($1,$2,$3)
        ON CONFLICT(space_id,user_id) DO UPDATE SET
            role=excluded.role,active=true,version=memberships.version+1,updated_at=now()
        WHERE NOT memberships.active AND memberships.role NOT IN ('owner','admin')
        RETURNING id
    ",
    )
    .bind(sid)
    .bind(user.id)
    .bind(role)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(stale)?;
    sqlx::query("UPDATE invitations SET used_at=now(),updated_at=now() WHERE id=$1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    audit(
        &mut tx,
        sid,
        None,
        Some(user.id),
        "invitation.accepted",
        json!({"invitation_id":id}),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(json!({"space_id":sid})))
}

#[utoipa::path(
    put, path = "/api/v1/spaces/{sid}/members/{uid}",
    params(("sid" = Uuid, Path), ("uid" = Uuid, Path)),
    request_body = Grant,
    responses((status = 200, body = MemberInfo), (status = "default", body = Failure))
)]
async fn space_grant(
    State(app): State<App>,
    user: User,
    Path((id, uid)): Path<(Uuid, Uuid)>,
    Json(data): Json<Grant>,
) -> Reply {
    grant(app, user, id, uid, false, data).await
}

#[utoipa::path(
    put, path = "/api/v1/repos/{rid}/members/{uid}",
    params(("rid" = Uuid, Path), ("uid" = Uuid, Path)),
    request_body = Grant,
    responses((status = 200, body = MemberInfo), (status = "default", body = Failure))
)]
async fn repo_grant(
    State(app): State<App>,
    user: User,
    Path((id, uid)): Path<(Uuid, Uuid)>,
    Json(data): Json<Grant>,
) -> Reply {
    grant(app, user, id, uid, true, data).await
}

async fn grant(app: App, user: User, id: Uuid, uid: Uuid, repo: bool, data: Grant) -> Reply {
    let mut tx = app.db.begin().await?;
    let s = Scope::lock(&mut tx, user.id, id, repo).await?;
    let current: Option<(String, i64)> = if repo {
        sqlx::query_as(
            "
                SELECT role,version
                FROM repo_members
                WHERE repo_id=$1 AND user_id=$2
                FOR UPDATE
            ",
        )
        .bind(id)
        .bind(uid)
        .fetch_optional(&mut *tx)
        .await?
    } else {
        sqlx::query_as(
            "
                SELECT role,version
                FROM memberships
                WHERE space_id=$1 AND user_id=$2
                FOR UPDATE
            ",
        )
        .bind(id)
        .bind(uid)
        .fetch_optional(&mut *tx)
        .await?
    };
    let detail = json!({"target":uid,"role":data.role,"active":data.active,"previous":current.as_ref().map(|v|&v.0)});
    // Non-owners may only delegate ordinary, unmodified roles.
    let can_assign: bool = sqlx::query_scalar(
        "
        SELECT rh_can($1,$2,'invite') AND NOT EXISTS(SELECT 1
        FROM role_permissions
        WHERE repo_id=$1 AND role IN ($3,$4))
    ",
    )
    .bind(s.rid)
    .bind(&s.role)
    .bind(&data.role)
    .bind(current.as_ref().map(|v| &v.0))
    .fetch_one(&mut *tx)
    .await?;
    if !s.team
        || user.id == uid
        || (!s.owner() && !can_assign)
        || !assignable(&data.role, s.owner())
        || current
            .as_ref()
            .is_some_and(|(role, _)| !assignable(role, s.owner()))
    {
        return s.refuse(tx, detail).await;
    }
    if data
        .version
        .is_some_and(|v| v != current.as_ref().map_or(0, |c| c.1))
    {
        return Err(stale());
    }
    let result: Value = if repo {
        sqlx::query_scalar("
            INSERT INTO repo_members(space_id,repo_id,user_id,role,active) SELECT $1,$2,$3,$4,$5
            FROM memberships m
            JOIN users u ON u.id=m.user_id
            WHERE m.user_id=$3 AND m.space_id=$1 AND m.active AND u.active AND u.verified_at IS NOT NULL
            ON CONFLICT(repo_id,user_id) DO UPDATE SET
                role=excluded.role,active=excluded.active,version=repo_members.version+1,updated_at=now()
            RETURNING jsonb_build_object('user_id',user_id,'role',role,'active',active,'version',version)
        ")
 .bind(s.sid).bind(id).bind(uid).bind(&data.role).bind(data.active).fetch_optional(&mut *tx).await?.ok_or_else(denied)?
    } else {
        if !data.active {
            if sqlx::query("
                SELECT 1
                FROM repo_members
                WHERE space_id=$1 AND user_id=$2 AND active AND (role='owner' OR (role='admin' AND NOT $3))
            ")
 .bind(id).bind(uid).bind(s.owner()).fetch_optional(&mut *tx).await?.is_some(){
 return s.refuse(tx,detail).await;
 }
            sqlx::query(
                "
                UPDATE repo_members SET active=false,version=version+1,updated_at=now()
                WHERE space_id=$1 AND user_id=$2 AND active
            ",
            )
            .bind(id)
            .bind(uid)
            .execute(&mut *tx)
            .await?;
        }
        if !data.active || !matches!(data.role.as_str(), "owner" | "admin") {
            sqlx::query(
                "
                UPDATE invitations SET revoked_at=now(),updated_at=now()
                WHERE space_id=$1 AND inviter_id=$2 AND revoked_at IS NULL AND used_at IS NULL
            ",
            )
            .bind(id)
            .bind(uid)
            .execute(&mut *tx)
            .await?;
        }
        sqlx::query_scalar("
            UPDATE memberships SET role=$3,active=$4,version=version+1,updated_at=now()
            WHERE space_id=$1 AND user_id=$2
            RETURNING jsonb_build_object('user_id',user_id,'role',role,'active',active,'version',version)
        ")
 .bind(id).bind(uid).bind(&data.role).bind(data.active).fetch_optional(&mut *tx).await?.ok_or_else(denied)?
    };
    s.log(&mut tx, "member.changed", detail).await?;
    tx.commit().await?;
    Ok(Json(result))
}

#[utoipa::path(
    post, path = "/api/v1/spaces/{sid}/transfer",
    params(("sid" = Uuid, Path)),
    request_body = Transfer,
    responses((status = 200, body = Transferred), (status = "default", body = Failure))
)]
async fn space_transfer(
    State(app): State<App>,
    user: User,
    Path(id): Path<Uuid>,
    Json(data): Json<Transfer>,
) -> Reply {
    transfer(app, user, id, false, data).await
}

#[utoipa::path(
    post, path = "/api/v1/repos/{rid}/transfer",
    params(("rid" = Uuid, Path)),
    request_body = Transfer,
    responses((status = 200, body = Transferred), (status = "default", body = Failure))
)]
async fn repo_transfer(
    State(app): State<App>,
    user: User,
    Path(id): Path<Uuid>,
    Json(data): Json<Transfer>,
) -> Reply {
    transfer(app, user, id, true, data).await
}

async fn transfer(app: App, user: User, id: Uuid, repo: bool, data: Transfer) -> Reply {
    let uid = data.user_id;
    let mut tx = app.db.begin().await?;
    let s = Scope::lock(&mut tx, user.id, id, repo).await?;
    if !s.owner() || !s.team || uid == user.id {
        return s
            .refuse(tx, json!({"operation":"transfer","target":uid}))
            .await;
    }
    if data.version.is_some_and(|v| v != s.version) {
        return Err(stale());
    }
    sqlx::query(
        "
        SELECT u.id
        FROM users u
        JOIN memberships m ON m.user_id=u.id
        WHERE m.space_id=$1 AND u.id=$2 AND u.active AND u.verified_at IS NOT NULL AND m.active
        FOR UPDATE OF m
    ",
    )
    .bind(s.sid)
    .bind(uid)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(denied)?;
    let (grants, key, table) = if repo {
        ("repo_members", "repo_id", "repositories")
    } else {
        ("memberships", "space_id", "spaces")
    };
    let sql = format!(
        "
            UPDATE {grants} SET role=$3,version=version+1,updated_at=now()
            WHERE {key}=$1 AND user_id=$2 AND active
            RETURNING id
        "
    );
    for (target, role) in [(user.id, "admin"), (uid, "owner")] {
        sqlx::query(&sql)
            .bind(id)
            .bind(target)
            .bind(role)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(denied)?;
    }
    let version: i64 = sqlx::query_scalar(&format!(
        "
        UPDATE {table} SET owner_id=$2,version=version+1,updated_at=now()
        WHERE id=$1 AND owner_id=$3
        RETURNING version
    "
    ))
    .bind(id)
    .bind(uid)
    .bind(user.id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(stale)?;
    s.log(&mut tx, "ownership.transferred", json!({"new_owner":uid}))
        .await?;
    tx.commit().await?;
    Ok(Json(json!({"owner_id":uid,"version":version})))
}

#[utoipa::path(
    get, path = "/api/v1/repos/{rid}/roles",
    params(("rid" = Uuid, Path)),
    responses((status = 200, body = RoleList), (status = "default", body = Failure))
)]
async fn roles(State(app): State<App>, user: User, Path(id): Path<Uuid>) -> Reply {
    require_repo(&app, user.id, id, "view").await?;
    Ok(Json(sqlx::query_scalar("
        SELECT
            jsonb_build_object('items',jsonb_agg(jsonb_build_object('role',r,'permissions',rh_permissions($1,r))),'total',count(*),'version',(SELECT
            version
        FROM repositories
        WHERE id=$1))
        FROM unnest(ARRAY['owner','admin','reviewer','developer','observer']) r
    ")
 .bind(id).fetch_one(&app.db).await?))
}

#[utoipa::path(
    put, path = "/api/v1/repos/{rid}/roles",
    params(("rid" = Uuid, Path)),
    request_body = Matrix,
    responses((status = 200, body = Matrix), (status = "default", body = Failure))
)]
async fn change_roles(
    State(app): State<App>,
    user: User,
    Path(id): Path<Uuid>,
    Json(data): Json<Matrix>,
) -> Reply {
    let mut tx = app.db.begin().await?;
    let s = Scope::lock(&mut tx, user.id, id, true).await?;
    if !s.owner() || !s.team || !assignable(&data.role, true) {
        return s
            .refuse(tx, json!({"operation":"change_roles","role":data.role}))
            .await;
    }
    if data.version != s.version {
        return Err(stale());
    }
    if data.permissions.len() > 8
        || data
            .permissions
            .iter()
            .any(|p| p == "owner" || (p == "invite" && data.role != "admin"))
    {
        return s
            .refuse(tx, json!({"operation":"delegate_privileged_role"}))
            .await;
    }
    sqlx::query(
        "
        INSERT INTO role_permissions(space_id,repo_id,role,permissions) VALUES($1,$2,$3,$4)
        ON CONFLICT(repo_id,role) DO UPDATE SET permissions=excluded.permissions,updated_at=now()
    ",
    )
    .bind(s.sid)
    .bind(id)
    .bind(&data.role)
    .bind(&data.permissions)
    .execute(&mut *tx)
    .await?;
    // Trigger the same invalidation used by direct membership changes.
    sqlx::query(
        "
        UPDATE repo_members SET role=role,updated_at=now(),version=version+1
        WHERE repo_id=$1 AND role=$2
    ",
    )
    .bind(id)
    .bind(&data.role)
    .execute(&mut *tx)
    .await?;
    sqlx::query("UPDATE repositories SET version=version+1,updated_at=now() WHERE id=$1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    s.log(
        &mut tx,
        "roles.changed",
        json!({"role":data.role,"permissions":data.permissions}),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(
        json!({"role":data.role,"permissions":data.permissions,"version":s.version+1}),
    ))
}

#[utoipa::path(
    get, path = "/api/v1/repos/{rid}/effective-permissions",
    params(("rid" = Uuid, Path), Preview),
    responses((status = 200, body = Effective), (status = "default", body = Failure))
)]
async fn preview(
    State(app): State<App>,
    user: User,
    Path(id): Path<Uuid>,
    Query(data): Query<Preview>,
) -> Reply {
    let uid = data.user_id.unwrap_or(user.id);
    require_repo(
        &app,
        user.id,
        id,
        if uid == user.id { "view" } else { "invite" },
    )
    .await?;
    require_repo(&app, uid, id, "view").await?;
    Ok(Json(sqlx::query_scalar("
        SELECT
            jsonb_build_object('role',role,'user_id',user_id,'permissions',rh_permissions(repo_id,role))
        FROM repo_members
        WHERE repo_id=$1 AND user_id=$2 AND active
    ")
 .bind(id).bind(uid).fetch_optional(&app.db).await?.ok_or_else(denied)?))
}

#[utoipa::path(
    get, path = "/api/v1/audit-events",
    params(Page),
    responses((status = 200, body = AuditEventPage), (status = "default", body = Failure))
)]
async fn logs(State(app): State<App>, user: User, Query(p): Query<Page>) -> Reply {
    if let Some(rid) = p.repo_id {
        let sid = require_repo(&app, user.id, rid, "audit").await?;
        if p.space_id.is_some_and(|s| s != sid) {
            return Err(denied());
        }
    } else if let Some(sid) = p.space_id {
        require_space(&app, user.id, sid, "audit").await?;
    }
    p.list(&app,user.id,p.space_id,p.repo_id,"
        SELECT e.id,e.space_id,e.repo_id,e.user_id,e.action,e.detail,e.trace_id,e.created_at
        FROM args a,audit_events e
        JOIN memberships m ON e.space_id=m.space_id
        LEFT JOIN repo_members rm ON rm.space_id=e.space_id AND rm.repo_id=e.repo_id AND
            rm.user_id=m.user_id
        LEFT JOIN repositories r ON r.id=e.repo_id AND r.space_id=e.space_id
        WHERE m.user_id=a.uid AND m.active AND (a.sid IS NULL OR e.space_id=a.sid) AND (a.rid IS NULL
            OR e.repo_id=a.rid) AND e.action ILIKE a.q AND ((e.repo_id IS NULL AND
            rh_can(NULL,m.role,'audit')) OR (rm.active AND (r.mode='team' OR r.owner_id=a.uid) AND
            rh_can(e.repo_id,rm.role,'audit')))
    ").await
}

#[utoipa::path(
    get, path = "/api/v1/notifications",
    params(Page),
    responses((status = 200, body = NoticePage), (status = "default", body = Failure))
)]
async fn notices(State(app): State<App>, user: User, Query(p): Query<Page>) -> Reply {
    p.list(&app,user.id,p.space_id,p.repo_id,"
        SELECT n.id,n.space_id,n.repo_id,n.action,n.event_id,n.created_at,n.read_at
        FROM args a,notifications n
        JOIN memberships m ON n.space_id=m.space_id AND n.user_id=m.user_id
        LEFT JOIN repo_members rm ON rm.space_id=n.space_id AND rm.repo_id=n.repo_id AND
            rm.user_id=n.user_id
        LEFT JOIN repositories r ON r.id=n.repo_id AND r.space_id=n.space_id
        WHERE n.user_id=a.uid AND m.active AND (a.sid IS NULL OR n.space_id=a.sid) AND (a.rid IS NULL
            OR n.repo_id=a.rid) AND n.action ILIKE a.q AND (n.repo_id IS NULL OR (rm.active AND
            (r.mode='team' OR r.owner_id=a.uid)))
    ").await
}

#[utoipa::path(
    post, path = "/api/v1/notifications/{id}/read",
    params(("id" = Uuid, Path)),
    responses((status = 200, body = Success), (status = "default", body = Failure))
)]
async fn read(State(app): State<App>, user: User, Path(id): Path<Uuid>) -> Reply {
    sqlx::query(
        "
        UPDATE notifications SET read_at=coalesce(read_at,now()),updated_at=now()
        WHERE id=$1 AND user_id=$2
        RETURNING id
    ",
    )
    .bind(id)
    .bind(user.id)
    .fetch_optional(&app.db)
    .await?
    .ok_or_else(denied)?;
    ok()
}

#[utoipa::path(
    get, path = "/api/v1/me/invitations",
    params(Page),
    responses((status = 200, body = InvitationInfoPage), (status = "default", body = Failure))
)]
async fn inbox(State(app): State<App>, user: User, Query(p): Query<Page>) -> Reply {
    p.list(
        &app,
        user.id,
        None,
        None,
        "
        SELECT i.id,i.space_id,s.name,i.email,i.role,i.expires_at,i.created_at,'pending' AS status
        FROM args a
        JOIN users u ON u.id=a.uid
        JOIN invitations i ON i.email=u.email
        JOIN spaces s ON s.id=i.space_id
        WHERE i.used_at IS NULL AND i.revoked_at IS NULL AND i.expires_at>now() AND i.attempts<5 AND
            s.name ILIKE a.q
    ",
    )
    .await
}
pub(super) fn routes() -> Router<App> {
    Router::new()
        .route("/spaces", get(spaces).post(create))
        .route("/me/invitations", get(inbox))
        .route("/spaces/{sid}/members", get(members))
        .route("/spaces/{sid}/members/{uid}", put(space_grant))
        .route("/spaces/{sid}/invitations", get(invitations).post(invite))
        .route("/spaces/{sid}/invitations/{id}", delete(revoke))
        .route("/invitations/{id}/accept", post(accept))
        .route("/spaces/{sid}/transfer", post(space_transfer))
        .route("/repos/{rid}/members", get(repo_members))
        .route("/repos/{rid}/members/{uid}", put(repo_grant))
        .route("/repos/{rid}/roles", get(roles).put(change_roles))
        .route("/repos/{rid}/transfer", post(repo_transfer))
        .route("/repos/{rid}/effective-permissions", get(preview))
        .route("/audit-events", get(logs))
        .route("/notifications", get(notices))
        .route("/notifications/{id}/read", post(read))
}
pub(super) fn openapi() -> utoipa::openapi::OpenApi {
    use utoipa::OpenApi;
    #[derive(OpenApi)]
    #[openapi(
        paths(
            spaces,
            create,
            members,
            repo_members,
            invitations,
            inbox,
            invite,
            revoke,
            accept,
            space_grant,
            repo_grant,
            space_transfer,
            repo_transfer,
            roles,
            change_roles,
            preview,
            logs,
            notices,
            read
        ),
        components(schemas(SpaceInput, InvitationInput, Acceptance, Grant, Transfer, Matrix))
    )]
    struct Doc;
    Doc::openapi()
}
