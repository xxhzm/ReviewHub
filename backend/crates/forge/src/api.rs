use crate::{
    install::{self, Binding},
    provider::{GitProfile, GitProviders},
    remote::*,
};
use axum::{
    Json, Router,
    extract::{Path, Query, State},
    routing::{get, post},
};
use foundation::{ApiError as Error, App, User, audit, enqueue, require_repo, require_space};
use serde::Deserialize;
use serde_json::{Value, json};
use utoipa::{IntoParams, OpenApi, ToSchema};
use uuid::Uuid;

type Response = Result<Json<Value>, Error>;
pub fn routes() -> Router<App> {
    Router::new()
        .route("/git-providers", get(providers))
        .route("/git-instances", get(instances).post(connect))
        .route("/git-instances/{id}/repos", get(choices))
        .route("/repos/preflight", post(preflight))
        .route("/repos", get(repos).post(create))
        .route("/repos/{rid}", get(repo).patch(update))
        .route("/repos/{rid}/hook", get(hook))
        .route("/repos/{rid}/hook/ensure", post(ensure))
        .route("/repos/{rid}/hook/repair", post(repair))
        .route("/repos/{rid}/hook/test", post(test_hook))
        .route("/repos/{rid}/hook/pause", post(pause))
        .route("/repos/{rid}/deliveries", get(deliveries))
        .route("/repos/{rid}/deliveries/{did}/replay", post(replay))
}
#[derive(OpenApi)]
#[openapi(
    paths(
        providers,
        instances,
        connect,
        choices,
        preflight,
        repos,
        create,
        repo,
        update,
        hook,
        ensure,
        repair,
        test_hook,
        pause,
        deliveries,
        replay,
        crate::events::receive
    ),
    components(schemas(
        Instance,
        Repo,
        Change,
        ForgeReplay,
        Provider,
        GitProfile,
        GitProviders
    ))
)]
struct Doc;
pub fn openapi() -> utoipa::openapi::OpenApi {
    Doc::openapi()
}

#[utoipa::path(get,path="/api/v1/git-providers",responses((status=200,body=GitProviders)))]
async fn providers(_user: User) -> Json<GitProviders> {
    Json(Provider::list())
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in=Query)]
struct Filter {
    space_id: Option<Uuid>,
    page: Option<u32>,
    page_size: Option<u32>,
    q: Option<String>,
    status: Option<String>,
}
impl Filter {
    fn sid(&self) -> Result<Uuid, Error> {
        self.space_id.ok_or_else(|| Error::bad("需要 space_id"))
    }
    fn limit(&self) -> i64 {
        self.page_size.unwrap_or(20).clamp(1, 50).into()
    }
    fn offset(&self) -> i64 {
        i64::from(self.page.unwrap_or(1).max(1) - 1) * self.limit()
    }
    fn q(&self) -> String {
        format!(
            "%{}%",
            self.q
                .as_deref()
                .unwrap_or_default()
                .chars()
                .take(150)
                .collect::<String>()
        )
    }
}
fn list_sql(inner: &str) -> String {
    format!(
        "WITH matched AS ({inner}) SELECT jsonb_build_object('items',coalesce((SELECT jsonb_agg(item) FROM (SELECT item FROM matched LIMIT $1 OFFSET $2) p),'[]'::jsonb),'total',(SELECT count(*) FROM matched))"
    )
}
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
struct Instance {
    space_id: Uuid,
    #[schema(value_type = Provider)]
    provider: String,
    base_url: String,
    token: String,
}
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
struct Repo {
    instance_id: Uuid,
    external_id: String,
    mode: String,
}
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
struct Change {
    version: i64,
    status: Option<String>,
    mode: Option<String>,
    confirm: bool,
    #[serde(default)]
    delete_hook: bool,
}
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
struct ForgeReplay {
    replays: i32,
}

#[utoipa::path(get,path="/api/v1/git-instances",params(Filter),responses((status=200,body=Value)))]
async fn instances(State(app): State<App>, u: User, Query(q): Query<Filter>) -> Response {
    let sid = q.sid()?;
    require_space(&app, u.id, sid, "view").await?;
    let sql = list_sql(
        "SELECT to_jsonb(i)-'token_cipher'-'actor_id' item FROM git_instances i WHERE space_id=$3 AND base_url ILIKE $4 ORDER BY created_at DESC,id",
    );
    Ok(Json(
        sqlx::query_scalar(&sql)
            .bind(q.limit())
            .bind(q.offset())
            .bind(sid)
            .bind(q.q())
            .fetch_one(&app.db)
            .await?,
    ))
}

#[utoipa::path(post,path="/api/v1/git-instances",request_body=Instance,responses((status=200,body=Value)))]
async fn connect(State(app): State<App>, u: User, Json(i): Json<Instance>) -> Response {
    require_space(&app, u.id, i.space_id, "connect").await?;
    let base = i.base_url.trim_end_matches('/');
    if i.token.is_empty() || i.token.len() > 4096 {
        return Err(Error::bad("平台未启用、地址不在许可列表或令牌无效"));
    }
    let r = Remote::new(&app, &i.provider, base, &i.token, String::new())
        .map_err(|_| Error::bad("平台未启用、地址或 API 主机不在许可列表，或令牌无效"))?;
    let user = r.get("/user").await.map_err(unavailable)?;
    let actor = id(&user["id"]).map_err(unavailable)?;
    if r.provider == Provider::Generic && (actor != "1" || user["login"] != "reviewhub-bridge") {
        return Err(Error::bad("需要 reviewhub-git-bridge/1 网桥身份"));
    }
    let version = r.version().await.map_err(unavailable)?;
    let mut tx = app.db.begin().await?;
    let row:Value=sqlx::query_scalar("INSERT INTO git_instances AS i(space_id,owner_id,provider,base_url,actor_id,token_cipher,api_version,capabilities)
       VALUES($1,$2,$3,$4,$5,$6,$7,$8) ON CONFLICT(space_id,provider,base_url) DO UPDATE SET token_cipher=excluded.token_cipher,api_version=excluded.api_version,capabilities=excluded.capabilities,updated_at=now()
       WHERE i.actor_id=excluded.actor_id AND i.owner_id=excluded.owner_id RETURNING to_jsonb(i)-'token_cipher'-'actor_id'")
       .bind(i.space_id).bind(u.id).bind(i.provider).bind(base).bind(actor).bind(app.seal(&i.token)?).bind(&version)
       .bind(install::capabilities(r.provider,&version)).fetch_optional(&mut *tx).await?.ok_or_else(||Error::conflict("实例已由其他账号接入"))?;
    audit(
        &mut tx,
        i.space_id,
        None,
        Some(u.id),
        "forge.authorize",
        json!({"instance_id":row["id"]}),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(row))
}

async fn authorize(app: &App, uid: Uuid, iid: Uuid) -> Result<Uuid, Error> {
    let sid = sqlx::query_scalar("SELECT space_id FROM git_instances WHERE id=$1 AND owner_id=$2")
        .bind(iid)
        .bind(uid)
        .fetch_optional(&app.db)
        .await?
        .ok_or_else(|| Error::forbidden("仅令牌授权人可选取仓库"))?;
    require_space(app, uid, sid, "connect").await?;
    Ok(sid)
}

#[utoipa::path(get,path="/api/v1/git-instances/{id}/repos",params(("id"=Uuid,Path),Filter),responses((status=200,body=Value)))]
async fn choices(
    State(app): State<App>,
    u: User,
    Path(iid): Path<Uuid>,
    Query(q): Query<Filter>,
) -> Response {
    authorize(&app, u.id, iid).await?;
    let r = Remote::instance(&app, iid).await.map_err(unavailable)?;
    let path = if r.gitlab() {
        "/projects?membership=true"
    } else {
        "/user/repos"
    };
    let needle = q.q.as_deref().unwrap_or_default().to_lowercase();
    let mut rows = Vec::new();
    for v in r.all(path).await.map_err(unavailable)? {
        let item = r.brief(&v).map_err(unavailable)?;
        if item["path"]
            .as_str()
            .unwrap_or_default()
            .to_lowercase()
            .contains(&needle)
        {
            rows.push(item)
        }
    }
    let total = rows.len();
    let items: Vec<_> = rows
        .into_iter()
        .skip(q.offset() as usize)
        .take(q.limit() as usize)
        .collect();
    Ok(Json(json!({"items":items,"total":total})))
}

async fn validate(app: &App, uid: Uuid, input: &Repo) -> Result<(Uuid, Remote), Error> {
    let sid = authorize(app, uid, input.instance_id).await?;
    let r = Remote::instance(app, input.instance_id)
        .await
        .map_err(unavailable)?
        .select(&input.external_id)
        .await
        .map_err(unavailable)?;
    match input.mode.as_str() {
        "personal" => install::owner(app, &r, input.instance_id, uid).await?,
        "team" => (),
        _ => return Err(Error::bad("模式无效")),
    }
    Ok((sid, r))
}
#[utoipa::path(post,path="/api/v1/repos/preflight",request_body=Repo,responses((status=200,body=Value)))]
async fn preflight(State(app): State<App>, u: User, Json(input): Json<Repo>) -> Response {
    let (_, r) = validate(&app, u.id, &input).await?;
    Ok(Json(install::precheck(&r).await.map_err(unavailable)?))
}

#[utoipa::path(post,path="/api/v1/repos",request_body=Repo,responses((status=200,body=Value)))]
async fn create(State(app): State<App>, u: User, Json(input): Json<Repo>) -> Response {
    let (sid, r) = validate(&app, u.id, &input).await?;
    let meta = r.brief(&r.meta).map_err(unavailable)?;
    let mut tx = app.db.begin().await?;
    let new:Option<Uuid>=sqlx::query_scalar("INSERT INTO repositories(space_id,instance_id,external_id,owner_id,path,default_branch,mode)
        VALUES($1,$2,$3,$4,$5,$6,$7) ON CONFLICT(instance_id,external_id) DO NOTHING RETURNING id")
        .bind(sid).bind(input.instance_id).bind(&input.external_id).bind(u.id).bind(meta["path"].as_str()).bind(meta["default_branch"].as_str()).bind(&input.mode)
        .fetch_optional(&mut *tx).await?;
    let rid = if let Some(rid) = new {
        let secret = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
        sqlx::query(
            "INSERT INTO repo_members(space_id,repo_id,user_id,role) VALUES($1,$2,$3,'owner')",
        )
        .bind(sid)
        .bind(rid)
        .bind(u.id)
        .execute(&mut *tx)
        .await?;
        sqlx::query("INSERT INTO webhooks(space_id,repo_id,secret_cipher) VALUES($1,$2,$3)")
            .bind(sid)
            .bind(rid)
            .bind(app.seal(&secret)?)
            .execute(&mut *tx)
            .await?;
        audit(
            &mut tx,
            sid,
            Some(rid),
            Some(u.id),
            "forge.connect",
            json!({"mode":input.mode}),
        )
        .await?;
        rid
    } else {
        sqlx::query_scalar(
            "SELECT id FROM repositories WHERE instance_id=$1 AND external_id=$2 AND mode=$3",
        )
        .bind(input.instance_id)
        .bind(&input.external_id)
        .bind(&input.mode)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| Error::conflict("请通过所有者确认流程变更模式"))?
    };
    tx.commit().await?;
    require_repo(&app, u.id, rid, "connect").await?;
    let b = Binding::get(&app, rid).await.map_err(unavailable)?;
    if b.status == "detached" {
        return Err(Error::conflict("请由仓库所有者确认重新接入"));
    }
    if b.status == "pending" {
        leased(&app, rid, "hook", install::install(&app, rid, u.id, false))
            .await
            .map_err(unavailable)?;
    }
    detail(&app, rid, false).await
}

const SELECT:&str="SELECT to_jsonb(r)||jsonb_build_object('provider',i.provider,'base_url',i.base_url,'last_error',w.last_error,
    'remote_id',w.remote_id,'verified_at',w.verified_at,'checked_at',w.checked_at,'permissions',w.permissions,'protection',w.protection,
    'strict',false,'warning','仅报告，未强制保护','last_event_at',(SELECT max(d.created_at) FROM deliveries d WHERE d.repo_id=r.id AND d.verified)) item
    FROM repositories r JOIN webhooks w ON w.repo_id=r.id JOIN git_instances i ON i.id=r.instance_id";
#[utoipa::path(get,path="/api/v1/repos",params(Filter),responses((status=200,body=Value)))]
async fn repos(State(app): State<App>, u: User, Query(q): Query<Filter>) -> Response {
    let sid = q.sid()?;
    require_space(&app, u.id, sid, "view").await?;
    let sql=list_sql(&format!("{SELECT} JOIN repo_members m ON m.repo_id=r.id
        WHERE r.space_id=$3 AND m.user_id=$4 AND m.active AND rh_can(r.id,m.role,'view') AND (r.mode='team' OR r.owner_id=$4)
        AND r.path ILIKE $5 AND ($6::text IS NULL OR r.status=$6) ORDER BY r.created_at DESC,r.id"));
    Ok(Json(
        sqlx::query_scalar(&sql)
            .bind(q.limit())
            .bind(q.offset())
            .bind(sid)
            .bind(u.id)
            .bind(q.q())
            .bind(q.status)
            .fetch_one(&app.db)
            .await?,
    ))
}
async fn detail(app: &App, rid: Uuid, endpoint: bool) -> Response {
    let mut row: Value = sqlx::query_scalar(&format!("{SELECT} WHERE r.id=$1"))
        .bind(rid)
        .fetch_one(&app.db)
        .await?;
    if endpoint {
        let b = Binding::get(app, rid).await.map_err(unavailable)?;
        row["endpoint"] = json!(callback(app, &b.provider, b.id).map_err(unavailable)?);
    }
    Ok(Json(row))
}
#[utoipa::path(get,path="/api/v1/repos/{rid}",params(("rid"=Uuid,Path)),responses((status=200,body=Value)))]
async fn repo(State(app): State<App>, u: User, Path(rid): Path<Uuid>) -> Response {
    require_repo(&app, u.id, rid, "view").await?;
    detail(&app, rid, false).await
}
#[utoipa::path(get,path="/api/v1/repos/{rid}/hook",params(("rid"=Uuid,Path)),responses((status=200,body=Value)))]
async fn hook(State(app): State<App>, u: User, Path(rid): Path<Uuid>) -> Response {
    require_repo(&app, u.id, rid, "connect").await?;
    detail(&app, rid, true).await
}

#[utoipa::path(patch,path="/api/v1/repos/{rid}",params(("rid"=Uuid,Path)),request_body=Change,responses((status=200,body=Value)))]
async fn update(
    State(app): State<App>,
    u: User,
    Path(rid): Path<Uuid>,
    Json(c): Json<Change>,
) -> Response {
    let sid = require_repo(&app, u.id, rid, "owner").await?;
    if !c.confirm {
        return Err(Error::bad("请确认成员、审批变化以及遗留必需检查的影响"));
    }
    let b = Binding::get(&app, rid).await.map_err(unavailable)?;
    if b.version != c.version || (b.status == "detached" && c.status.as_deref() != Some("pending"))
    {
        return Err(Error::conflict("仓库版本已失效"));
    }
    match (c.status.as_deref(), c.mode.as_deref()) {
        (Some("detached"), None) => (),
        (Some("pending"), None) if b.status == "detached" && !c.delete_hook => {
            let r = b.client(&app).await.map_err(unavailable)?;
            let mode: String = sqlx::query_scalar("SELECT mode FROM repositories WHERE id=$1")
                .bind(rid)
                .fetch_one(&app.db)
                .await?;
            if mode == "personal" {
                install::owner(&app, &r, b.instance_id, u.id).await?;
            }
        }
        (None, Some("team" | "personal")) if !c.delete_hook => {
            if c.mode.as_deref() == Some("personal") {
                install::owner(
                    &app,
                    &b.client(&app).await.map_err(unavailable)?,
                    b.instance_id,
                    u.id,
                )
                .await?;
            }
        }
        _ => return Err(Error::bad("需指定目标模式或解除绑定")),
    }
    leased(&app,rid,"hook",async{
        let current=Binding::get(&app,rid).await?;
        anyhow::ensure!(current.version==c.version,"仓库已变化");
        if c.delete_hook{current.delete(&app).await?}
        let mut tx=app.db.begin().await?;
        let done=sqlx::query("UPDATE repositories SET mode=coalesce($3,mode),status=coalesce($4,status),updated_at=now(),version=version+1
            WHERE id=$1 AND version=$2 AND owner_id=$5")
            .bind(rid).bind(c.version).bind(&c.mode).bind(&c.status).bind(u.id).execute(&mut *tx).await?.rows_affected();
        anyhow::ensure!(done==1,"仓库已变化");
        if c.status.as_deref()==Some("detached"){
            let key=format!("{}{}",Uuid::new_v4().simple(),Uuid::new_v4().simple());
            sqlx::query("UPDATE webhooks SET remote_id=CASE WHEN $2 THEN NULL ELSE remote_id END,
                secret_cipher=$3,verified_at=NULL,recreate_on_rebind=($4 AND NOT $2),updated_at=now() WHERE repo_id=$1")
                .bind(rid).bind(c.delete_hook).bind(app.seal(&key)?).bind(current.provider=="gogs").execute(&mut *tx).await?;
        }
        if c.mode.as_deref()==Some("personal"){
            sqlx::query("UPDATE repo_members SET active=false,version=version+1,updated_at=now() WHERE repo_id=$1 AND user_id<>$2 AND active")
                .bind(rid).bind(u.id).execute(&mut *tx).await?;
        }
        audit(&mut tx,sid,Some(rid),Some(u.id),"forge.change",json!({"mode":c.mode,"status":c.status,"delete_hook":c.delete_hook})).await?;
        tx.commit().await?;
        Ok(())
    }).await.map_err(|_|Error::conflict("请检查仓库版本和远端钩子归属后重试"))?;
    detail(&app, rid, false).await
}

#[utoipa::path(post,path="/api/v1/repos/{rid}/hook/ensure",params(("rid"=Uuid,Path)),responses((status=200,body=Value)))]
async fn ensure(State(app): State<App>, u: User, Path(rid): Path<Uuid>) -> Response {
    require_repo(&app, u.id, rid, "connect").await?;
    leased(&app, rid, "hook", install::install(&app, rid, u.id, false))
        .await
        .map_err(unavailable)?;
    detail(&app, rid, true).await
}
#[utoipa::path(post,path="/api/v1/repos/{rid}/hook/repair",params(("rid"=Uuid,Path)),responses((status=200,body=Value)))]
async fn repair(State(app): State<App>, u: User, Path(rid): Path<Uuid>) -> Response {
    require_repo(&app, u.id, rid, "connect").await?;
    leased(&app, rid, "hook", install::install(&app, rid, u.id, true))
        .await
        .map_err(unavailable)?;
    detail(&app, rid, true).await
}
#[utoipa::path(post,path="/api/v1/repos/{rid}/hook/test",params(("rid"=Uuid,Path)),responses((status=200,body=Value)))]
async fn test_hook(State(app): State<App>, u: User, Path(rid): Path<Uuid>) -> Response {
    let sid = require_repo(&app, u.id, rid, "connect").await?;
    let b = Binding::get(&app, rid).await.map_err(unavailable)?;
    if b.status != "active" {
        return Err(Error::conflict("请先启用订阅"));
    }
    if b.provider == "gogs" {
        return Err(Error::bad("Gogs 不支持测试投递，请通过真实推送验证钩子"));
    }
    leased(&app, rid, "hook", b.test(&app))
        .await
        .map_err(unavailable)?;
    audit(
        &mut *app.db.acquire().await?,
        sid,
        Some(rid),
        Some(u.id),
        "forge.hook.test",
        json!({}),
    )
    .await?;
    detail(&app, rid, true).await
}
#[utoipa::path(post,path="/api/v1/repos/{rid}/hook/pause",params(("rid"=Uuid,Path)),responses((status=200,body=Value)))]
async fn pause(State(app): State<App>, u: User, Path(rid): Path<Uuid>) -> Response {
    let sid = require_repo(&app, u.id, rid, "connect").await?;
    let mut tx = app.db.begin().await?;
    let n=sqlx::query("UPDATE repositories SET status='paused',version=version+1,updated_at=now() WHERE id=$1 AND status IN ('active','pending')")
        .bind(rid).execute(&mut *tx).await?.rows_affected();
    if n > 0 {
        audit(
            &mut tx,
            sid,
            Some(rid),
            Some(u.id),
            "forge.hook.pause",
            json!({}),
        )
        .await?
    }
    tx.commit().await?;
    detail(&app, rid, true).await
}

#[utoipa::path(get,path="/api/v1/repos/{rid}/deliveries",params(("rid"=Uuid,Path),Filter),responses((status=200,body=Value)))]
async fn deliveries(
    State(app): State<App>,
    u: User,
    Path(rid): Path<Uuid>,
    Query(q): Query<Filter>,
) -> Response {
    require_repo(&app, u.id, rid, "view").await?;
    let sql=list_sql("SELECT (to_jsonb(d)-'event_cipher'-'external_id')||jsonb_build_object('job_status',o.status) item
        FROM deliveries d LEFT JOIN outbox_events o ON o.id=d.job_id AND o.repo_id=d.repo_id WHERE d.repo_id=$3 AND d.kind ILIKE $4
        ORDER BY d.created_at DESC,d.id");
    Ok(Json(
        sqlx::query_scalar(&sql)
            .bind(q.limit())
            .bind(q.offset())
            .bind(rid)
            .bind(q.q())
            .fetch_one(&app.db)
            .await?,
    ))
}
#[utoipa::path(post,path="/api/v1/repos/{rid}/deliveries/{did}/replay",params(("rid"=Uuid,Path),("did"=Uuid,Path)),request_body=ForgeReplay,responses((status=200,body=Value)))]
async fn replay(
    State(app): State<App>,
    u: User,
    Path((rid, did)): Path<(Uuid, Uuid)>,
    Json(input): Json<ForgeReplay>,
) -> Response {
    let sid = require_repo(&app, u.id, rid, "connect").await?;
    let mut tx = app.db.begin().await?;
    let n:i32=sqlx::query_scalar("SELECT d.replays FROM deliveries d JOIN repositories r ON r.id=d.repo_id JOIN outbox_events o ON o.id=d.job_id
        WHERE d.repo_id=$1 AND d.id=$2 AND d.replays=$3 AND d.verified AND d.accepted AND d.kind IN ('pull','push','merged','closed')
        AND r.status='active' AND o.status IN ('done','dead') FOR UPDATE OF d FOR SHARE OF r")
        .bind(rid).bind(did).bind(input.replays).fetch_optional(&mut *tx).await?.ok_or_else(||Error::conflict("仅可重放已结束且已核验的非评论事件，请刷新版本"))?;
    let job = enqueue(
        &mut tx,
        sid,
        rid,
        "events",
        &format!("replay:{did}:{n}"),
        json!({"delivery_id":did}),
    )
    .await?;
    sqlx::query("UPDATE deliveries SET replays=replays+1,job_id=$2,updated_at=now() WHERE id=$1")
        .bind(did)
        .bind(job)
        .execute(&mut *tx)
        .await?;
    audit(
        &mut tx,
        sid,
        Some(rid),
        Some(u.id),
        "forge.replay",
        json!({"delivery_id":did,"job_id":job}),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(json!({"job_id":job})))
}

#[cfg(test)]
#[path = "live.rs"]
mod live;

#[cfg(test)]
#[path = "gitlab_test.rs"]
mod gitlab_test;

#[cfg(test)]
#[path = "provider_test.rs"]
mod provider_test;
