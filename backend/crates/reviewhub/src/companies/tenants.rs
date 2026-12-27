use super::*;

#[derive(Serialize, FromRow, ToSchema)]
pub(super) struct SaasCompany {
    space_id: Uuid,
    space_name: String,
    company_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    contact: Option<String>,
    status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<String>,
    plan_id: Option<Uuid>,
    plan_name: Option<String>,
    expires_at: Option<DateTime<Utc>>,
    repo_limit: i32,
    member_limit: i32,
    allow_byok: bool,
    billing_mode: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    balance_fen: Option<i64>,
    version: i64,
    updated_at: DateTime<Utc>,
    repo_count: i64,
    member_count: i64,
    managed: bool,
    entitled: bool,
    saas_enabled: bool,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub(super) enum PersonalStatus {
    Personal,
}

#[derive(Serialize, ToSchema)]
#[serde(untagged)]
pub(super) enum CompanyInfo {
    Team(Box<SaasCompany>),
    Personal {
        space_id: Uuid,
        managed: bool,
        entitled: bool,
        saas_enabled: bool,
        status: PersonalStatus,
        plan_id: Option<Uuid>,
        plan_name: Option<String>,
        expires_at: Option<DateTime<Utc>>,
        plan_active: bool,
        balance_fen: i64,
        repo_count: i64,
        allow_byok: bool,
        billing_mode: String,
    },
}

// Bind the sealed value to its tenant and purpose. Empty fields carry no ciphertext.
fn seal(app: &App, sid: Uuid, field: &str, value: &str) -> Result<String, Error> {
    if value.is_empty() {
        Ok(String::new())
    } else {
        app.seal(&format!("{sid}:{field}:{value}"))
    }
}

impl SaasCompany {
    fn expose(mut self, app: &App, privileged: bool) -> Result<Self, Error> {
        if !privileged {
            self.contact = None;
            self.reason = None;
            self.balance_fen = None;
            return Ok(self);
        }
        for (field, value) in [("contact", &mut self.contact), ("reason", &mut self.reason)] {
            if let Some(cipher) = value
                && !cipher.is_empty()
            {
                *cipher = app
                    .open(cipher)?
                    .strip_prefix(&format!("{}:{field}:", self.space_id))
                    .ok_or_else(|| Error::internal("企业资料不可用"))?
                    .to_owned();
            }
        }
        Ok(self)
    }
}

const COMPANY: &str = "
    SELECT c.space_id,s.name AS space_name,c.company_name,c.contact,c.status,c.reason,
           c.plan_id,c.plan_name,c.expires_at,c.repo_limit,c.member_limit,c.allow_byok,
           a.billing_mode,c.balance_fen,c.version,c.updated_at,a.managed,a.entitled,
           g.enabled AS saas_enabled,
           (SELECT count(*) FROM repositories WHERE space_id=c.space_id AND status<>'detached') AS repo_count,
           (SELECT count(*) FROM memberships WHERE space_id=c.space_id AND active) AS member_count
    FROM saas_companies c JOIN spaces s ON s.id=c.space_id
    JOIN saas_access a ON a.space_id=c.space_id CROSS JOIN saas_settings g";

async fn read(
    conn: &mut PgConnection,
    app: &App,
    sid: Uuid,
    privileged: bool,
) -> Result<SaasCompany, Error> {
    sqlx::query_as::<_, SaasCompany>(&format!("{COMPANY} WHERE c.space_id=$1"))
        .bind(sid)
        .fetch_one(conn)
        .await?
        .expose(app, privileged)
}

#[utoipa::path(get, path="/api/v1/companies/{sid}", operation_id="getCompany",
    params(("sid"=Uuid, Path)),
    responses((status=200, body=CompanyInfo), (status=403, description="需要空间成员身份")))]
pub(super) async fn company(
    State(app): State<App>,
    user: User,
    Path(sid): Path<Uuid>,
) -> Result<Json<CompanyInfo>, Error> {
    let mut tx = snapshot(&app).await?;
    let (personal, privileged): (bool, bool) = sqlx::query_as(
        "SELECT s.kind='personal',m.role='admin' OR (m.role='owner' AND s.owner_id=u.id)
         FROM memberships m JOIN users u ON u.id=m.user_id JOIN spaces s ON s.id=m.space_id
         WHERE m.space_id=$1 AND u.id=$2 AND u.active AND m.active
           AND (s.kind='team' OR (m.role='owner' AND s.owner_id=u.id))",
    )
    .bind(sid)
    .bind(user.id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(denied)?;
    let info = read(&mut tx, &app, sid, privileged).await?;
    let result = if personal {
        CompanyInfo::Personal {
            space_id: sid,
            managed: info.managed,
            entitled: info.entitled,
            saas_enabled: info.saas_enabled,
            status: PersonalStatus::Personal,
            plan_id: info.plan_id,
            plan_name: info.plan_name,
            expires_at: info.expires_at,
            plan_active: info.billing_mode == "fixed",
            balance_fen: info.balance_fen.ok_or_else(denied)?,
            repo_count: info.repo_count,
            allow_byok: info.allow_byok,
            billing_mode: info.billing_mode,
        }
    } else {
        CompanyInfo::Team(Box::new(info))
    };
    tx.commit().await?;
    Ok(Json(result))
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in=Query)]
pub(super) struct CompanyFilter {
    status: Option<String>,
    q: Option<String>,
    page: Option<u32>,
    page_size: Option<u32>,
}

#[utoipa::path(get, path="/api/v1/system/companies", operation_id="listCompanies", params(CompanyFilter),
    responses((status=200, body=SaasPage<SaasCompany>), (status=403, description="需要系统管理员权限")))]
pub(super) async fn list(
    State(app): State<App>,
    user: User,
    Query(filter): Query<CompanyFilter>,
) -> Result<Json<SaasPage<SaasCompany>>, Error> {
    let mut tx = snapshot(&app).await?;
    require_admin(&mut tx, user.id).await?;
    let (limit, offset) = bounds(filter.page, filter.page_size);
    let status = filter.status.as_deref().unwrap_or_default().trim();
    let q = filter.q.as_deref().unwrap_or_default().trim();
    if !matches!(
        status,
        "" | "draft" | "pending" | "active" | "rejected" | "suspended"
    ) || q.chars().count() > 100
        || q.contains('\0')
    {
        return Err(Error::bad("企业查询条件无效"));
    }
    let predicate = "WHERE s.kind='team' AND ($1='' OR c.status=$1)
        AND ($2='' OR strpos(lower(c.company_name),lower($2))>0
                   OR strpos(lower(s.name),lower($2))>0 OR c.space_id::text=$2)";
    let total = sqlx::query_scalar(&format!(
        "SELECT count(*) FROM saas_companies c JOIN spaces s ON s.id=c.space_id {predicate}"
    ))
    .bind(status)
    .bind(q)
    .fetch_one(&mut *tx)
    .await?;
    let rows: Vec<SaasCompany> = sqlx::query_as(&format!(
        "{COMPANY} {predicate} ORDER BY c.updated_at DESC,c.space_id LIMIT $3 OFFSET $4"
    ))
    .bind(status)
    .bind(q)
    .bind(limit)
    .bind(offset)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    let items = rows
        .into_iter()
        .map(|c| c.expose(&app, true))
        .collect::<Result<_, _>>()?;
    Ok(Json(SaasPage { items, total }))
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct CompanyApplication {
    version: i64,
    #[schema(min_length = 1, max_length = 100)]
    company_name: String,
    #[schema(min_length = 1, max_length = 150)]
    contact: String,
}

#[utoipa::path(post, path="/api/v1/companies/{sid}/apply", operation_id="applyCompany",
    params(("sid"=Uuid, Path)), request_body=CompanyApplication,
    responses((status=200, body=SaasCompany), (status=403, description="仅团队所有者可在开放期间申请"),
              (status=409, description="申请状态或版本不符")))]
pub(super) async fn apply(
    State(app): State<App>,
    user: User,
    Path(sid): Path<Uuid>,
    Json(input): Json<CompanyApplication>,
) -> Result<Json<SaasCompany>, Error> {
    let mut tx = app.db.begin().await?;
    sqlx::query(
        "SELECT s.id FROM spaces s JOIN memberships m ON m.space_id=s.id AND m.user_id=s.owner_id
         JOIN users u ON u.id=m.user_id WHERE s.id=$1 AND s.kind='team' AND s.owner_id=$2
         AND m.role='owner' AND m.active AND u.active FOR SHARE OF s,m,u",
    )
    .bind(sid)
    .bind(user.id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(denied)?;
    sqlx::query("SELECT singleton FROM saas_settings WHERE singleton AND enabled FOR SHARE")
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| Error::forbidden("企业入驻暂未开放"))?;
    let name = input.company_name.trim();
    let contact = input.contact.trim();
    if name.is_empty()
        || name.chars().count() > 100
        || name.chars().any(char::is_control)
        || contact.is_empty()
        || contact.chars().count() > 150
        || contact.contains('\0')
    {
        return Err(Error::bad(
            "企业名须为 1 至 100 个字符，联系方式须为 1 至 150 个字符",
        ));
    }
    let version: i64 = sqlx::query_scalar(
        "UPDATE saas_companies SET company_name=$1,contact=$2,status='pending',reason='',
             version=version+1,updated_at=clock_timestamp()
         WHERE space_id=$3 AND version=$4 AND status IN ('draft','rejected') RETURNING version",
    )
    .bind(name)
    .bind(seal(&app, sid, "contact", contact)?)
    .bind(sid)
    .bind(input.version)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(stale)?;
    audit(
        &mut tx,
        sid,
        None,
        Some(user.id),
        "saas.company.applied",
        json!({"version":version}),
    )
    .await?;
    let result = read(&mut tx, &app, sid, true).await?;
    tx.commit().await?;
    Ok(Json(result))
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct CompanyChange {
    version: i64,
    status: Option<String>,
    #[schema(max_length = 500)]
    reason: Option<String>,
    /// A non-null value applies the current enabled plan, then explicit overrides.
    plan_id: Option<Uuid>,
    /// Omit to retain the expiry. Null revokes the term on a direct adjustment.
    #[serde(default, deserialize_with = "expiry")]
    #[schema(value_type=Option<DateTime<Utc>>)]
    expires_at: Option<Option<DateTime<Utc>>>,
    repo_limit: Option<i32>,
    member_limit: Option<i32>,
    allow_byok: Option<bool>,
    billing_mode: Option<String>,
}

fn expiry<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<Option<Option<DateTime<Utc>>>, D::Error> {
    Option::<DateTime<Utc>>::deserialize(d).map(Some)
}

#[derive(FromRow)]
struct Rights {
    plan_id: Option<Uuid>,
    plan_name: Option<String>,
    expires_at: Option<DateTime<Utc>>,
    repo_limit: i32,
    member_limit: i32,
    allow_byok: bool,
    billing_mode: String,
}

#[derive(FromRow)]
struct LockedCompany {
    status: String,
    version: i64,
    #[sqlx(flatten)]
    rights: Rights,
}

impl CompanyChange {
    fn changes_rights(&self) -> bool {
        self.plan_id.is_some()
            || self.expires_at.is_some()
            || self.repo_limit.is_some()
            || self.member_limit.is_some()
            || self.allow_byok.is_some()
            || self.billing_mode.is_some()
    }

    fn validate(&self, before: &str, after: &str) -> Result<(), Error> {
        if self.status.is_none() && self.reason.is_none() && !self.changes_rights() {
            return Err(Error::bad("请提供要修改的企业信息"));
        }
        if !matches!(
            (before, after),
            ("pending", "active" | "rejected")
                | ("active" | "suspended", "active" | "suspended")
                | ("rejected", "rejected")
        ) {
            return Err(Error::conflict("企业状态不允许此操作"));
        }
        if self.changes_rights() && !matches!(after, "active" | "suspended") {
            return Err(Error::bad("企业审核通过后才能调整权益"));
        }
        if self
            .reason
            .as_deref()
            .is_some_and(|s| s.chars().count() > 500 || s.contains('\0'))
        {
            return Err(Error::bad("审核说明最多 500 个字符"));
        }
        Ok(())
    }

    async fn apply_rights(
        &self,
        conn: &mut PgConnection,
        rights: &mut Rights,
    ) -> Result<Option<i64>, Error> {
        let mut plan_version = None;
        if let Some(id) = self.plan_id {
            // Lock before reading the clock. Only renewal of the same plan carries
            // remaining time forward. Switching plans is an explicit administrator grant.
            #[derive(FromRow)]
            struct Grant {
                version: i64,
                days: i32,
                #[sqlx(flatten)]
                rights: Rights,
            }
            let grant: Grant = sqlx::query_as(
                "SELECT id AS plan_id,name AS plan_name,version,days,repo_limit,member_limit,
                        allow_byok,billing_mode,NULL::timestamptz AS expires_at
                 FROM saas_plans WHERE id=$1 AND audience='enterprise' AND enabled FOR SHARE",
            )
            .bind(id)
            .fetch_optional(&mut *conn)
            .await?
            .ok_or_else(|| Error::conflict("企业套餐不存在或已下架"))?;
            let now: DateTime<Utc> = sqlx::query_scalar("SELECT clock_timestamp()")
                .fetch_one(conn)
                .await?;
            let start = rights
                .expires_at
                .filter(|date| rights.plan_id == Some(id) && *date > now)
                .unwrap_or(now);
            *rights = grant.rights;
            rights.expires_at = Some(start + chrono::Duration::days(i64::from(grant.days)));
            plan_version = Some(grant.version);
        }
        if let Some(date) = self.expires_at
            && (date.is_some() || self.plan_id.is_none())
        {
            rights.expires_at = date;
        }
        if rights
            .expires_at
            .is_some_and(|date| !(1..=9999).contains(&chrono::Datelike::year(&date)))
        {
            return Err(Error::bad("到期时间超出有效范围"));
        }
        if let Some(n) = self.repo_limit {
            rights.repo_limit = n;
        }
        if let Some(n) = self.member_limit {
            rights.member_limit = n;
        }
        if let Some(value) = self.allow_byok {
            rights.allow_byok = value;
        }
        if let Some(mode) = &self.billing_mode {
            rights.billing_mode.clone_from(mode);
        }
        validate_limits(rights.repo_limit, rights.member_limit, &rights.billing_mode)?;
        Ok(plan_version)
    }
}

#[utoipa::path(put, path="/api/v1/system/companies/{sid}", operation_id="changeCompany",
    params(("sid"=Uuid, Path)), request_body=CompanyChange,
    responses((status=200, body=SaasCompany), (status=403, description="需要系统管理员权限"),
              (status=409, description="企业状态、套餐或版本不符")))]
pub(super) async fn update(
    State(app): State<App>,
    user: User,
    Path(sid): Path<Uuid>,
    Json(input): Json<CompanyChange>,
) -> Result<Json<SaasCompany>, Error> {
    let mut tx = app.db.begin().await?;
    admin(&mut tx, user.id).await?;
    // Membership changes lock spaces before the quota trigger locks the company.
    // Take the audit FK lock in the same order, including while suspending a team.
    sqlx::query("SELECT id FROM spaces WHERE id=$1 AND kind='team' FOR KEY SHARE")
        .bind(sid)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| Error::not_found("企业不存在"))?;
    let current: LockedCompany = sqlx::query_as(
        "SELECT version,status,plan_id,plan_name,expires_at,repo_limit,member_limit,allow_byok,billing_mode
         FROM saas_companies WHERE space_id=$1 FOR UPDATE",
    ).bind(sid).fetch_optional(&mut *tx).await?.ok_or_else(|| Error::not_found("企业不存在"))?;
    if current.version != input.version {
        return Err(stale());
    }
    let status = input.status.as_deref().unwrap_or(&current.status);
    input.validate(&current.status, status)?;
    let reason = match input.reason.as_deref() {
        Some(text) => Some(seal(&app, sid, "reason", text.trim())?),
        None if status != current.status => Some(String::new()),
        None => None,
    };
    let mut rights = current.rights;
    let plan_version = input.apply_rights(&mut tx, &mut rights).await?;
    let version: i64 = sqlx::query_scalar(
        "UPDATE saas_companies SET status=$2,reason=coalesce($3,reason),plan_id=$4,plan_name=$5,
         expires_at=$6,repo_limit=$7,member_limit=$8,allow_byok=$9,billing_mode=$10,
         version=version+1,updated_at=clock_timestamp() WHERE space_id=$1 RETURNING version",
    )
    .bind(sid)
    .bind(status)
    .bind(reason)
    .bind(rights.plan_id)
    .bind(&rights.plan_name)
    .bind(rights.expires_at)
    .bind(rights.repo_limit)
    .bind(rights.member_limit)
    .bind(rights.allow_byok)
    .bind(&rights.billing_mode)
    .fetch_one(&mut *tx)
    .await?;
    let detail = json!({
        "source":"admin", "version":version, "previous_status":current.status, "status":status,
        "plan_id":rights.plan_id, "plan_version":plan_version, "expires_at":rights.expires_at,
        "repo_limit":rights.repo_limit, "member_limit":rights.member_limit,
        "allow_byok":rights.allow_byok, "billing_mode":rights.billing_mode
    });
    if input.changes_rights() {
        let posted: bool = sqlx::query_scalar("SELECT saas_post($1,'package',$2,0,$3)")
            .bind(sid)
            .bind(format!("admin:{version}"))
            .bind(&detail)
            .fetch_one(&mut *tx)
            .await?;
        if !posted {
            return Err(stale());
        }
    }
    audit(
        &mut tx,
        sid,
        None,
        Some(user.id),
        "saas.company.changed",
        detail,
    )
    .await?;
    let result = read(&mut tx, &app, sid, true).await?;
    tx.commit().await?;
    Ok(Json(result))
}
