//! Website checkout. Only verified Alipay evidence can reach settlement.
mod orders;
mod protocol;
mod settings;
mod settlement;
#[cfg(test)]
mod tests;

use axum::{
    Json, Router,
    extract::{Path, Query, State},
    routing::{get, post},
};
use chrono::{DateTime, Utc};
use foundation::{ApiError as Error, App, User, audit};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::PgConnection;
use utoipa::{OpenApi, ToSchema};
use uuid::Uuid;

const NOTIFY: &str = "/api/v1/payments/alipay/notify";
type Result<T> = std::result::Result<T, Error>;

pub fn routes() -> Router<App> {
    Router::new()
        .route("/system/alipay", get(settings::read).put(settings::update))
        .route("/system/orders", get(orders::system))
        .route(
            "/companies/{sid}/orders",
            get(orders::list).post(orders::create),
        )
        .route("/companies/{sid}/orders/{id}/sync", post(settlement::sync))
        .route(
            "/payments/alipay/notify",
            post(settlement::notify).layer(axum::extract::DefaultBodyLimit::max(65536)),
        )
}

#[derive(OpenApi)]
#[openapi(paths(
    settings::read,
    settings::update,
    orders::system,
    orders::list,
    orders::create,
    settlement::sync,
    settlement::notify
))]
struct Schema;

pub fn openapi() -> utoipa::openapi::OpenApi {
    Schema::openapi()
}

fn sandbox(app: &App) -> bool {
    app.profile == "demo"
}

enum Access {
    System,
    Read(Uuid),
    Buy(Uuid),
    Sync(Uuid),
}

async fn authorize(db: &mut PgConnection, user: &User, access: Access) -> Result<()> {
    let denied = || Error::forbidden("无账单或支付操作权限");
    let admin: bool =
        sqlx::query_scalar("SELECT is_admin FROM users WHERE id=$1 AND active FOR SHARE")
            .bind(user.id)
            .fetch_optional(&mut *db)
            .await?
            .ok_or_else(denied)?;
    if admin && !matches!(access, Access::Buy(_)) {
        return Ok(());
    }
    let sid = match access {
        Access::System => return Err(denied()),
        Access::Read(id) | Access::Buy(id) | Access::Sync(id) => id,
    };
    let role: Option<String> = sqlx::query_scalar(
        "SELECT m.role FROM memberships m JOIN spaces s ON s.id=m.space_id
         WHERE m.space_id=$1 AND m.user_id=$2 AND m.active AND (s.kind='team' OR m.role='owner')
           AND (m.role<>'owner' OR m.user_id=s.owner_id) FOR SHARE OF m,s",
    )
    .bind(sid)
    .bind(user.id)
    .fetch_optional(db)
    .await?;
    match role.as_deref() {
        Some("owner") => Ok(()),
        Some("admin") if matches!(access, Access::Read(_)) => Ok(()),
        _ => Err(denied()),
    }
}
