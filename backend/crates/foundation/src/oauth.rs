//! OAuth is enabled only for explicitly trusted instances. Never match by name or email.
use super::*;
use axum::response::Redirect;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use sha2::{Digest, Sha256};

#[derive(Deserialize, ToSchema)]
struct Configure {
    client_id: String,
    client_secret: String,
    version: Option<i64>,
}

#[derive(Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in=Query)]
struct Callback {
    code: String,
    state: String,
}

const GITHUB_WEB: &str = "https://github.com";
const GITHUB_API: &str = "https://api.github.com";
const USER_AGENT: &str = "ReviewHub";

struct Endpoints {
    authorize: &'static str,
    token: &'static str,
    identity: String,
    scope: &'static str,
    pkce: bool,
}

fn endpoints(provider: &str, base_url: &str) -> Result<Endpoints, ApiError> {
    let base = base_url.trim_end_matches('/');
    let mut routes = Endpoints {
        authorize: "/login/oauth/authorize",
        token: "/login/oauth/access_token",
        identity: format!("{base}/api/v1/user"),
        scope: "read:user",
        pkce: true,
    };
    match provider {
        "gitea" | "forgejo" => {}
        "gitlab" => {
            routes.authorize = "/oauth/authorize";
            routes.token = "/oauth/token";
            routes.identity = format!("{base}/api/v4/user");
            routes.scope = "read_user";
        }
        "github" if base == GITHUB_WEB => routes.identity = format!("{GITHUB_API}/user"),
        "github" => {
            routes.identity = format!("{base}/api/v3/user");
            // GHES through 3.23 documents no PKCE. Never downgrade a Cloud flow on error.
            routes.pkce = false;
        }
        _ => return Err(denied()),
    }
    Ok(routes)
}

fn trusted(provider: &str, base: &str, profile: &str, allowed: &str) -> Result<(), ApiError> {
    let url = url::Url::parse(base).map_err(|_| denied())?;
    endpoints(provider, base)?;
    if !url.has_host()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || url.as_str().trim_end_matches('/') != base
    {
        return Err(denied());
    }
    if provider == "github"
        && (url.path() != "/"
            || (base != GITHUB_WEB
                && matches!(
                    url.host_str().map(|host| host.trim_end_matches('.')),
                    Some("github.com" | "api.github.com")
                )))
    {
        return Err(denied());
    }
    if profile == "demo"
        && url.scheme() == "http"
        && (matches!(url.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"))
            || (matches!(provider, "gitea" | "gitlab") && url.host_str() == Some(provider)))
    {
        return Ok(());
    }
    let listed = |root: &str| {
        allowed
            .split(',')
            .any(|entry| entry.trim().trim_end_matches('/') == root)
    };
    if url.scheme() != "https"
        || !listed(base)
        || (provider == "github" && base == GITHUB_WEB && !listed(GITHUB_API))
    {
        return Err(denied());
    }
    Ok(())
}

fn check_instance(app: &App, provider: &str, base: &str) -> Result<(), ApiError> {
    trusted(
        provider,
        base,
        &app.profile,
        &env::var("FORGE_ALLOWED_URLS").unwrap_or_default(),
    )
}

#[derive(sqlx::FromRow)]
struct Client {
    space_id: Uuid,
    provider: String,
    base_url: String,
    client_id: String,
    encrypted_secret: String,
    version: i64,
}
impl Client {
    async fn fetch(app: &App, id: Uuid) -> Result<Self, ApiError> {
        let config: Self = sqlx::query_as(
            "
            SELECT i.space_id,i.provider,i.base_url,c.client_id,c.encrypted_secret,c.version
            FROM git_instances i
            JOIN oauth_clients c ON i.id=c.instance_id AND i.space_id=c.space_id
            WHERE i.id=$1
        ",
        )
        .bind(id)
        .fetch_optional(&app.db)
        .await?
        .ok_or_else(denied)?;
        check_instance(app, &config.provider, &config.base_url)?;
        Ok(config)
    }
    // Only the browser leaves the Compose network. Keep base_url intact for exchange().
    fn authorization_url(
        &self,
        profile: &str,
        demo_port: Option<&str>,
    ) -> Result<url::Url, ApiError> {
        let authorize = self.endpoints()?.authorize;
        let mut url = url::Url::parse(&format!(
            "{}{authorize}",
            self.base_url.trim_end_matches('/')
        ))
        .map_err(|_| denied())?;
        if profile == "demo"
            && self.provider == "gitea"
            && self.base_url == "http://gitea:3000"
            && let Some(raw) = demo_port
            && raw.bytes().all(|b| b.is_ascii_digit())
            && let Ok(port) = raw.parse::<std::num::NonZeroU16>()
        {
            url.set_host(Some("127.0.0.1")).map_err(|_| denied())?;
            url.set_port(Some(port.get())).map_err(|_| denied())?;
        }
        Ok(url)
    }
    fn endpoints(&self) -> Result<Endpoints, ApiError> {
        endpoints(&self.provider, &self.base_url)
    }
}

fn callback_url(app: &App, id: Uuid) -> String {
    format!("{}/api/v1/auth/oauth/{id}/callback", app.public_url)
}

#[utoipa::path(
    put, path = "/api/v1/git-instances/{id}/oauth",
    params(("id" = Uuid, Path)),
    request_body = Configure,
    responses((status = 200, body = OAuthConfig), (status = "default", body = Failure))
)]
async fn configure(
    State(app): State<App>,
    user: User,
    Path(id): Path<Uuid>,
    Json(c): Json<Configure>,
) -> Reply {
    if c.client_id.trim().is_empty()
        || c.client_id.len() > 256
        || c.client_secret.is_empty()
        || c.client_secret.len() > 2048
    {
        return Err(ApiError::bad("OAuth 客户端配置不完整"));
    }
    let mut tx = app.db.begin().await?;
    // Only a system administrator can trust a new external identity authority.
    let (sid, provider, base): (Uuid, String, String) = sqlx::query_as(
        "
        SELECT i.space_id, i.provider, i.base_url
        FROM git_instances i
        JOIN users u ON u.id=$2 AND u.is_admin
        JOIN memberships m ON m.space_id=i.space_id AND m.user_id=u.id AND m.active
        WHERE i.id=$1
        FOR UPDATE OF i,m
    ",
    )
    .bind(id)
    .bind(user.id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(denied)?;
    check_instance(&app, &provider, &base)?;
    let version:i64=sqlx::query_scalar("
        INSERT INTO oauth_clients(instance_id,space_id,client_id,encrypted_secret)
            VALUES($1,$2,$3,$4)
        ON CONFLICT(instance_id) DO UPDATE SET
            client_id=excluded.client_id,encrypted_secret=excluded.encrypted_secret,version=oauth_clients.version+1,updated_at=now()
        WHERE oauth_clients.version=$5
        RETURNING version
    ")
 .bind(id).bind(sid).bind(c.client_id).bind(app.seal(&c.client_secret)?).bind(c.version).fetch_optional(&mut *tx).await?.ok_or_else(||ApiError::conflict("请刷新配置版本"))?;
    audit(
        &mut tx,
        sid,
        None,
        Some(user.id),
        "oauth.configured",
        json!({"instance_id":id,"version":version}),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(
        json!({"instance_id":id,"version":version,"redirect_uri":callback_url(&app,id)}),
    ))
}

#[utoipa::path(get, path="/api/v1/system/git-oauth", params(access::Page),
    responses((status=200,description="有明确空间授权的登录实例，不含令牌和仓库"),(status=403,description="需要平台管理员权限"),(status="default",body=Failure)))]
pub(super) async fn clients(
    State(app): State<App>,
    user: User,
    Query(p): Query<access::Page>,
) -> Reply {
    sqlx::query("SELECT id FROM users WHERE id=$1 AND active AND is_admin")
        .bind(user.id)
        .fetch_optional(&app.db)
        .await?
        .ok_or_else(denied)?;
    p.list(
        &app,
        user.id,
        None,
        None,
        "
        SELECT i.id, i.base_url, i.provider, s.name AS space_name, c.version, i.created_at
        FROM args x, git_instances i
        JOIN spaces s ON s.id=i.space_id
        LEFT JOIN oauth_clients c ON i.id=c.instance_id AND i.space_id=c.space_id
        JOIN memberships m ON m.space_id=i.space_id
        WHERE m.user_id=x.uid AND m.active AND i.base_url ILIKE x.q
        AND i.provider IN ('gitea','gitlab','github','forgejo')
    ",
    )
    .await
}

#[utoipa::path(
    get, path = "/api/v1/me/identities",
    params(access::Page),
    responses((status = 200, body = OAuthIdentityPage), (status = "default", body = Failure))
)]
async fn identities(State(app): State<App>, user: User, Query(p): Query<access::Page>) -> Reply {
    p.list(
        &app,
        user.id,
        None,
        None,
        "
        SELECT i.id,i.id
            instance_id,i.base_url,i.provider,i.space_id,c.version,a.external_id,i.created_at
        FROM args x,git_instances i
        JOIN oauth_clients c ON i.id=c.instance_id AND i.space_id=c.space_id
        JOIN memberships m ON m.space_id=i.space_id
        LEFT JOIN auth_identities a ON a.instance_id=i.id AND a.user_id=m.user_id
        WHERE m.user_id=x.uid AND m.active AND i.base_url ILIKE x.q
            AND i.provider IN ('gitea','gitlab','github','forgejo')
    ",
    )
    .await
}

#[utoipa::path(
    post, path = "/api/v1/auth/oauth/{id}/login",
    params(("id" = Uuid, Path)),
    responses((status = 200, body = OAuthStart), (status = "default", body = Failure))
)]
async fn login_start(
    State(app): State<App>,
    Path(id): Path<Uuid>,
    h: HeaderMap,
) -> Result<Response, ApiError> {
    check_origin(&app, &h)?;
    begin(&app, id, None, h).await
}

#[utoipa::path(
    post, path = "/api/v1/auth/oauth/{id}/bind",
    params(("id" = Uuid, Path)),
    responses((status = 200, body = OAuthStart), (status = "default", body = Failure))
)]
async fn bind(
    State(app): State<App>,
    user: User,
    Path(id): Path<Uuid>,
    h: HeaderMap,
) -> Result<Response, ApiError> {
    begin(&app, id, Some(user.id), h).await
}

async fn begin(app: &App, id: Uuid, uid: Option<Uuid>, h: HeaderMap) -> Result<Response, ApiError> {
    auth::limit(app, "oauth", &id.to_string(), 120, 60).await?;
    let client = Client::fetch(app, id).await?;
    let session = if let Some(uid) = uid {
        require_space(app, uid, client.space_id, "view").await?;
        Some(session_key(app, &h)?)
    } else {
        None
    };
    let routes = client.endpoints()?;
    let state = random();
    let browser = random();
    let verifier = random();
    let mut url =
        client.authorization_url(&app.profile, env::var("DEMO_GITEA_PORT").ok().as_deref())?;
    url.query_pairs_mut()
        .append_pair("response_type", "code")
        .append_pair("client_id", &client.client_id)
        .append_pair("scope", routes.scope)
        .append_pair("redirect_uri", &callback_url(app, id))
        .append_pair("state", &state);
    if routes.pkce {
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        url.query_pairs_mut()
            .append_pair("code_challenge_method", "S256")
            .append_pair("code_challenge", &challenge);
    }
    sqlx::query("
        INSERT INTO
            oauth_states(digest,browser_digest,instance_id,client_version,user_id,session_digest,encrypted_verifier,expires_at)
            VALUES($1,$2,$3,$4,$5,$6,$7,now()+interval '5 minutes')
    ")
 .bind(app.digest("oauth",&state)).bind(app.digest("browser",&browser)).bind(id).bind(client.version).bind(uid).bind(session).bind(app.seal(&verifier)?).execute(&app.db).await?;
    let mut response = Json(json!({"authorization_url":url.as_str()})).into_response();
    auth::set_cookie(app, &mut response, "rh_oauth", &browser, 300)?;
    Ok(response)
}

fn unavailable() -> ApiError {
    ApiError::unavailable("Git 身份验证失败，请重新授权")
}

#[derive(Deserialize)]
struct Token {
    access_token: String,
}

#[derive(Deserialize)]
struct External {
    id: u64,
}

async fn body<T: serde::de::DeserializeOwned>(mut res: reqwest::Response) -> Result<T, ApiError> {
    if !res.status().is_success() {
        return Err(unavailable());
    }
    let mut data = Vec::new();
    while let Some(chunk) = res.chunk().await.map_err(|_| unavailable())? {
        if data.len() + chunk.len() > 65536 {
            return Err(unavailable());
        }
        data.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&data).map_err(|_| unavailable())
}

async fn exchange(
    app: &App,
    id: Uuid,
    c: &Client,
    code: String,
    verifier: String,
) -> Result<String, ApiError> {
    let routes = c.endpoints()?;
    let base = c.base_url.trim_end_matches('/');
    let mut params = vec![
        ("grant_type", "authorization_code".into()),
        ("client_id", c.client_id.clone()),
        ("client_secret", app.open(&c.encrypted_secret)?),
        ("redirect_uri", callback_url(app, id)),
        ("code", code),
    ];
    if routes.pkce {
        params.push(("code_verifier", verifier));
    }
    let client = &app.oauth_http;
    let token: Token = body(
        client
            .post(format!("{base}{}", routes.token))
            .header(header::ACCEPT, "application/json")
            .header(header::USER_AGENT, USER_AGENT)
            .form(&params)
            .send()
            .await
            .map_err(|_| unavailable())?,
    )
    .await?;
    if token.access_token.trim().is_empty() {
        return Err(unavailable());
    }
    let identity: External = body(
        client
            .get(routes.identity)
            .header(header::ACCEPT, "application/json")
            .header(header::USER_AGENT, USER_AGENT)
            .bearer_auth(token.access_token)
            .send()
            .await
            .map_err(|_| unavailable())?,
    )
    .await?;
    if identity.id == 0 {
        return Err(unavailable());
    }
    Ok(identity.id.to_string())
}

#[utoipa::path(
    get, path = "/api/v1/auth/oauth/{id}/callback",
    params(("id" = Uuid, Path), Callback),
    responses((status = 303), (status = "default", body = Failure))
)]
async fn callback(
    State(app): State<App>,
    Path(id): Path<Uuid>,
    h: HeaderMap,
    Query(q): Query<Callback>,
) -> Result<Response, ApiError> {
    let client = Client::fetch(&app, id).await?;
    let browser = cookie(&h, "rh_oauth").ok_or_else(denied)?;
    let (uid, session, verifier): (Option<Uuid>, Option<String>, String) = sqlx::query_as(
        "
        DELETE
        FROM oauth_states
        WHERE digest=$1 AND browser_digest=$2 AND instance_id=$3 AND client_version=$4 AND
            expires_at>now()
        RETURNING user_id,session_digest,encrypted_verifier
    ",
    )
    .bind(app.digest("oauth", &q.state))
    .bind(app.digest("browser", browser))
    .bind(id)
    .bind(client.version)
    .fetch_optional(&app.db)
    .await?
    .ok_or_else(denied)?;
    if uid.is_some() && session != Some(session_key(&app, &h)?) {
        return Err(denied());
    }
    let external = exchange(&app, id, &client, q.code, app.open(&verifier)?).await?;
    let mut response = Redirect::to("/").into_response();
    let mut tx = app.db.begin().await?;
    sqlx::query("SELECT 1 FROM oauth_clients WHERE instance_id=$1 AND version=$2 FOR SHARE")
        .bind(id)
        .bind(client.version)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(denied)?;
    if let Some(uid) = uid {
        sqlx::query(
            "
            SELECT 1
            FROM sessions s
            JOIN memberships m ON m.user_id=s.user_id
            WHERE s.digest=$1 AND s.user_id=$2 AND s.expires_at>now() AND m.space_id=$3 AND m.active
            FOR SHARE OF s,m
        ",
        )
        .bind(session)
        .bind(uid)
        .bind(client.space_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(denied)?;
        sqlx::query(
            "INSERT INTO auth_identities(instance_id,external_id,user_id) VALUES($1,$2,$3)",
        )
        .bind(id)
        .bind(external)
        .bind(uid)
        .execute(&mut *tx)
        .await?;
        audit(
            &mut tx,
            client.space_id,
            None,
            Some(uid),
            "oauth.bound",
            json!({"instance_id":id}),
        )
        .await?;
        tx.commit().await?;
    } else {
        let user: Uuid = sqlx::query_scalar(
            "
            SELECT a.user_id
            FROM auth_identities a
            JOIN memberships m ON m.user_id=a.user_id AND m.space_id=$3 AND m.active
            WHERE a.instance_id=$1 AND a.external_id=$2
            FOR SHARE OF a,m
        ",
        )
        .bind(id)
        .bind(external)
        .bind(client.space_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(denied)?;
        let key = random();
        auth::issue(&mut tx, &app, user, None, &h, &key).await?;
        tx.commit().await?;
        auth::set_cookie(&app, &mut response, "rh_session", &key, 43200)?;
    }
    auth::set_cookie(&app, &mut response, "rh_oauth", "", 0)?;
    Ok(response)
}

#[utoipa::path(
    delete, path = "/api/v1/me/identities/{id}",
    params(("id" = Uuid, Path)),
    responses((status = 200, body = Success), (status = "default", body = Failure))
)]
async fn unlink(State(app): State<App>, user: User, Path(id): Path<Uuid>, h: HeaderMap) -> Reply {
    let mut tx = app.db.begin().await?;
    let sid: Uuid = sqlx::query_scalar(
        "
        DELETE
        FROM auth_identities a USING git_instances i
        WHERE a.instance_id=$1 AND a.user_id=$2 AND a.instance_id=i.id
        RETURNING i.space_id
    ",
    )
    .bind(id)
    .bind(user.id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(denied)?;
    // Invalidate outstanding logins from the unlinked authority. Preserve this session.
    sqlx::query("DELETE FROM sessions WHERE user_id=$1 AND digest<>$2")
        .bind(user.id)
        .bind(session_key(&app, &h)?)
        .execute(&mut *tx)
        .await?;
    audit(
        &mut tx,
        sid,
        None,
        Some(user.id),
        "oauth.unbound",
        json!({"instance_id":id}),
    )
    .await?;
    tx.commit().await?;
    ok()
}
pub(super) fn routes() -> Router<App> {
    Router::new()
        .route("/system/git-oauth", get(clients))
        .route("/git-instances/{id}/oauth", put(configure))
        .route("/me/identities", get(identities))
        .route("/me/identities/{id}", delete(unlink))
        .route("/auth/oauth/{id}/login", post(login_start))
        .route("/auth/oauth/{id}/bind", post(bind))
        .route("/auth/oauth/{id}/callback", get(callback))
}
pub(super) fn openapi() -> utoipa::openapi::OpenApi {
    use utoipa::OpenApi;
    #[derive(OpenApi)]
    #[openapi(
        paths(clients, configure, identities, login_start, bind, callback, unlink),
        components(schemas(Configure))
    )]
    struct Doc;
    Doc::openapi()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn github_cloud_requires_two_explicit_roots_and_pkce() {
        let both = "https://github.com/, https://api.github.com";
        for profile in ["prod", "demo"] {
            for partial in [
                "",
                GITHUB_WEB,
                GITHUB_API,
                "https://github.com,https://api.github.com.example",
            ] {
                assert!(trusted("github", GITHUB_WEB, profile, partial).is_err());
            }
            trusted("github", GITHUB_WEB, profile, both).unwrap();
        }
        let cloud = endpoints("github", GITHUB_WEB).unwrap();
        assert!(cloud.pkce);
        assert_eq!(cloud.scope, "read:user");
        assert_eq!(cloud.authorize, "/login/oauth/authorize");
        assert_eq!(cloud.token, "/login/oauth/access_token");
        assert_eq!(cloud.identity, "https://api.github.com/user");
        for base in [
            GITHUB_API,
            "https://github.com:8443",
            "https://github.com.",
            "https://github.com/project",
            "https://github.com?redirect=elsewhere",
            "https://name@github.com",
        ] {
            assert!(trusted("github", base, "prod", base).is_err());
        }
    }

    #[test]
    fn private_instances_are_explicit_and_same_origin() {
        let root = "https://git.example.test:8443";
        for provider in ["github", "forgejo", "gitea", "gitlab"] {
            trusted(provider, root, "prod", root).unwrap();
            assert!(trusted(provider, root, "prod", "https://git.example.test").is_err());
            assert!(trusted(provider, "http://localhost", "prod", "http://localhost").is_err());
            assert!(trusted(provider, "http://other.test", "demo", "").is_err());
            let route = endpoints(provider, root).unwrap();
            assert_eq!(route.pkce, provider != "github");
            assert!(route.identity.starts_with(&format!("{root}/api/")));
        }
        for provider in ["generic", "gogs", "unknown"] {
            assert!(trusted(provider, root, "prod", root).is_err());
            assert!(endpoints(provider, root).is_err());
        }
    }

    fn gitea() -> Client {
        Client {
            space_id: Uuid::nil(),
            provider: "gitea".into(),
            base_url: "http://gitea:3000".into(),
            client_id: String::new(),
            encrypted_secret: String::new(),
            version: 1,
        }
    }

    #[test]
    fn demo_authorization_uses_only_the_published_loopback_port() {
        let client = gitea();
        for port in ["1", "13000", "23008", "65535"] {
            let url = client.authorization_url("demo", Some(port)).unwrap();
            assert_eq!(
                url.as_str(),
                format!("http://127.0.0.1:{port}/login/oauth/authorize")
            );
        }
        assert_eq!(client.base_url, "http://gitea:3000");
        let routes = client.endpoints().unwrap();
        assert_eq!(routes.token, "/login/oauth/access_token");
        assert_eq!(routes.identity, "http://gitea:3000/api/v1/user");
    }

    #[test]
    fn authorization_rejects_port_overrides_outside_the_demo_instance() {
        let client = gitea();
        let internal = "http://gitea:3000/login/oauth/authorize";
        for port in [
            None,
            Some(""),
            Some("0"),
            Some("65536"),
            Some("-1"),
            Some("+1"),
            Some(" 13000"),
            Some("13000/other"),
            Some("http://example.test"),
        ] {
            assert_eq!(
                client.authorization_url("demo", port).unwrap().as_str(),
                internal
            );
        }
        assert_eq!(
            client
                .authorization_url("prod", Some("13000"))
                .unwrap()
                .as_str(),
            internal
        );
        for base in [
            "http://gitea:3000/",
            "https://gitea:3000",
            "http://gitea:3001",
            "http://gitea:3000/team",
            "http://other:3000",
        ] {
            let other = Client {
                base_url: base.into(),
                ..gitea()
            };
            assert_eq!(
                other
                    .authorization_url("demo", Some("13000"))
                    .unwrap()
                    .as_str(),
                format!("{}/login/oauth/authorize", base.trim_end_matches('/'))
            );
        }
        let gitlab = Client {
            provider: "gitlab".into(),
            ..gitea()
        };
        assert_eq!(
            gitlab
                .authorization_url("demo", Some("13000"))
                .unwrap()
                .as_str(),
            "http://gitea:3000/oauth/authorize"
        );
    }
}
