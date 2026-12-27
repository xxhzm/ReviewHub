use super::*;

fn enterprise() -> String {
    "enterprise".into()
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(super) struct PlanPage {
    /// Filter the catalog by personal or enterprise. Omit for both.
    audience: Option<String>,
    page: Option<u32>,
    page_size: Option<u32>,
}

#[derive(Deserialize, Serialize, FromRow, ToSchema)]
pub(super) struct PlanInput {
    /// Personal or enterprise. Existing clients default to enterprise.
    #[serde(default = "enterprise")]
    audience: String,
    #[schema(min_length = 1, max_length = 80)]
    name: String,
    #[serde(default)]
    #[schema(max_length = 1000)]
    description: String,
    #[schema(minimum = 1, maximum = 100000000)]
    price_fen: i64,
    #[schema(minimum = 1, maximum = 3660)]
    days: i32,
    #[schema(minimum = 0, maximum = 1000000)]
    repo_limit: i32,
    #[schema(minimum = 1, maximum = 1000000)]
    member_limit: i32,
    allow_byok: bool,
    billing_mode: String,
    enabled: bool,
    // This schema is also flattened into the versioned edit and response.
    // Closing it via deny_unknown_fields would reject id/version in OpenAPI.
    #[serde(flatten, skip_serializing)]
    #[sqlx(skip)]
    #[schema(ignore)]
    extra: std::collections::BTreeMap<String, serde::de::IgnoredAny>,
}

#[derive(Deserialize, ToSchema)]
pub(super) struct PlanUpdate {
    id: Option<Uuid>,
    version: i64,
    #[serde(flatten)]
    fields: PlanInput,
}

#[derive(Serialize, FromRow, ToSchema)]
pub(super) struct SaasPlan {
    id: Uuid,
    version: i64,
    #[sqlx(flatten)]
    #[serde(flatten)]
    fields: PlanInput,
}

const PLAN_FIELDS: &str = "id,audience,name,description,price_fen,days,repo_limit,member_limit,
                            allow_byok,billing_mode,enabled,version";

#[utoipa::path(get, path="/api/v1/system/plans", operation_id="listSystemPlans", params(PlanPage),
    responses((status=200, body=SaasPage<SaasPlan>), (status=403, description="需要系统管理员权限")))]
pub(super) async fn admin_list(
    State(app): State<App>,
    user: User,
    Query(page): Query<PlanPage>,
) -> Result<Json<SaasPage<SaasPlan>>, Error> {
    list(app, user, page, true).await
}

#[utoipa::path(get, path="/api/v1/plans", operation_id="listAvailablePlans", params(PlanPage),
    responses((status=200, description="仅已上架套餐", body=SaasPage<SaasPlan>)))]
pub(super) async fn available(
    State(app): State<App>,
    user: User,
    Query(page): Query<PlanPage>,
) -> Result<Json<SaasPage<SaasPlan>>, Error> {
    list(app, user, page, false).await
}

async fn list(
    app: App,
    user: User,
    page: PlanPage,
    system: bool,
) -> Result<Json<SaasPage<SaasPlan>>, Error> {
    let mut tx = snapshot(&app).await?;
    if system {
        require_admin(&mut tx, user.id).await?;
    }
    if !matches!(
        page.audience.as_deref(),
        None | Some("personal" | "enterprise")
    ) {
        return Err(Error::bad("套餐类型无效"));
    }
    let (limit, offset) = bounds(page.page, page.page_size);
    let total = sqlx::query_scalar(
        "SELECT count(*) FROM saas_plans
        WHERE (enabled OR $1) AND ($2::text IS NULL OR audience=$2)",
    )
    .bind(system)
    .bind(&page.audience)
    .fetch_one(&mut *tx)
    .await?;
    let items = sqlx::query_as(&format!(
        "SELECT {PLAN_FIELDS} FROM saas_plans
         WHERE (enabled OR $1) AND ($2::text IS NULL OR audience=$2)
         ORDER BY price_fen,id LIMIT $3 OFFSET $4"
    ))
    .bind(system)
    .bind(&page.audience)
    .bind(limit)
    .bind(offset)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Json(SaasPage { items, total }))
}

#[utoipa::path(post, path="/api/v1/system/plans", operation_id="createSaasPlan", request_body=PlanInput,
    responses((status=200, body=SaasPlan), (status=400, description="套餐参数无效")))]
pub(super) async fn create(
    State(app): State<App>,
    user: User,
    Json(input): Json<PlanInput>,
) -> Result<Json<SaasPlan>, Error> {
    save(app, user, None, input).await
}

#[utoipa::path(put, path="/api/v1/system/plans/{id}", operation_id="updateSaasPlan",
    params(("id"=Uuid, Path)), request_body=PlanUpdate,
    responses((status=200, body=SaasPlan), (status=409, description="套餐版本不符")))]
pub(super) async fn update(
    State(app): State<App>,
    user: User,
    Path(id): Path<Uuid>,
    Json(input): Json<PlanUpdate>,
) -> Result<Json<SaasPlan>, Error> {
    if input.id.is_some_and(|value| value != id) {
        return Err(Error::bad("套餐编号不一致"));
    }
    save(app, user, Some((id, input.version)), input.fields).await
}

async fn save(
    app: App,
    user: User,
    existing: Option<(Uuid, i64)>,
    input: PlanInput,
) -> Result<Json<SaasPlan>, Error> {
    let mut tx = app.db.begin().await?;
    let sid = admin(&mut tx, user.id).await?;
    if !input.extra.is_empty() {
        return Err(Error::bad("套餐参数包含未知字段"));
    }
    let name = input.name.trim();
    if name.is_empty()
        || name.chars().count() > 80
        || name.chars().any(char::is_control)
        || input.description.chars().count() > 1000
        || input.description.contains('\0')
    {
        return Err(Error::bad(
            "套餐名须为 1 至 80 个字符，描述最多 1000 个字符",
        ));
    }
    if !(1..=100_000_000).contains(&input.price_fen) || !(1..=3660).contains(&input.days) {
        return Err(Error::bad(
            "价格须为 1 至 100000000 分，期限须为 1 至 3660 天",
        ));
    }
    match input.audience.as_str() {
        "personal"
            if input.member_limit != 1
                || input.repo_limit != 0
                || !input.allow_byok
                || input.billing_mode != "fixed" =>
        {
            return Err(Error::bad(
                "个人套餐仅供本人使用，包含平台模型并保留自带模型，不设企业配额",
            ));
        }
        "personal" | "enterprise" => (),
        _ => return Err(Error::bad("套餐类型无效")),
    }
    validate_limits(input.repo_limit, input.member_limit, &input.billing_mode)?;
    let (sql, action) = if existing.is_some() {
        (
            "UPDATE saas_plans SET name=$1,description=$2,price_fen=$3,days=$4,repo_limit=$5,
          member_limit=$6,allow_byok=$7,billing_mode=$8,enabled=$9,version=version+1,
          updated_at=clock_timestamp() WHERE audience=$10 AND id=$11 AND version=$12",
            "saas.plan.changed",
        )
    } else {
        (
            "INSERT INTO saas_plans(name,description,price_fen,days,repo_limit,member_limit,
          allow_byok,billing_mode,enabled,audience) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10)",
            "saas.plan.created",
        )
    };
    let sql = format!("{sql} RETURNING {PLAN_FIELDS}");
    let mut query = sqlx::query_as(&sql)
        .bind(name)
        .bind(input.description.trim())
        .bind(input.price_fen)
        .bind(input.days)
        .bind(input.repo_limit)
        .bind(input.member_limit)
        .bind(input.allow_byok)
        .bind(&input.billing_mode)
        .bind(input.enabled)
        .bind(&input.audience);
    if let Some((id, version)) = existing {
        query = query.bind(id).bind(version);
    }
    let plan: SaasPlan = query.fetch_optional(&mut *tx).await?.ok_or_else(stale)?;
    audit(&mut tx, sid, None, Some(user.id), action, json!({
        "plan_id":plan.id, "audience":input.audience, "version":plan.version, "price_fen":input.price_fen, "days":input.days,
        "repo_limit":input.repo_limit, "member_limit":input.member_limit, "allow_byok":input.allow_byok,
        "billing_mode":input.billing_mode, "enabled":input.enabled
    })).await?;
    tx.commit().await?;
    Ok(Json(plan))
}
