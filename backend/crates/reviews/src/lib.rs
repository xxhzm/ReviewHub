//! Version-pinned, repository-scoped review service.
mod api;
mod approval;
mod billing;
mod domain;
mod engine;
mod metrics;
mod model;
mod platform;
use domain::*;
use foundation::{ApiError as Error, App, Job, audit, enqueue, fence, require_repo, require_space};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::PgConnection as Conn;
use uuid::Uuid;
type Result<T> = std::result::Result<T, Error>;
fn digest(s: impl AsRef<[u8]>) -> String {
    hex::encode(Sha256::digest(s))
}
fn bad() -> Error {
    Error::bad("参数或版本配置无效")
}
fn stale() -> Error {
    Error::conflict("版本已变化或状态已失效，请刷新")
}
fn missing() -> Error {
    Error::not_found("记录不存在")
}
fn uuid(v: &Value) -> Result<Uuid> {
    v.as_str().and_then(|s| s.parse().ok()).ok_or_else(bad)
}
fn parse<T: serde::de::DeserializeOwned>(v: Value) -> Result<T> {
    serde_json::from_value(v).map_err(|_| bad())
}
pub use api::{openapi, routes};
pub use engine::{process, reconcile};
