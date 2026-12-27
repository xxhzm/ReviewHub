//! Shared infrastructure and identity service.
use axum::{
    Json, Router,
    extract::{FromRequestParts, Request},
    http::{HeaderMap, StatusCode, header, request::Parts},
    middleware::Next,
    response::{IntoResponse, Response},
};
use chacha20poly1305::{KeyInit, XChaCha20Poly1305, XNonce, aead::Aead};
use hmac::{Hmac, Mac};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::{PgConnection, PgPool};
use std::env;
use uuid::Uuid;

#[derive(Clone)]
pub struct App {
    pub db: PgPool,
    pub redis: redis::Client,
    pub http: reqwest::Client,
    pub prefix: String,
    pub public_url: String,
    pub profile: String,
    oauth_http: reqwest::Client,
    cipher: XChaCha20Poly1305,
    mac: Hmac<sha2::Sha256>,
}

fn secret(name: &str) -> anyhow::Result<[u8; 32]> {
    let mut key = [0; 32];
    hex::decode_to_slice(env::var(name)?, &mut key)
        .map_err(|_| anyhow::anyhow!("{name} must be 64 hex characters"))?;
    Ok(key)
}

fn random() -> String {
    hex::encode(rand::random::<[u8; 32]>())
}
impl App {
    pub fn new(db: PgPool, redis: redis::Client, http: reqwest::Client) -> anyhow::Result<Self> {
        let profile = env::var("APP_PROFILE").unwrap_or_else(|_| "prod".into());
        anyhow::ensure!(
            matches!(profile.as_str(), "prod" | "demo"),
            "invalid APP_PROFILE"
        );
        let public_url = env::var("PUBLIC_BASE_URL")?
            .trim_end_matches('/')
            .to_owned();
        let url = url::Url::parse(&public_url)?;
        anyhow::ensure!(
            url.has_host()
                && url.username().is_empty()
                && url.password().is_none()
                && url.query().is_none()
                && url.fragment().is_none()
                && (url.scheme() == "https" || (profile == "demo" && url.scheme() == "http")),
            "invalid PUBLIC_BASE_URL (prod requires HTTPS)"
        );
        let prefix =
            env::var("REDIS_KEY_PREFIX").unwrap_or_else(|_| format!("reviewhub:{profile}"));
        let key = secret("APP_MASTER_KEY")?;
        let sk = secret("SESSION_SECRET")?;
        anyhow::ensure!(
            key != sk && key != [0; 32] && sk != [0; 32],
            "use two independent secrets"
        );
        let cipher = XChaCha20Poly1305::new((&key).into());
        let mac = <Hmac<sha2::Sha256> as Mac>::new_from_slice(&sk)?;
        // OAuth credentials must never follow redirects, including 307 and 308.
        let oauth_http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(std::time::Duration::from_secs(4))
            .timeout(std::time::Duration::from_secs(10))
            .build()?;
        Ok(Self {
            oauth_http,
            db,
            redis,
            http,
            prefix,
            public_url,
            profile,
            cipher,
            mac,
        })
    }
    pub fn seal(&self, value: &str) -> Result<String, ApiError> {
        let mut nonce = [0; 24];
        rand::rngs::OsRng.fill_bytes(&mut nonce);
        let ciphertext = self
            .cipher
            .encrypt(XNonce::from_slice(&nonce), value.as_bytes())
            .map_err(|_| ApiError::internal("加密失败"))?;
        Ok(format!(
            "v1.{}{}",
            hex::encode(nonce),
            hex::encode(ciphertext)
        ))
    }
    pub fn open(&self, value: &str) -> Result<String, ApiError> {
        let err = || ApiError::internal("凭据不可用");
        let raw = hex::decode(value.strip_prefix("v1.").ok_or_else(err)?).map_err(|_| err())?;
        let (nonce, ciphertext) = raw.split_at_checked(24).ok_or_else(err)?;
        let plain = self
            .cipher
            .decrypt(XNonce::from_slice(nonce), ciphertext)
            .map_err(|_| err())?;
        String::from_utf8(plain).map_err(|_| err())
    }
    fn digest(&self, context: &str, value: &str) -> String {
        let mut mac = self.mac.clone();
        mac.update(context.as_bytes());
        mac.update(&[0]);
        mac.update(value.as_bytes());
        hex::encode(mac.finalize().into_bytes())
    }
}
tokio::task_local! {static TRACE:Uuid;}
fn trace_id() -> Uuid {
    TRACE.try_with(|id| *id).unwrap_or_else(|_| Uuid::new_v4())
}

pub async fn trace(req: Request, next: Next) -> Response {
    let id = Uuid::new_v4();
    TRACE
        .scope(id, async move {
            let mut res = next.run(req).await;
            if (res.status().is_client_error() || res.status().is_server_error())
                && res.extensions().get::<Handled>().is_none()
                && !res
                    .headers()
                    .get(header::CONTENT_TYPE)
                    .is_some_and(|x| x == "application/json")
            {
                res = ApiError(res.status(), "请求失败，请检查参数或稍后重试".to_owned())
                    .into_response();
            }
            if let Ok(val) = id.to_string().parse() {
                res.headers_mut().insert("x-trace-id", val);
            }
            res.headers_mut().insert(
                header::REFERRER_POLICY,
                header::HeaderValue::from_static("no-referrer"),
            );
            res.headers_mut().insert(
                header::CACHE_CONTROL,
                header::HeaderValue::from_static("no-store"),
            );
            res
        })
        .await
}

#[derive(Debug, thiserror::Error)]
#[error("{0} {1}")]
pub struct ApiError(StatusCode, String);
#[derive(Clone)]
struct Handled;
impl ApiError {
    fn public(status: StatusCode, msg: &str) -> Self {
        Self(
            status,
            if sensitive(msg) || msg.contains(['\n', '\r']) {
                "操作失败，请联系管理员".into()
            } else {
                msg.into()
            },
        )
    }
    pub fn bad(msg: &str) -> Self {
        Self::public(StatusCode::BAD_REQUEST, msg)
    }
    pub fn forbidden(msg: &str) -> Self {
        Self::public(StatusCode::FORBIDDEN, msg)
    }
    pub fn conflict(msg: &str) -> Self {
        Self::public(StatusCode::CONFLICT, msg)
    }
    pub fn not_found(msg: &str) -> Self {
        Self::public(StatusCode::NOT_FOUND, msg)
    }
    pub fn unavailable(msg: &str) -> Self {
        Self::public(StatusCode::SERVICE_UNAVAILABLE, msg)
    }
    pub fn internal(_msg: &str) -> Self {
        Self(StatusCode::INTERNAL_SERVER_ERROR, "内部服务异常".into())
    }
    fn unauthorized() -> Self {
        Self(
            StatusCode::UNAUTHORIZED,
            "请重新登录或检查账号与密码".into(),
        )
    }
}
impl From<sqlx::Error> for ApiError {
    fn from(err: sqlx::Error) -> Self {
        if let Some(e) = err.as_database_error() {
            match e.code().as_deref() {
                Some("RH001") => return Self::forbidden("请先完成企业入驻并开通有效套餐"),
                Some("RH002") => {
                    return Self::conflict("企业仓库额度已用完，请升级套餐或解除仓库绑定");
                }
                Some("RH003") => return Self::conflict("企业成员席位已用完，请升级套餐或释放席位"),
                Some("RH004") => return Self::conflict("企业余额不足，请充值后再试"),
                Some("RH005") => return Self::conflict("流水金额不一致，请核对订单"),
                _ => {}
            }
            tracing::error!(trace_id=%trace_id(),sqlstate=?e.code(),"database operation failed");
            if e.is_unique_violation() || e.is_foreign_key_violation() {
                return Self::conflict("记录重复或关联无效");
            }
            if e.is_check_violation() {
                return Self::bad("数据不符合约束");
            }
        }
        Self::unavailable("数据库暂不可用")
    }
}
impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let code = self
            .0
            .canonical_reason()
            .unwrap_or("error")
            .to_uppercase()
            .replace(' ', "_");
        let mut response = (
            self.0,
            Json(json!({"code":code,"message":self.1,"trace_id":trace_id()})),
        )
            .into_response();
        response.extensions_mut().insert(Handled);
        response
    }
}

#[derive(Clone, Debug, Serialize, sqlx::FromRow)]
pub struct User {
    pub id: Uuid,
    pub email: String,
}

fn cookie<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|c| c.to_str().ok())
        .flat_map(|c| c.split(';'))
        .find_map(|c| {
            c.trim()
                .split_once('=')
                .filter(|p| p.0 == name)
                .map(|p| p.1)
        })
}

fn session_key(app: &App, h: &HeaderMap) -> Result<String, ApiError> {
    Ok(app.digest(
        "session",
        cookie(h, "rh_session").ok_or_else(ApiError::unauthorized)?,
    ))
}
/// Applied by the API router to endpoints reserved for workspace accounts.
#[derive(Clone, Copy)]
pub struct WorkspaceOnly;

impl FromRequestParts<App> for User {
    type Rejection = ApiError;
    async fn from_request_parts(parts: &mut Parts, app: &App) -> Result<Self, ApiError> {
        if !parts.method.is_safe() {
            check_origin(app, &parts.headers)?;
        }
        let (id, email, platform): (Uuid, String, bool) = sqlx::query_as(
            "SELECT u.id,coalesce(u.email,''),u.is_admin
            FROM sessions s JOIN users u ON u.id=s.user_id
            WHERE s.digest=$1 AND s.expires_at>now() AND u.active AND u.verified_at IS NOT NULL",
        )
        .bind(session_key(app, &parts.headers)?)
        .fetch_optional(&app.db)
        .await?
        .ok_or_else(ApiError::unauthorized)?;
        if platform && parts.extensions.get::<WorkspaceOnly>().is_some() {
            return Err(ApiError::forbidden(
                "平台管理员不能访问用户工作区，请使用个人或企业账号",
            ));
        }
        Ok(Self { id, email })
    }
}

fn check_origin(app: &App, h: &HeaderMap) -> Result<(), ApiError> {
    if h.get(header::ORIGIN)
        .is_some_and(|o| o != app.public_url.as_str())
        || h.get("sec-fetch-site").is_some_and(|o| o == "cross-site")
    {
        return Err(ApiError::forbidden("请使用本站页面"));
    }
    Ok(())
}

#[derive(Clone, Debug, sqlx::FromRow)]
pub struct Job {
    pub id: Uuid,
    pub space_id: Uuid,
    pub repo_id: Uuid,
    pub kind: String,
    pub payload: Value,
    pub attempt: i32,
    pub trace_id: Uuid,
}

pub async fn enqueue(
    conn: &mut PgConnection,
    sid: Uuid,
    rid: Uuid,
    kind: &str,
    key: &str,
    payload: Value,
) -> Result<Uuid, ApiError> {
    sqlx::query_scalar(
        "
        INSERT INTO outbox_events(space_id,repo_id,kind,dedupe_key,payload,trace_id) SELECT
            $1,$2,$3,$4,$5,$6
        FROM repositories
        WHERE space_id=$1 AND id=$2
        ON CONFLICT(repo_id,kind,dedupe_key) DO UPDATE SET dedupe_key=excluded.dedupe_key
        RETURNING id
    ",
    )
    .bind(sid)
    .bind(rid)
    .bind(kind)
    .bind(key)
    .bind(payload)
    .bind(trace_id())
    .fetch_optional(conn)
    .await?
    .ok_or_else(|| ApiError::forbidden("仓库不可用"))
}

pub async fn fence(conn: &mut PgConnection, job: &Job) -> Result<(), ApiError> {
    sqlx::query(
        "
        WITH locked AS MATERIALIZED (SELECT status,lease_until,attempt
        FROM outbox_events
        WHERE id=$1 AND space_id=$2 AND repo_id=$3
        FOR UPDATE) SELECT 1
        FROM locked
        WHERE attempt=$4 AND status='running' AND lease_until>clock_timestamp()
    ",
    )
    .bind(job.id)
    .bind(job.space_id)
    .bind(job.repo_id)
    .bind(job.attempt)
    .fetch_optional(conn)
    .await?
    .ok_or_else(|| ApiError::conflict("任务租约失效"))?;
    Ok(())
}
// Keep audit details useful while stripping secret-bearing fields recursively.
fn redact(value: &mut Value) {
    match value {
        Value::Array(items) => items.iter_mut().for_each(redact),
        Value::Object(fields) => {
            for (key, field) in fields {
                let k = key.to_ascii_lowercase();
                if [
                    "secret",
                    "token",
                    "password",
                    "cipher",
                    "cookie",
                    "authorization",
                    "api_key",
                    "access_key",
                    "credential",
                    "private_key",
                    "verifier",
                ]
                .iter()
                .any(|part| k.contains(part))
                    || matches!(
                        k.as_str(),
                        "body" | "code" | "diff" | "source_code" | "prompt" | "raw"
                    )
                {
                    *field = Value::String("[redacted]".into());
                } else {
                    redact(field);
                }
            }
        }
        Value::String(s) if sensitive(s) => *s = "[redacted]".into(),
        _ => {}
    }
}

fn sensitive(s: &str) -> bool {
    let lower = s.to_ascii_lowercase();
    lower.len() > 512
        || lower.starts_with("v1.")
        || [
            "bearer ",
            "password=",
            "token=",
            "secret=",
            "postgres://",
            "postgresql://",
            "redis://",
            "authorization:",
            "-----begin ",
        ]
        .iter()
        .any(|pattern| lower.contains(pattern))
}

pub async fn audit(
    conn: &mut PgConnection,
    sid: Uuid,
    rid: Option<Uuid>,
    uid: Option<Uuid>,
    action: &str,
    mut detail: Value,
) -> Result<(), ApiError> {
    if let Some(repo) = rid {
        sqlx::query("SELECT 1 FROM repositories WHERE id=$1 AND space_id=$2")
            .bind(repo)
            .bind(sid)
            .fetch_optional(&mut *conn)
            .await?
            .ok_or_else(denied)?;
    }
    redact(&mut detail);
    sqlx::query(
        "
        WITH event AS ( INSERT INTO audit_events(space_id,repo_id,user_id,action,detail,trace_id)
            VALUES($1,$2,$3,$4,$5,$6)
        RETURNING * ) INSERT INTO notifications(space_id,repo_id,user_id,action,event_id) SELECT
            e.space_id,e.repo_id,m.user_id,e.action,e.id
        FROM event e
        JOIN memberships m ON m.space_id=e.space_id AND m.active
        LEFT JOIN repo_members rm ON rm.space_id=e.space_id AND rm.repo_id=e.repo_id AND
            rm.user_id=m.user_id
        WHERE (e.repo_id IS NULL AND (m.role IN ('owner','admin') OR m.user_id=e.user_id)) OR
            (rm.active AND (rm.role IN ('owner','admin','reviewer') OR m.user_id=e.user_id))
    ",
    )
    .bind(sid)
    .bind(rid)
    .bind(uid)
    .bind(action)
    .bind(detail)
    .bind(trace_id())
    .execute(conn)
    .await?;
    Ok(())
}

pub async fn require_space(
    app: &App,
    uid: Uuid,
    sid: Uuid,
    permission: &str,
) -> Result<(), ApiError> {
    sqlx::query(
        "
        SELECT 1
        FROM memberships m
        JOIN users u ON u.id=m.user_id
        WHERE m.space_id=$1 AND m.user_id=$2 AND m.active AND u.active AND rh_can(NULL,m.role,$3)
    ",
    )
    .bind(sid)
    .bind(uid)
    .bind(permission)
    .fetch_optional(&app.db)
    .await?
    .ok_or_else(denied)?;
    Ok(())
}

pub async fn require_repo(
    app: &App,
    uid: Uuid,
    rid: Uuid,
    permission: &str,
) -> Result<Uuid, ApiError> {
    sqlx::query_scalar(
        "
        SELECT r.space_id
        FROM repositories r
        JOIN repo_members rm ON r.id=rm.repo_id AND r.space_id=rm.space_id
        JOIN memberships m ON m.space_id=rm.space_id AND m.user_id=rm.user_id
        JOIN users u ON u.id=m.user_id
        WHERE r.id=$1 AND m.user_id=$2 AND rm.active AND m.active AND u.active AND (r.mode='team' OR
            r.owner_id=$2) AND rh_can(r.id,rm.role,$3)
    ",
    )
    .bind(rid)
    .bind(uid)
    .bind(permission)
    .fetch_optional(&app.db)
    .await?
    .ok_or_else(denied)
}

fn denied() -> ApiError {
    ApiError::forbidden("资源不存在或无权操作")
}
use axum::extract::{Path, Query, State};
use axum::routing::{delete, get, post, put};
use utoipa::ToSchema;
type Reply = Result<Json<Value>, ApiError>;
fn ok() -> Reply {
    Ok(Json(json!({"ok":true})))
}
mod access;
mod schema;
use schema::*;
mod auth;
mod github;
mod oauth;
mod quick;
mod retention;
mod sms;
pub use auth::init_admin;
pub use retention::purge_expired_identity_data;
pub fn routes() -> Router<App> {
    auth::routes()
        .merge(access::routes())
        .merge(oauth::routes())
        .merge(quick::routes())
        .merge(sms::routes())
        .merge(github::routes())
}

pub fn openapi() -> utoipa::openapi::OpenApi {
    let mut doc = auth::openapi();
    doc.merge(access::openapi());
    doc.merge(oauth::openapi());
    doc.merge(quick::openapi());
    doc.merge(sms::openapi());
    doc.merge(github::openapi());
    use utoipa::openapi::security::{ApiKey, ApiKeyValue, SecurityRequirement, SecurityScheme};
    doc.components.get_or_insert_default().add_security_scheme(
        "reviewhubSession",
        SecurityScheme::ApiKey(ApiKey::Cookie(ApiKeyValue::new("rh_session"))),
    );
    for (path, item) in &mut doc.paths.paths {
        let public = path.starts_with("/api/v1/auth/")
            && !path.ends_with("/bind")
            && !path.ends_with("/logout");
        for op in [
            &mut item.get,
            &mut item.post,
            &mut item.put,
            &mut item.delete,
        ]
        .into_iter()
        .flatten()
        {
            if let Some(id) = &mut op.operation_id {
                id.insert_str(0, "foundation_");
            }
            if public {
                continue;
            }
            op.security = Some(vec![SecurityRequirement::new(
                "reviewhubSession",
                Vec::<String>::new(),
            )]);
        }
    }
    doc
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn openapi_covers_public_and_authenticated_operations() {
        let doc = serde_json::to_value(openapi()).unwrap();
        assert_eq!(
            doc["components"]["securitySchemes"]["reviewhubSession"]["name"],
            "rh_session"
        );
        assert!(doc["paths"]["/api/v1/me"]["get"]["security"].is_array());
        assert!(doc["paths"]["/api/v1/auth/login"]["post"]["security"].is_null());
        for field in [
            "sms_access_key_id",
            "sms_access_key_secret",
            "github_client_secret",
        ] {
            let schemas = &doc["components"]["schemas"];
            assert_eq!(
                schemas["QuickUpdate"]["properties"][field]["writeOnly"],
                true
            );
            assert!(schemas["QuickConfig"]["properties"].get(field).is_none());
        }
        let mut count = 0;
        for (path, item) in doc["paths"].as_object().unwrap() {
            assert!(path.starts_with("/api/v1/"));
            for operation in item.as_object().unwrap().values() {
                if operation.get("operationId").is_some() {
                    assert!(operation["responses"]["default"].is_object());
                    count += 1;
                }
            }
        }
        assert_eq!(count, 37 + 4 + 5 + 4 + 1);
        for (method, path) in [
            ("get", "system/quick-login"),
            ("get", "system/git-oauth"),
            ("put", "system/quick-login"),
            ("post", "me/email/send"),
            ("post", "me/email/bind"),
            ("post", "auth/sms/send"),
            ("post", "auth/sms/login"),
            ("post", "me/phone/send"),
            ("post", "me/phone/bind"),
            ("delete", "me/phone"),
            ("post", "auth/github/login"),
            ("get", "auth/github/callback"),
            ("post", "me/github/bind"),
            ("delete", "me/github"),
        ] {
            let op = &doc["paths"][format!("/api/v1/{path}")][method];
            assert!(op["operationId"].is_string(), "{method} {path}");
            assert_eq!(op["security"].is_array(), !path.starts_with("auth/"));
        }
        fn verify_refs(value: &Value, doc: &Value) {
            match value {
                Value::Object(map) => {
                    if let Some(uri) = value["$ref"].as_str() {
                        assert!(
                            doc.pointer(uri.strip_prefix('#').unwrap()).is_some(),
                            "unresolved ref {uri}"
                        );
                    }
                    for val in map.values() {
                        verify_refs(val, doc);
                    }
                }
                Value::Array(items) => items.iter().for_each(|v| verify_refs(v, doc)),
                _ => {}
            }
        }
        verify_refs(&doc, &doc);
    }
    #[test]
    fn errors_and_audit_hide_credentials() {
        let mut obj = json!({"token_cipher":"sensitive","sms_access_key_id":"sensitive","nested":[{"password":"sensitive","note":"Bearer sensitive"}],"status":"ok"});
        redact(&mut obj);
        assert!(!obj.to_string().contains("sensitive"));
        assert_eq!(obj["status"], "ok");
        assert!(
            !ApiError::bad("postgres://user:sensitive@db")
                .to_string()
                .contains("sensitive")
        );
        assert!(
            !ApiError::internal("sensitive")
                .to_string()
                .contains("sensitive")
        );
    }
    #[test]
    fn cookie_names_are_exact() {
        let mut headers = HeaderMap::new();
        headers.insert(
            header::COOKIE,
            header::HeaderValue::from_static("other_rh_session=x; rh_session=y"),
        );
        assert_eq!(cookie(&headers, "rh_session"), Some("y"));
        assert_eq!(cookie(&headers, "rh_oauth"), None);
    }
}
