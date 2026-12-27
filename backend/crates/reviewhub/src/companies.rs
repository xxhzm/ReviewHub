//! Team enrollment and administrative grants. Payment settlement uses its own order snapshot.
use axum::{
    Json, Router,
    extract::{Path, Query, State},
    routing::{get, post, put},
};
use chrono::{DateTime, Utc};
use foundation::{ApiError as Error, App, User, audit};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::{FromRow, PgConnection, Postgres, Transaction};
use utoipa::{IntoParams, OpenApi, ToSchema};
use uuid::Uuid;

mod ledger;
mod plans;
mod tenants;

pub fn routes() -> Router<App> {
    Router::new()
        .route("/system/saas", get(settings).put(save_settings))
        .route("/system/companies", get(tenants::list))
        .route("/system/companies/{sid}", put(tenants::update))
        .route("/companies/{sid}", get(tenants::company))
        .route("/companies/{sid}/apply", post(tenants::apply))
        .route("/companies/{sid}/ledger", get(ledger::entries))
        .route("/system/plans", get(plans::admin_list).post(plans::create))
        .route("/system/plans/{id}", put(plans::update))
        .route("/plans", get(plans::available))
}

#[derive(OpenApi)]
#[openapi(paths(
    settings,
    save_settings,
    tenants::list,
    tenants::update,
    tenants::company,
    tenants::apply,
    ledger::entries,
    plans::admin_list,
    plans::create,
    plans::update,
    plans::available
))]
struct Schema;

pub fn openapi() -> utoipa::openapi::OpenApi {
    Schema::openapi()
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
struct Page {
    page: Option<u32>,
    page_size: Option<u32>,
}

fn bounds(page: Option<u32>, page_size: Option<u32>) -> (i64, i64) {
    let limit = i64::from(page_size.unwrap_or(20).clamp(1, 100));
    (
        limit,
        limit * i64::from(page.unwrap_or(1).saturating_sub(1)),
    )
}

#[derive(Serialize, ToSchema)]
struct SaasPage<T> {
    items: Vec<T>,
    total: i64,
}

fn denied() -> Error {
    Error::forbidden("没有此操作权限")
}

fn stale() -> Error {
    Error::conflict("数据已变更，请刷新后重试")
}

// Counts, items and permissions must describe the same committed state.
async fn snapshot(app: &App) -> Result<Transaction<'static, Postgres>, Error> {
    let mut tx = app.db.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .execute(&mut *tx)
        .await?;
    Ok(tx)
}

async fn require_admin(conn: &mut PgConnection, uid: Uuid) -> Result<(), Error> {
    sqlx::query("SELECT id FROM users WHERE id=$1 AND active AND is_admin")
        .bind(uid)
        .fetch_optional(conn)
        .await?
        .ok_or_else(denied)?;
    Ok(())
}

// Hold the actor's real administrative role until commit. Global changes
// use their personal space for auditing, never an arbitrary tenant.
async fn admin(conn: &mut PgConnection, uid: Uuid) -> Result<Uuid, Error> {
    sqlx::query_scalar(
        "SELECT s.id FROM users u JOIN spaces s ON s.owner_id=u.id AND s.kind='personal'
         WHERE u.id=$1 AND u.active AND u.is_admin FOR SHARE OF u",
    )
    .bind(uid)
    .fetch_optional(conn)
    .await?
    .ok_or_else(denied)
}

fn validate_limits(repos: i32, members: i32, mode: &str) -> Result<(), Error> {
    if !(0..=1_000_000).contains(&repos) || !(1..=1_000_000).contains(&members) {
        return Err(Error::bad(
            "仓库数须在 0 至 1000000 之间，席位数须在 1 至 1000000 之间",
        ));
    }
    if !matches!(mode, "fixed" | "metered") {
        return Err(Error::bad("计费方式须为 fixed 或 metered"));
    }
    Ok(())
}

#[derive(Deserialize, Serialize, FromRow, ToSchema)]
#[serde(deny_unknown_fields)]
struct SaasSettings {
    enabled: bool,
    version: i64,
}

#[utoipa::path(get, path="/api/v1/system/saas", operation_id="getSaasSettings",
    responses((status=200, body=SaasSettings), (status=403, description="需要系统管理员权限")))]
async fn settings(State(app): State<App>, user: User) -> Result<Json<SaasSettings>, Error> {
    let settings = sqlx::query_as(
        "SELECT enabled,version FROM saas_settings WHERE singleton
         AND EXISTS (SELECT FROM users WHERE id=$1 AND active AND is_admin)",
    )
    .bind(user.id)
    .fetch_optional(&app.db)
    .await?
    .ok_or_else(denied)?;
    Ok(Json(settings))
}

#[utoipa::path(put, path="/api/v1/system/saas", operation_id="setSaasSettings", request_body=SaasSettings,
    responses((status=200, body=SaasSettings), (status=409, description="开关版本不符")))]
async fn save_settings(
    State(app): State<App>,
    user: User,
    Json(input): Json<SaasSettings>,
) -> Result<Json<SaasSettings>, Error> {
    let mut tx = app.db.begin().await?;
    let sid = admin(&mut tx, user.id).await?;
    let settings: SaasSettings = sqlx::query_as(
        "UPDATE saas_settings SET enabled=$1,version=version+1 WHERE singleton AND version=$2
         RETURNING enabled,version",
    )
    .bind(input.enabled)
    .bind(input.version)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(stale)?;
    audit(
        &mut tx,
        sid,
        None,
        Some(user.id),
        "saas.settings.changed",
        json!(settings),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(settings))
}
