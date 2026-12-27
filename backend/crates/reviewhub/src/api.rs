use crate::{paused, schema_ready};
use axum::{
    Json, Router,
    body::{Body, to_bytes},
    extract::{ConnectInfo, MatchedPath, Path, Query, Request, State},
    http::{HeaderValue, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use foundation::{ApiError as Error, App, User};
use hmac::{Hmac, Mac};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    net::SocketAddr,
    time::{Duration, Instant},
};
use tokio::time::timeout;
use tower_http::{limit::RequestBodyLimitLayer, timeout::TimeoutLayer};
use utoipa::OpenApi;
use uuid::Uuid;
type Reply = Result<Json<Value>, Error>;
const LIMIT: usize = 2 * 1024 * 1024;

#[utoipa::path(get,path="/health/live",responses((status=200,description="进程存活")))]
async fn live() -> Json<Value> {
    Json(json!({"live":true}))
}

#[utoipa::path(get,path="/health/ready",responses((status=200,description="依赖与迁移正常"),(status=503,description="服务降级或恢复暂停")))]
async fn ready(State(app): State<App>) -> Response {
    let check = async {
        let pg = sqlx::query("SELECT 1").execute(&app.db).await.is_ok();
        let migrated = pg && schema_ready(&app.db).await.unwrap_or(false);
        let frozen = !migrated || paused(&app.db).await.unwrap_or(true);
        (pg, migrated, frozen)
    };
    let ping = async {
        let mut c = app.redis.get_multiplexed_async_connection().await?;
        redis::cmd("PING").query_async::<String>(&mut c).await
    };
    let (db, cache) = tokio::join!(
        timeout(Duration::from_secs(3), check),
        timeout(Duration::from_secs(2), ping)
    );
    let (postgres, migrations, maintenance) = db.unwrap_or((false, false, true));
    let redis = matches!(cache, Ok(Ok(_)));
    let ok = postgres && migrations && redis && !maintenance;
    (if ok{StatusCode::OK}else{StatusCode::SERVICE_UNAVAILABLE},Json(json!({"ready":ok,"postgres":postgres,"migrations":migrations,"redis":redis,"paused":maintenance}))).into_response()
}

#[utoipa::path(get,path="/api/v1/system/overview",responses((status=200,description="全站统计，仅返回汇总数量"),(status=403,description="需要平台管理员权限")))]
async fn overview(State(app): State<App>, user: User) -> Reply {
    let stats = sqlx::query_scalar(
        "SELECT jsonb_build_object(
            'accounts', (SELECT count(*) FROM users WHERE active AND verified_at IS NOT NULL),
            'teams', (SELECT count(*) FROM spaces WHERE kind='team'),
            'companies', (SELECT count(*) FROM saas_companies WHERE status='active'),
            'applications', (SELECT count(*) FROM saas_companies WHERE status='pending'),
            'repositories', (SELECT count(*) FROM repositories WHERE status='active'),
            'reviews_24h', (SELECT count(*) FROM review_runs WHERE created_at >= now()-interval '24 hours'),
            'models', (SELECT count(*) FROM platform_models WHERE enabled),
            'plans', (SELECT count(*) FROM saas_plans WHERE enabled),
            'personal_plans', (SELECT count(*) FROM saas_plans WHERE enabled AND audience='personal'),
            'saas', (SELECT enabled FROM saas_settings WHERE singleton)
        ) FROM users WHERE id=$1 AND active AND is_admin",
    ).bind(user.id).fetch_optional(&app.db).await?
        .ok_or_else(||Error::forbidden("需要平台管理员权限"))?;
    Ok(Json(stats))
}

#[utoipa::path(get,path="/api/v1/metrics",responses((status=200,description="系统管理员可见的队列与库容量指标"),(status=403,description="需要系统管理员权限")))]
async fn metrics(State(app): State<App>, user: User) -> Reply {
    let admin: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT FROM users WHERE id=$1 AND active AND is_admin)")
            .bind(user.id)
            .fetch_one(&app.db)
            .await?;
    if !admin {
        return Err(Error::forbidden("需要系统管理员权限"));
    }
    let stats:Vec<Value>=sqlx::query_scalar("SELECT jsonb_build_object('kind',kind,'status',status,'count',count(*),'oldest_seconds',extract(epoch FROM now()-min(created_at))::bigint)
 FROM outbox_events WHERE status<>'done' GROUP BY kind,status ORDER BY kind,status").fetch_all(&app.db).await?;
    let bytes: i64 = sqlx::query_scalar("SELECT pg_database_size(current_database())")
        .fetch_one(&app.db)
        .await?;
    let redis = async {
        let mut c = app.redis.get_multiplexed_async_connection().await?;
        let mut lengths = json!({});
        for kind in ["events", "reviews", "writebacks", "dead"] {
            let key = format!("{}:stream:{kind}", app.prefix);
            lengths[kind] = json!(
                redis::cmd("XLEN")
                    .arg(key)
                    .query_async::<i64>(&mut c)
                    .await?
            );
        }
        Ok::<_, redis::RedisError>(lengths)
    };
    let streams = timeout(Duration::from_secs(2), redis)
        .await
        .ok()
        .and_then(Result::ok);
    Ok(Json(
        json!({"queue":stats,"streams":streams,"postgres_bytes":bytes,"pool_size":app.db.size(),"pool_idle":app.db.num_idle()}),
    ))
}

#[derive(Deserialize)]
struct Page {
    page: Option<i64>,
    page_size: Option<i64>,
}
#[utoipa::path(get,path="/api/v1/repos/{rid}/dead-letters",params(("rid"=Uuid,Path),("page"=Option<i64>,Query),("page_size"=Option<i64>,Query)),responses((status=200,description="死信分页列表，不含载荷")))]
async fn dead(
    State(app): State<App>,
    user: User,
    Path(rid): Path<Uuid>,
    Query(p): Query<Page>,
) -> Reply {
    let sid = foundation::require_repo(&app, user.id, rid, "manage").await?;
    let size = p.page_size.unwrap_or(20).clamp(1, 100);
    let offset = (p.page.unwrap_or(1).clamp(1, 1_000_000) - 1) * size;
    let result:Value=sqlx::query_scalar("WITH dead AS (SELECT id,kind,attempt,last_error,trace_id,updated_at FROM outbox_events
 WHERE repo_id=$1 AND space_id=$2 AND status='dead') SELECT jsonb_build_object('total',(SELECT count(*) FROM dead),
 'items',coalesce((SELECT jsonb_agg(d) FROM (SELECT * FROM dead ORDER BY updated_at DESC,id LIMIT $3 OFFSET $4) d),'[]'::jsonb))")
 .bind(rid).bind(sid).bind(size).bind(offset).fetch_one(&app.db).await?;
    Ok(Json(result))
}
#[derive(Deserialize, utoipa::ToSchema)]
struct Replay {
    attempt: i32,
}
#[utoipa::path(post,path="/api/v1/repos/{rid}/dead-letters/{id}/retry",params(("rid"=Uuid,Path),("id"=Uuid,Path)),request_body=Replay,responses((status=200,description="重新排队"),(status=409,description="任务状态已改变")))]
async fn retry(
    State(app): State<App>,
    user: User,
    Path((rid, id)): Path<(Uuid, Uuid)>,
    Json(body): Json<Replay>,
) -> Reply {
    let sid = foundation::require_repo(&app, user.id, rid, "manage").await?;
    let mut tx = app.db.begin().await?;
    let changed=sqlx::query("UPDATE outbox_events o SET status='pending',available_at=now(),lease_until=NULL,updated_at=now(),dead_notified=false,retry_base=attempt
 WHERE o.repo_id=$1 AND o.space_id=$2 AND o.id=$3 AND o.status='dead' AND o.attempt=$4 AND EXISTS
 (SELECT FROM repositories r JOIN repo_members rm ON r.id=rm.repo_id JOIN memberships m ON m.user_id=rm.user_id AND m.space_id=r.space_id
 WHERE r.id=$1 AND r.status='active' AND rm.user_id=$5 AND m.active AND rm.active AND rh_can(r.id,rm.role,'manage') FOR SHARE)")
 .bind(rid).bind(sid).bind(id).bind(body.attempt).bind(user.id).execute(&mut *tx).await?;
    if changed.rows_affected() != 1 {
        return Err(Error::conflict("任务状态变化或仓库不可用"));
    }
    foundation::audit(
        &mut tx,
        sid,
        Some(rid),
        Some(user.id),
        "queue.retry",
        json!({"id":id,"attempt":body.attempt}),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(json!({"id":id,"status":"pending"})))
}

fn hash(s: impl AsRef<[u8]>) -> String {
    hex::encode(Sha256::digest(s))
}
pub(crate) async fn limited(app: &App, scope: String, max: i64) -> Result<bool, redis::RedisError> {
    let mut c = app.redis.get_multiplexed_async_connection().await?;
    let n:i64=redis::Script::new("local n=redis.call('INCR',KEYS[1]); if n==1 then redis.call('EXPIRE',KEYS[1],60) end; return n")
 .key(format!("{}:limit:{}",app.prefix,hash(scope))).invoke_async(&mut c).await?;
    Ok(n > max)
}

// Use the matched route template, never a client-supplied path or workspace ID.
// Unclassified authenticated routes are workspace-only. Each platform operation
// also checks its own privileges. OAuth setup requires an explicit invitation.
fn platform_route(path: &str) -> bool {
    path.starts_with("/api/v1/system/")
        || path.starts_with("/api/v1/auth/")
        || path.starts_with("/api/v1/me/")
        || matches!(
            path,
            "/api/v1/me"
                | "/api/v1/metrics"
                | "/api/v1/plans"
                | "/api/v1/companies/{sid}/ledger"
                | "/api/v1/companies/{sid}/orders/{id}/sync"
                | "/api/v1/git-instances/{id}/oauth"
                | "/api/v1/invitations/{id}/accept"
        )
}

async fn guard(State(app): State<App>, mut req: Request, next: Next) -> Result<Response, Error> {
    if !req
        .extensions()
        .get::<MatchedPath>()
        .is_some_and(|p| platform_route(p.as_str()))
    {
        req.extensions_mut().insert(foundation::WorkspaceOnly);
    }
    if paused(&app.db).await.unwrap_or(true) {
        return Err(Error::unavailable("服务维护中"));
    }
    let path = req.uri().path();
    let hook = path.starts_with("/hooks/");
    let auth = path.starts_with("/api/v1/auth/") && !req.method().is_safe();
    let model_test = (path.starts_with("/api/v1/agents/") || path.starts_with("/api/v1/models/"))
        && path.ends_with("/test")
        && !req.method().is_safe();
    if hook || auth || model_test {
        let ip = req
            .extensions()
            .get::<ConnectInfo<SocketAddr>>()
            .map(|v| v.0.ip().to_string())
            .unwrap_or_default();
        let (scope, max) = if hook {
            (format!("hook:{path}"), 1200)
        } else if model_test {
            (format!("model_test:{ip}"), 120)
        } else {
            (format!("auth:{ip}"), 600)
        };
        match timeout(Duration::from_millis(400), limited(&app, scope, max)).await {
            Ok(Ok(true)) => return Ok(StatusCode::TOO_MANY_REQUESTS.into_response()),
            Ok(Ok(false)) => {}
            _ if hook => {
                tracing::warn!("webhook limiter unavailable, preserving database ingestion")
            }
            _ => return Err(Error::unavailable("限流服务暂不可用")),
        }
    }
    if hook || req.method().is_safe() {
        return Ok(next.run(req).await);
    }
    let Some(key) = req.headers().get("idempotency-key") else {
        return Ok(next.run(req).await);
    };
    if !(1..=128).contains(&key.len()) || key.to_str().is_err() {
        return Err(Error::bad("幂等键无效"));
    }
    // Persist only fingerprints and the outcome status. Never cache a privileged body,
    // credentials or Set-Cookie for replay after a permission or session change.
    let key_hash = hash(key.as_bytes());
    let session = req
        .headers()
        .get_all("cookie")
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|s| s.split(';'))
        .find_map(|s| s.trim().strip_prefix("rh_session="))
        .unwrap_or_default();
    let scope = hash(session);
    let (parts, body) = req.into_parts();
    let bytes = to_bytes(body, LIMIT)
        .await
        .map_err(|_| Error::bad("请求体过大"))?;
    let secret = std::env::var("SESSION_SECRET").map_err(|_| Error::internal("配置错误"))?;
    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes())
        .map_err(|_| Error::internal("配置错误"))?;
    mac.update(
        format!(
            "request:{} {} {} {}",
            scope, key_hash, parts.method, parts.uri
        )
        .as_bytes(),
    );
    mac.update(&[0]);
    mac.update(&bytes);
    let fingerprint = hex::encode(mac.finalize().into_bytes());
    let row:(String,Option<i32>,bool)=sqlx::query_as("WITH inserted AS (
 INSERT INTO rh_requests(scope,key_hash,fingerprint) VALUES($1,$2,$3) ON CONFLICT DO NOTHING RETURNING fingerprint,status)
 SELECT fingerprint,status,true FROM inserted UNION ALL SELECT fingerprint,status,false FROM rh_requests WHERE scope=$1 AND key_hash=$2 LIMIT 1")
 .bind(&scope).bind(&key_hash).bind(&fingerprint).fetch_optional(&app.db).await?.ok_or_else(||Error::conflict("请求处理中"))?;
    if !row.2 {
        if row.0 != fingerprint {
            return Err(Error::conflict("幂等键已用于其他请求"));
        }
        let mut response = Error::conflict("请求已接收，请刷新查询结果").into_response();
        if let Some(status) = row
            .1
            .and_then(|s| HeaderValue::try_from(s.to_string()).ok())
        {
            response
                .headers_mut()
                .insert("idempotency-original-status", status);
        }
        return Ok(response);
    }
    let response = next
        .run(Request::from_parts(parts, Body::from(bytes)))
        .await;
    sqlx::query("UPDATE rh_requests SET status=$3 WHERE scope=$1 AND key_hash=$2")
        .bind(&scope)
        .bind(&key_hash)
        .bind(i32::from(response.status().as_u16()))
        .execute(&app.db)
        .await?;
    Ok(response)
}
async fn log(req: Request, next: Next) -> Response {
    let started = Instant::now();
    let path = req
        .extensions()
        .get::<MatchedPath>()
        .map(|p| p.as_str().to_owned())
        .unwrap_or_default();
    let method = req.method().to_string();
    let r = next.run(req).await;
    if !path.starts_with("/health/") {
        tracing::info!(
            trace_id = r
                .headers()
                .get("x-trace-id")
                .and_then(|v| v.to_str().ok())
                .unwrap_or_default(),
            method,
            route = path,
            status = r.status().as_u16(),
            duration_ms = started.elapsed().as_millis(),
            "http request"
        );
    }
    r
}
#[derive(OpenApi)]
#[openapi(
    paths(live, ready, overview, metrics, dead, retry),
    components(schemas(Replay))
)]
struct Schema;
pub fn schema() -> utoipa::openapi::OpenApi {
    let mut doc = Schema::openapi();
    doc.info.title = "ReviewHub".into();
    doc.merge(foundation::openapi());
    doc.merge(forge::openapi());
    doc.merge(reviews::openapi());
    doc.merge(crate::companies::openapi());
    doc.merge(crate::alipay::openapi());
    doc
}
pub fn router(app: App) -> Router {
    let api = foundation::routes()
        .merge(forge::routes())
        .merge(reviews::routes())
        .merge(crate::companies::routes())
        .merge(crate::alipay::routes())
        .route("/system/overview", get(overview))
        .route("/metrics", get(metrics))
        .route("/repos/{rid}/dead-letters", get(dead))
        .route("/repos/{rid}/dead-letters/{id}/retry", post(retry));
    Router::new()
        .nest("/api/v1", api)
        .merge(forge::hooks())
        .layer(middleware::from_fn_with_state(app.clone(), guard))
        .route("/health/live", get(live))
        .route("/health/ready", get(ready))
        .route("/api/v1/openapi.json", get(|| async { Json(schema()) }))
        .layer(RequestBodyLimitLayer::new(LIMIT))
        .layer(TimeoutLayer::with_status_code(
            StatusCode::REQUEST_TIMEOUT,
            Duration::from_secs(90),
        ))
        .layer(middleware::from_fn(foundation::trace))
        .layer(middleware::from_fn(log))
        .with_state(app)
}
