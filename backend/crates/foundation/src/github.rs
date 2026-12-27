//! Site login only. No repository clients, instance identities or forge permissions.
use super::*;
use axum::{extract::rejection::QueryRejection, response::Redirect};
use provider::{Profile, Provider};

mod provider;

#[derive(sqlx::FromRow)]
struct Config {
    version: i64,
    github_registration: bool,
    github_client_id: String,
    github_client_secret_cipher: String,
}

impl Config {
    async fn load(app: &App) -> Result<Self, ApiError> {
        sqlx::query_as(
            "SELECT version, github_registration, github_client_id, github_client_secret_cipher
             FROM quick_login_settings WHERE singleton AND github_enabled AND github_client_id <> ''
             AND github_client_secret_cipher IS NOT NULL",
        )
        .fetch_optional(&app.db)
        .await?
        .ok_or_else(|| ApiError::forbidden("GitHub 登录未开启"))
    }
}

fn callback_url(app: &App) -> String {
    format!("{}/api/v1/auth/github/callback", app.public_url)
}

fn browser_cookie(app: &App) -> &'static str {
    if app.public_url.starts_with("https://") {
        "__Host-rh_github"
    } else {
        "rh_github"
    }
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
struct GithubStart {}

#[utoipa::path(
    post, path = "/api/v1/auth/github/login", request_body = GithubStart,
    responses((status = 200, body = OAuthStart), (status = "default", body = Failure))
)]
async fn github_login(
    State(app): State<App>,
    h: HeaderMap,
    Json(_input): Json<GithubStart>,
) -> Result<Response, ApiError> {
    check_origin(&app, &h)?;
    begin(&app, &h, None).await
}

#[utoipa::path(
    post, path = "/api/v1/me/github/bind", request_body = GithubStart,
    responses((status = 200, body = OAuthStart), (status = "default", body = Failure))
)]
async fn github_bind(
    State(app): State<App>,
    user: User,
    h: HeaderMap,
    Json(_input): Json<GithubStart>,
) -> Result<Response, ApiError> {
    begin(&app, &h, Some(user.id)).await
}

async fn begin(app: &App, h: &HeaderMap, uid: Option<Uuid>) -> Result<Response, ApiError> {
    let config = Config::load(app).await?;
    auth::limit(app, "github-start", "site", 120, 60).await?;
    if let Some(id) = uid {
        auth::limit(app, "github-bind", &id.to_string(), 12, 600).await?;
        if sqlx::query("SELECT 1 FROM github_identities WHERE user_id=$1")
            .bind(id)
            .fetch_optional(&app.db)
            .await?
            .is_some()
        {
            return Err(ApiError::conflict("请先解除现有 GitHub 绑定"));
        }
    }
    let registration = uid.is_none()
        && config.github_registration
        && auth::mode(&mut *app.db.acquire().await?).await? == "open";
    let state = random();
    let browser = random();
    let verifier = random();
    let url = Provider::load(app)?.authorize(
        &config.github_client_id,
        &callback_url(app),
        &state,
        &verifier,
        registration,
    )?;
    sqlx::query(
        "INSERT INTO github_states(digest,browser_digest,settings_version,registration_requested,
            user_id,session_digest,encrypted_verifier,expires_at)
         VALUES ($1,$2,$3,$4,$5,$6,$7,clock_timestamp()+interval '5 minutes')",
    )
    .bind(app.digest("github-state", &state))
    .bind(app.digest("github-browser", &browser))
    .bind(config.version)
    .bind(registration)
    .bind(uid)
    .bind(session_key(app, h).ok())
    .bind(app.seal(&verifier)?)
    .execute(&app.db)
    .await?;
    let mut res = Json(json!({"authorization_url":url.as_str()})).into_response();
    auth::set_cookie(app, &mut res, browser_cookie(app), &browser, 300)?;
    Ok(res)
}

#[derive(Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in=Query)]
struct GithubCallback {
    state: String,
    code: Option<String>,
    error: Option<String>,
}

#[derive(sqlx::FromRow)]
struct Flow {
    settings_version: i64,
    registration_requested: bool,
    user_id: Option<Uuid>,
    session_digest: Option<String>,
    encrypted_verifier: String,
    expires_at: chrono::DateTime<chrono::Utc>,
}

enum FailureKind {
    Invalid,
    Link,
    Registration,
}

impl From<ApiError> for FailureKind {
    fn from(_: ApiError) -> Self {
        Self::Invalid
    }
}
impl From<sqlx::Error> for FailureKind {
    fn from(_: sqlx::Error) -> Self {
        Self::Invalid
    }
}

#[utoipa::path(
    get, path = "/api/v1/auth/github/callback", params(GithubCallback),
    responses((status = 303), (status = "default", body = Failure))
)]
async fn github_callback(
    State(app): State<App>,
    h: HeaderMap,
    query: Result<Query<GithubCallback>, QueryRejection>,
) -> Result<Response, ApiError> {
    // Never echo extractor errors, provider messages, query parameters or a caller's redirect.
    let result = match query {
        Ok(Query(q)) => complete(&app, &h, q).await,
        Err(_) => Err(FailureKind::Invalid),
    };
    let target = match result {
        Ok(_) => "/",
        Err(FailureKind::Link) => "/?quick_error=github_link",
        Err(FailureKind::Registration) => "/?quick_error=github_registration",
        Err(FailureKind::Invalid) => "/?quick_error=github",
    };
    let mut res = Redirect::to(target).into_response();
    if let Ok(Some(key)) = result {
        auth::set_cookie(&app, &mut res, "rh_session", &key, 43200)?;
    }
    auth::set_cookie(&app, &mut res, browser_cookie(&app), "", 0)?;
    Ok(res)
}

async fn complete(
    app: &App,
    h: &HeaderMap,
    q: GithubCallback,
) -> Result<Option<String>, FailureKind> {
    let browser = cookie(h, browser_cookie(app)).ok_or(FailureKind::Invalid)?;
    if q.state.len() != 64 || browser.len() != 64 {
        return Err(FailureKind::Invalid);
    }
    // Persist consumption independently of upstream calls and the account transaction.
    let flow: Flow = sqlx::query_as(
        "DELETE FROM github_states
         WHERE digest=$1 AND browser_digest=$2 AND expires_at>clock_timestamp()
         RETURNING settings_version, registration_requested, user_id, session_digest,
                   encrypted_verifier, expires_at",
    )
    .bind(app.digest("github-state", &q.state))
    .bind(app.digest("github-browser", browser))
    .fetch_optional(&app.db)
    .await?
    .ok_or(FailureKind::Invalid)?;
    let code = q
        .code
        .filter(|c| !c.is_empty() && c.len() <= 1024 && c.bytes().all(|b| b.is_ascii_graphic()))
        .ok_or(FailureKind::Invalid)?;
    if q.error.is_some() || flow.session_digest != session_key(app, h).ok() {
        return Err(FailureKind::Invalid);
    }
    let config = Config::load(app).await?;
    if config.version != flow.settings_version {
        return Err(FailureKind::Invalid);
    }
    if let Some(uid) = flow.user_id {
        session(&mut *app.db.acquire().await?, uid, session_key(app, h)?).await?;
    }
    auth::limit(app, "github-exchange", "site", 120, 60).await?;
    let provider = Provider::load(app)?;
    let (profile, token) = provider
        .identify(app, &config, &code, &app.open(&flow.encrypted_verifier)?)
        .await?;
    // No transaction or database locks while waiting for GitHub.
    let action = if let Some(uid) = flow.user_id {
        Action::Bind(uid)
    } else if let Some(uid) =
        sqlx::query_scalar("SELECT user_id FROM github_identities WHERE external_id=$1")
            .bind(profile.id.to_string())
            .fetch_optional(&app.db)
            .await?
    {
        Action::Login(uid)
    } else {
        if !flow.registration_requested
            || !config.github_registration
            || auth::mode(&mut *app.db.acquire().await?).await? != "open"
        {
            return Err(FailureKind::Registration);
        }
        if Config::load(app).await?.version != flow.settings_version {
            return Err(FailureKind::Invalid);
        }
        Action::Register(provider.email(app, &token).await?)
    };
    drop(token);
    save(app, h, &flow, profile, action).await
}

enum Action {
    Bind(Uuid),
    Login(Uuid),
    Register(String),
}

async fn save(
    app: &App,
    h: &HeaderMap,
    flow: &Flow,
    profile: Profile,
    action: Action,
) -> Result<Option<String>, FailureKind> {
    let mut tx = app.db.begin().await?;
    sqlx::query(
        "SELECT 1 FROM quick_login_settings WHERE singleton AND github_enabled AND version=$1
         AND (NOT $2 OR github_registration) FOR SHARE",
    )
    .bind(flow.settings_version)
    .bind(matches!(action, Action::Register(_)))
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(FailureKind::Invalid)?;

    let uid = match action {
        Action::Bind(uid) => {
            session(&mut tx, uid, session_key(app, h)?).await?;
            link(&mut tx, uid, &profile).await?;
            None
        }
        Action::Login(uid) => {
            // Lock in the same order as unlink. A removed identity cannot issue a session.
            sqlx::query("SELECT 1 FROM users WHERE id=$1 FOR UPDATE")
                .bind(uid)
                .fetch_one(&mut *tx)
                .await?;
            sqlx::query(
                "UPDATE github_identities SET login=$3,updated_at=now()
                 WHERE external_id=$1 AND user_id=$2 RETURNING user_id",
            )
            .bind(profile.id.to_string())
            .bind(uid)
            .bind(&profile.login)
            .fetch_one(&mut *tx)
            .await?;
            Some(uid)
        }
        Action::Register(email) => {
            sqlx::query("SELECT 1 FROM system_settings WHERE singleton FOR SHARE")
                .fetch_one(&mut *tx)
                .await?;
            if auth::mode(&mut tx).await? != "open" {
                return Err(FailureKind::Registration);
            }
            let uid = sqlx::query_scalar(
                "INSERT INTO users(email,verified_at) VALUES($1,now())
                 ON CONFLICT (email) DO NOTHING RETURNING id",
            )
            .bind(email)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or(FailureKind::Link)?;
            auth::new_space(&mut tx, uid, "个人空间", "personal", None).await?;
            auth::account_audit(&mut tx, uid, "github.registered").await?;
            link(&mut tx, uid, &profile).await?;
            Some(uid)
        }
    };
    let session = if let Some(uid) = uid {
        let key = random();
        auth::issue(&mut tx, app, uid, None, h, &key).await?;
        auth::account_audit(&mut tx, uid, "github.login").await?;
        Some(key)
    } else {
        None
    };
    // Include lock waits and upstream latency in the five-minute window.
    sqlx::query("SELECT 1 WHERE clock_timestamp()<$1")
        .bind(flow.expires_at)
        .fetch_one(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(session)
}

async fn link(conn: &mut PgConnection, uid: Uuid, profile: &Profile) -> Result<(), FailureKind> {
    sqlx::query(
        "INSERT INTO github_identities(user_id,external_id,login) VALUES($1,$2,$3)
        ON CONFLICT DO NOTHING RETURNING user_id",
    )
    .bind(uid)
    .bind(profile.id.to_string())
    .bind(&profile.login)
    .fetch_optional(&mut *conn)
    .await?
    .ok_or(FailureKind::Link)?;
    auth::account_audit(conn, uid, "github.bound").await?;
    Ok(())
}

// Serialize changes on the user before checking and locking the initiating session.
async fn session(conn: &mut PgConnection, uid: Uuid, digest: String) -> Result<bool, ApiError> {
    let password = sqlx::query_scalar(
        "SELECT email IS NOT NULL AND password_hash IS NOT NULL
        FROM users WHERE id=$1 AND active AND verified_at IS NOT NULL FOR UPDATE",
    )
    .bind(uid)
    .fetch_optional(&mut *conn)
    .await?
    .ok_or_else(ApiError::unauthorized)?;
    sqlx::query(
        "SELECT 1 FROM sessions WHERE user_id=$1 AND digest=$2
        AND expires_at>clock_timestamp() FOR SHARE",
    )
    .bind(uid)
    .bind(digest)
    .fetch_optional(conn)
    .await?
    .ok_or_else(ApiError::unauthorized)?;
    Ok(password)
}

#[utoipa::path(
    delete, path = "/api/v1/me/github",
    responses((status = 200, body = Success), (status = "default", body = Failure))
)]
async fn github_unlink(State(app): State<App>, user: User, h: HeaderMap) -> Reply {
    let digest = session_key(&app, &h)?;
    let mut tx = app.db.begin().await?;
    if !session(&mut tx, user.id, digest.clone()).await? {
        return Err(ApiError::conflict("请先设置邮箱和密码再解绑"));
    }
    sqlx::query("DELETE FROM github_identities WHERE user_id=$1 RETURNING user_id")
        .bind(user.id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| ApiError::conflict("尚未绑定 GitHub"))?;
    sqlx::query("DELETE FROM github_states WHERE user_id=$1")
        .bind(user.id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM sessions WHERE user_id=$1 AND digest<>$2")
        .bind(user.id)
        .bind(digest)
        .execute(&mut *tx)
        .await?;
    auth::account_audit(&mut tx, user.id, "github.unbound").await?;
    tx.commit().await?;
    ok()
}

pub(super) fn routes() -> Router<App> {
    Router::new()
        .route("/auth/github/login", post(github_login))
        .route("/me/github/bind", post(github_bind))
        .route("/auth/github/callback", get(github_callback))
        .route("/me/github", delete(github_unlink))
}

pub(super) fn openapi() -> utoipa::openapi::OpenApi {
    use utoipa::OpenApi;
    #[derive(OpenApi)]
    #[openapi(
        paths(github_login, github_bind, github_callback, github_unlink),
        components(schemas(GithubStart))
    )]
    struct Doc;
    Doc::openapi()
}
