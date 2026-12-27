//! Platform administration and the restricted tenant catalogue.
use super::*;
use axum::{
    Json, Router,
    extract::{Path, Query, State},
    routing::{get, put},
};
use foundation::User;
use utoipa::{IntoParams, OpenApi, ToSchema};

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
struct ModelPage {
    page: Option<i64>,
    page_size: Option<i64>,
}
impl ModelPage {
    fn bounds(&self) -> (i64, i64) {
        let size = self.page_size.unwrap_or(30).clamp(1, 100);
        (size, (self.page.unwrap_or(1).clamp(1, 1000000) - 1) * size)
    }
}
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
struct PlatformUpdate {
    name: String,
    model: String,
    base_url: String,
    #[schema(minimum = 1, maximum = 100000000)]
    unit_price_fen: i64,
    allow_private: bool,
    is_default: bool,
    enabled: bool,
    version: Option<i64>,
    #[schema(write_only)]
    api_key: Option<String>,
}

#[derive(sqlx::FromRow, Serialize, ToSchema)]
struct PlatformChoice {
    id: Uuid,
    name: String,
    model: String,
    unit_price_fen: i64,
    allow_private: bool,
    is_default: bool,
}
#[derive(sqlx::FromRow, Serialize, ToSchema)]
struct PlatformModel {
    #[sqlx(flatten)]
    #[serde(flatten)]
    choice: PlatformChoice,
    base_url: String,
    enabled: bool,
    version: i64,
    configured: bool,
}
#[derive(Serialize, ToSchema)]
struct PlatformList {
    items: Vec<PlatformModel>,
    total: i64,
}
#[derive(Serialize, ToSchema)]
struct PlatformCatalogue {
    items: Vec<PlatformChoice>,
    total: i64,
    managed: bool,
    entitled: bool,
    allow_byok: bool,
    billing_mode: Option<String>,
}

async fn admin(c: &mut Conn, uid: Uuid) -> Result<Uuid> {
    sqlx::query_scalar(
        "SELECT s.id FROM users u JOIN spaces s ON s.owner_id=u.id
        WHERE u.id=$1 AND u.active AND u.is_admin AND s.kind='personal' FOR SHARE OF u",
    )
    .bind(uid)
    .fetch_optional(c)
    .await?
    .ok_or_else(|| Error::forbidden("需要系统管理员权限"))
}

#[utoipa::path(get,path="/api/v1/system/platform-models",params(ModelPage),
    responses((status=200,body=PlatformList),(status=403,description="需要系统管理员权限")))]
async fn list_platform_models(
    State(app): State<App>,
    user: User,
    Query(page): Query<ModelPage>,
) -> Result<Json<PlatformList>> {
    let mut tx = app.db.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ")
        .execute(&mut *tx)
        .await?;
    admin(&mut tx, user.id).await?;
    let (size, offset) = page.bounds();
    let total = sqlx::query_scalar("SELECT count(*) FROM platform_models")
        .fetch_one(&mut *tx)
        .await?;
    let items=sqlx::query_as("SELECT id,name,model,base_url,unit_price_fen,allow_private,is_default,enabled,version,
        secret_ref IS NOT NULL AS configured FROM platform_models ORDER BY is_default DESC,created_at,id LIMIT $1 OFFSET $2")
        .bind(size).bind(offset).fetch_all(&mut *tx).await?;
    tx.commit().await?;
    Ok(Json(PlatformList { items, total }))
}

#[utoipa::path(get,path="/api/v1/companies/{sid}/platform-models",params(("sid"=Uuid,Path),ModelPage),
    responses((status=200,body=PlatformCatalogue),(status=403,description="需要空间成员权限")))]
async fn company_platform_models(
    State(app): State<App>,
    user: User,
    Path(sid): Path<Uuid>,
    Query(page): Query<ModelPage>,
) -> Result<Json<PlatformCatalogue>> {
    require_space(&app, user.id, sid, "view").await?;
    let (size, offset) = page.bounds();
    let mut tx = app.db.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ")
        .execute(&mut *tx)
        .await?;
    let rights = billing::access(&mut tx, sid).await?;
    let total = sqlx::query_scalar("SELECT count(*) FROM platform_models WHERE enabled AND $1")
        .bind(rights.managed)
        .fetch_one(&mut *tx)
        .await?;
    let items=sqlx::query_as("SELECT id,name,model,unit_price_fen,allow_private,is_default
        FROM platform_models WHERE enabled AND $1 ORDER BY is_default DESC,created_at,id LIMIT $2 OFFSET $3")
        .bind(rights.managed).bind(size).bind(offset).fetch_all(&mut *tx).await?;
    tx.commit().await?;
    Ok(Json(PlatformCatalogue {
        items,
        total,
        managed: rights.managed,
        entitled: rights.entitled,
        allow_byok: rights.allow_byok,
        billing_mode: rights.billing_mode,
    }))
}

#[utoipa::path(post,path="/api/v1/system/platform-models",request_body=PlatformUpdate,
    responses((status=200,body=PlatformModel),(status=403,description="需要系统管理员权限")))]
async fn create_platform_model(
    State(app): State<App>,
    user: User,
    Json(body): Json<Value>,
) -> Result<Json<PlatformModel>> {
    save(&app, user.id, None, body).await
}

#[utoipa::path(put,path="/api/v1/system/platform-models/{id}",params(("id"=Uuid,Path)),request_body=PlatformUpdate,
    responses((status=200,body=PlatformModel),(status=403,description="需要系统管理员权限"),(status=409,description="版本冲突")))]
async fn update_platform_model(
    State(app): State<App>,
    user: User,
    Path(id): Path<Uuid>,
    Json(body): Json<Value>,
) -> Result<Json<PlatformModel>> {
    save(&app, user.id, Some(id), body).await
}

async fn save(app: &App, uid: Uuid, id: Option<Uuid>, body: Value) -> Result<Json<PlatformModel>> {
    let mut tx = app.db.begin().await?;
    let sid = admin(&mut tx, uid).await?;
    let v: PlatformUpdate = parse(body)?;
    if v.name.trim().is_empty()
        || v.name.chars().count() > 80
        || !model::valid_name(&v.model)
        || !(1..=100000000).contains(&v.unit_price_fen)
        || v.is_default && !v.enabled
        || id.is_some() != v.version.is_some()
    {
        return Err(bad());
    }
    let secret = model::seal_key(app, v.api_key.as_deref())?;
    // Serialize default switches. The partial unique index also protects other writers.
    sqlx::query("LOCK TABLE platform_models IN SHARE ROW EXCLUSIVE MODE")
        .execute(&mut *tx)
        .await?;
    let target = id.unwrap_or_else(Uuid::new_v4);
    if id.is_some() {
        let (version,base,configured):(i64,String,bool)=sqlx::query_as(
            "SELECT version,base_url,secret_ref IS NOT NULL FROM platform_models WHERE id=$1 FOR UPDATE")
            .bind(target).fetch_optional(&mut *tx).await?.ok_or_else(missing)?;
        if Some(version) != v.version {
            return Err(stale());
        }
        if configured && base != v.base_url && secret.is_none() {
            return Err(Error::bad("切换网关时请重新提供该网关凭据"));
        }
        // Always allow decommissioning after removal from the deployment allowlist.
        if v.enabled || base != v.base_url {
            model::endpoint(app, Some(&v.base_url))?;
        }
    } else {
        model::endpoint(app, Some(&v.base_url))?;
    }
    let previous: Option<Uuid> = if v.is_default {
        sqlx::query_scalar(
            "UPDATE platform_models SET is_default=false,version=version+1,updated_at=now()
            WHERE is_default AND id<>$1 RETURNING id",
        )
        .bind(target)
        .fetch_optional(&mut *tx)
        .await?
    } else {
        None
    };
    let row:PlatformModel=sqlx::query_as("INSERT INTO platform_models AS m
        (id,name,model,base_url,unit_price_fen,allow_private,is_default,enabled,secret_ref)
        VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9)
        ON CONFLICT(id) DO UPDATE SET name=excluded.name,model=excluded.model,base_url=excluded.base_url,
        unit_price_fen=excluded.unit_price_fen,allow_private=excluded.allow_private,is_default=excluded.is_default,
        enabled=excluded.enabled,secret_ref=coalesce(excluded.secret_ref,m.secret_ref),version=m.version+1,updated_at=now()
        WHERE m.version=$10
        RETURNING id,name,model,base_url,unit_price_fen,allow_private,is_default,enabled,version,secret_ref IS NOT NULL AS configured")
        .bind(target).bind(v.name.trim()).bind(v.model).bind(v.base_url).bind(v.unit_price_fen).bind(v.allow_private)
        .bind(v.is_default).bind(v.enabled).bind(&secret).bind(v.version).fetch_optional(&mut *tx).await?.ok_or_else(stale)?;
    audit(&mut tx,sid,None,Some(uid),"system.platform_model.changed",json!({
        "id":target,"version":row.version,"enabled":v.enabled,"unit_price_fen":v.unit_price_fen,
        "is_default":v.is_default,"previous_default":previous,"allow_private":v.allow_private,"rotated":secret.is_some()
    })).await?;
    tx.commit().await?;
    Ok(Json(row))
}

pub fn routes() -> Router<App> {
    Router::new()
        .route(
            "/system/platform-models",
            get(list_platform_models).post(create_platform_model),
        )
        .route("/system/platform-models/{id}", put(update_platform_model))
        .route(
            "/companies/{sid}/platform-models",
            get(company_platform_models),
        )
}
pub fn openapi() -> utoipa::openapi::OpenApi {
    #[derive(OpenApi)]
    #[openapi(
        paths(
            list_platform_models,
            company_platform_models,
            create_platform_model,
            update_platform_model
        ),
        components(schemas(
            PlatformUpdate,
            PlatformChoice,
            PlatformModel,
            PlatformList,
            PlatformCatalogue
        ))
    )]
    struct Doc;
    Doc::openapi()
}
