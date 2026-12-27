//! Run from backend with bash crates/foundation/tests/github.sh.
use axum::{
    Form, Json, Router,
    extract::{Query, State},
    http::{HeaderMap, header},
    middleware,
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use foundation::App;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use std::{
    collections::HashMap,
    env,
    net::SocketAddrV4,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering::SeqCst},
    },
    time::Duration,
};
use tokio::{
    net::TcpListener,
    sync::{Barrier, Notify},
};
use uuid::Uuid;

const LOGIN: &str = "/auth/github/login";
const BIND: &str = "/me/github/bind";
const UNLINK: &str = "/me/github";
const CALLBACK: &str = "/auth/github/callback";
const CONFIG: &str = "/system/quick-login";
const INVALID: &str = "/?quick_error=github";
const LINK: &str = "/?quick_error=github_link";
const CLOSED: &str = "/?quick_error=github_registration";

type Params = HashMap<String, String>;

struct Mock {
    secret: String,
    callback: String,
    redirect: String,
    codes: Mutex<HashMap<String, (String, String)>>,
    tokens: Mutex<Params>,
    exchanges: AtomicUsize,
    emails: AtomicUsize,
    paused: Notify,
    resume: Notify,
    race: Barrier,
}

async fn authorize(
    State(mock): State<Arc<Mock>>,
    h: HeaderMap,
    Query(q): Query<Params>,
) -> Redirect {
    assert_eq!(q["client_id"], "test-client");
    assert_eq!(q["redirect_uri"], mock.callback);
    assert_eq!(q["code_challenge_method"], "S256");
    assert_eq!(q["code_challenge"].len(), 43);
    assert_eq!(q["state"].len(), 64);
    assert!(!q.contains_key("client_secret") && !q.contains_key("code_verifier"));
    let code = Uuid::new_v4().to_string();
    let scenario = h["x-case"].to_str().unwrap().to_owned();
    mock.codes
        .lock()
        .unwrap()
        .insert(code.clone(), (scenario, q["code_challenge"].clone()));
    Redirect::to(&format!(
        "{}?code={code}&state={}",
        mock.callback, q["state"]
    ))
}

async fn exchange(
    State(mock): State<Arc<Mock>>,
    h: HeaderMap,
    Form(form): Form<Params>,
) -> Response {
    mock.exchanges.fetch_add(1, SeqCst);
    assert_eq!(h[header::USER_AGENT], "ReviewHub");
    assert_eq!(h[header::ACCEPT], "application/json");
    assert_eq!(form["client_id"], "test-client");
    assert!(form["client_secret"] == mock.secret);
    assert_eq!(form["redirect_uri"], mock.callback);
    let (scenario, challenge) = mock.codes.lock().unwrap().remove(&form["code"]).unwrap();
    assert!(URL_SAFE_NO_PAD.encode(Sha256::digest(form["code_verifier"].as_bytes())) == challenge);
    match scenario.as_str() {
        "token-redirect" => return Redirect::temporary(&mock.redirect).into_response(),
        "empty" => return Json(json!({"access_token":""})).into_response(),
        "denied" => {
            return Json(json!({"error":"bad_verification_code","error_description":mock.secret}))
                .into_response();
        }
        _ => {}
    }
    let token = Uuid::new_v4().to_string();
    mock.tokens
        .lock()
        .unwrap()
        .insert(format!("Bearer {token}"), scenario);
    Json(json!({"access_token":token,"token_type":"bearer","refresh_token":Uuid::new_v4()}))
        .into_response()
}

impl Mock {
    fn scenario(&self, h: &HeaderMap) -> String {
        assert_eq!(h[header::USER_AGENT], "ReviewHub");
        assert_eq!(h[header::ACCEPT], "application/vnd.github+json");
        let key = h[header::AUTHORIZATION].to_str().unwrap();
        self.tokens.lock().unwrap().get(key).unwrap().clone()
    }
    async fn pause(&self) {
        self.paused.notify_one();
        tokio::time::timeout(Duration::from_secs(5), self.resume.notified())
            .await
            .unwrap();
    }
}

async fn profile(State(mock): State<Arc<Mock>>, h: HeaderMap) -> Response {
    let scenario = mock.scenario(&h);
    let id = match scenario.as_str() {
        "zero" => 0,
        "registered" | "renamed" | "pause-login" => 41,
        "old-email" | "admin" | "pause-bind" => 42,
        "race-a" | "race-b" => 43,
        "user-redirect" => return Redirect::temporary(&mock.redirect).into_response(),
        "oversized" => return "x".repeat(65537).into_response(),
        _ => 99,
    };
    if scenario.starts_with("pause-") && scenario != "pause-email" {
        mock.pause().await;
    }
    let login = if scenario == "renamed" {
        "new-name"
    } else {
        "same-name"
    };
    Json(json!({"id":id,"login":login,"email":"ignored@example.test"})).into_response()
}

async fn emails(State(mock): State<Arc<Mock>>, h: HeaderMap) -> Response {
    mock.emails.fetch_add(1, SeqCst);
    let scenario = mock.scenario(&h);
    match scenario.as_str() {
        "email-redirect" => return Redirect::temporary(&mock.redirect).into_response(),
        "pause-email" => mock.pause().await,
        "race-a" | "race-b" => {
            mock.race.wait().await;
        }
        _ => {}
    }
    let email = match scenario.as_str() {
        "old-email" => "OWNER@example.test".to_owned(),
        "registered" => "Person@example.test".to_owned(),
        _ => format!("{scenario}@example.test"),
    };
    Json(json!([
        {"email":"secondary@example.test","primary":false,"verified":true},
        {"email":email,"primary":true,"verified":scenario != "unverified"}
    ]))
    .into_response()
}

struct Api {
    app: App,
    mock: Arc<Mock>,
    sink: Arc<AtomicUsize>,
    provider: String,
}

struct Attempt {
    callback: String,
    browser: String,
}

fn loopback(name: &str) -> SocketAddrV4 {
    let addr: SocketAddrV4 = env::var(name).unwrap().parse().unwrap();
    assert_eq!(addr.ip(), &std::net::Ipv4Addr::LOCALHOST);
    addr
}

fn cookies(r: &reqwest::Response) -> String {
    r.headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .map(|v| v.to_str().unwrap().split(';').next().unwrap())
        .collect::<Vec<_>>()
        .join("; ")
}

impl Api {
    async fn setup() -> Self {
        let pg = loopback("RH_GITHUB_PG");
        let redis = loopback("RH_GITHUB_REDIS");
        let db = PgPool::connect(&format!(
            "postgresql://postgres:{}@{pg}/postgres",
            env::var("POSTGRES_PASSWORD").unwrap()
        ))
        .await
        .unwrap();
        assert!(
            sqlx::query_scalar::<_, bool>("SELECT to_regclass('users') IS NULL")
                .fetch_one(&db)
                .await
                .unwrap()
        );
        sqlx::migrate!("../../migrations").run(&db).await.unwrap();
        let http = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(12))
            .build()
            .unwrap();
        let mut app = App::new(
            db,
            redis::Client::open(format!("redis://{redis}")).unwrap(),
            http,
        )
        .unwrap();
        assert_eq!(app.profile, "demo");
        let local = TcpListener::bind("127.0.0.1:0").await.unwrap();
        app.public_url = format!("http://{}", local.local_addr().unwrap());
        let router = Router::new()
            .nest("/api/v1", foundation::routes())
            .layer(middleware::from_fn(foundation::trace))
            .with_state(app.clone());
        tokio::spawn(async move { axum::serve(local, router).await.unwrap() });
        let sink = Arc::new(AtomicUsize::new(0));
        let hits = sink.clone();
        let trap = Router::new().fallback(move || async move {
            hits.fetch_add(1, SeqCst);
        });
        let dest = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let redirect = format!("http://{}/trap", dest.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(dest, trap).await.unwrap() });
        let mock = Arc::new(Mock {
            callback: format!("{}/api/v1{CALLBACK}", app.public_url),
            secret: Uuid::new_v4().to_string(),
            redirect,
            codes: Mutex::default(),
            tokens: Mutex::default(),
            exchanges: AtomicUsize::new(0),
            emails: AtomicUsize::new(0),
            paused: Notify::new(),
            resume: Notify::new(),
            race: Barrier::new(2),
        });
        let provider = env::var("RH_TEST_GITHUB_URL").unwrap();
        let socket = TcpListener::bind(
            provider
                .strip_prefix("http://127.0.0.1:")
                .unwrap()
                .parse::<u16>()
                .map(|port| ("127.0.0.1", port))
                .unwrap(),
        )
        .await
        .unwrap();
        let routes = Router::new()
            .route("/login/oauth/authorize", get(authorize))
            .route("/login/oauth/access_token", post(exchange))
            .route("/user", get(profile))
            .route("/user/emails", get(emails))
            .with_state(mock.clone());
        tokio::spawn(async move { axum::serve(socket, routes).await.unwrap() });
        Self {
            app,
            mock,
            sink,
            provider,
        }
    }

    async fn call(
        &self,
        method: &str,
        path: &str,
        session: &str,
        data: Value,
        status: u16,
    ) -> (Value, String) {
        let response = self
            .app
            .http
            .request(
                method.parse().unwrap(),
                format!("{}/api/v1{path}", self.app.public_url),
            )
            .header(header::ORIGIN, &self.app.public_url)
            .header(header::COOKIE, session)
            .json(&data)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status().as_u16(), status, "{method} {path}");
        let cookie = cookies(&response);
        if status == 200 && matches!(path, LOGIN | BIND) {
            let set = response.headers()[header::SET_COOKIE].to_str().unwrap();
            assert!(
                set.contains("HttpOnly")
                    && set.contains("SameSite=Lax")
                    && set.contains("Max-Age=300")
            );
        }
        let body = response.json::<Value>().await.unwrap();
        assert!(!body.to_string().contains(&self.mock.secret));
        (body, cookie)
    }

    async fn change(&self, session: &str, path: &str, mut patch: Value) {
        let (saved, _) = self.call("GET", path, session, json!({}), 200).await;
        patch["version"] = saved["version"].clone();
        self.call("PUT", path, session, patch, 200).await;
    }

    async fn start(&self, scenario: &str, session: &str, scope: &str) -> Attempt {
        let path = if session.is_empty() { LOGIN } else { BIND };
        let (response, browser) = self.call("POST", path, session, json!({}), 200).await;
        assert!(browser.starts_with("rh_github="));
        let url = url::Url::parse(response["authorization_url"].as_str().unwrap()).unwrap();
        assert_eq!(url.origin().ascii_serialization(), self.provider);
        assert_eq!(url.path(), "/login/oauth/authorize");
        assert_eq!(
            url.query_pairs().find(|(k, _)| k == "scope").unwrap().1,
            scope
        );
        let response = self
            .app
            .http
            .get(url)
            .header("x-case", scenario)
            .send()
            .await
            .unwrap_or_else(|_| panic!("mock authorize did not respond"));
        assert_eq!(response.status(), 303);
        let callback = response.headers()[header::LOCATION]
            .to_str()
            .unwrap()
            .to_owned();
        assert!(callback.starts_with(&format!("{}?", self.mock.callback)));
        Attempt { callback, browser }
    }

    async fn finish(&self, flow: &Attempt, session: &str) -> (String, String) {
        let response = self
            .app
            .http
            .get(&flow.callback)
            .header(header::COOKIE, format!("{}; {session}", flow.browser))
            .send()
            .await
            .unwrap_or_else(|_| panic!("callback did not respond"));
        assert_eq!(response.status(), 303);
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        assert_eq!(response.headers()[header::REFERRER_POLICY], "no-referrer");
        let target = response.headers()[header::LOCATION]
            .to_str()
            .unwrap()
            .to_owned();
        assert!(matches!(target.as_str(), "/" | INVALID | LINK | CLOSED));
        let cookies = cookies(&response);
        assert!(cookies.contains("rh_github="));
        let issued = cookies
            .split("; ")
            .find(|s| s.starts_with("rh_session="))
            .unwrap_or_default();
        assert!(target == "/" || issued.is_empty());
        assert!(response.bytes().await.unwrap().is_empty());
        (target, issued.to_owned())
    }

    async fn login(&self, scenario: &str, scope: &str, target: &str) -> String {
        let flow = self.start(scenario, "", scope).await;
        let (location, session) = self.finish(&flow, "").await;
        assert_eq!(location, target, "{scenario}");
        assert_eq!(session.is_empty(), target != "/");
        session
    }

    async fn paused(&self) {
        tokio::time::timeout(Duration::from_secs(5), self.mock.paused.notified())
            .await
            .unwrap();
    }

    async fn count(&self, query: &str) -> i64 {
        sqlx::query_scalar(query)
            .fetch_one(&self.app.db)
            .await
            .unwrap()
    }
}

async fn state_and_errors(api: &Api, admin: &str) {
    let n = api.mock.exchanges.load(SeqCst);
    let mut flow = api.start("registered", "", "user:email").await;
    let real = std::mem::replace(&mut flow.browser, format!("rh_github={}", "0".repeat(64)));
    assert_eq!(api.finish(&flow, "").await.0, INVALID);
    flow.browser = real;
    let ok = flow.callback.clone();
    flow.callback.push_str("&code=duplicate");
    assert_eq!(api.finish(&flow, "").await.0, INVALID);
    flow.callback.clone_from(&ok);
    flow.callback
        .push_str("&error=access_denied&error_description=never-reflect");
    assert_eq!(api.finish(&flow, "").await.0, INVALID);
    flow.callback = ok;
    assert_eq!(api.finish(&flow, "").await.0, INVALID);

    let stale = api.start("registered", "", "user:email").await;
    api.change(admin, CONFIG, json!({"github_enabled":false}))
        .await;
    api.call("POST", LOGIN, "", json!({}), 403).await;
    api.change(
        admin,
        CONFIG,
        json!({"github_enabled":true,"github_registration":true}),
    )
    .await;
    assert_eq!(api.finish(&stale, "").await.0, INVALID);

    let expired = api.start("registered", "", "user:email").await;
    assert_eq!(
        api.count(
            "SELECT count(*) FROM github_states WHERE encrypted_verifier LIKE 'v1.%'
             AND expires_at BETWEEN now() AND now()+interval '5 minutes'"
        )
        .await,
        1
    );
    sqlx::query("UPDATE github_states SET expires_at=now()-interval '10 days'")
        .execute(&api.app.db)
        .await
        .unwrap();
    assert_eq!(api.finish(&expired, "").await.0, INVALID);
    assert_eq!(
        foundation::purge_expired_identity_data(&api.app)
            .await
            .unwrap(),
        1
    );
    assert_eq!(api.mock.exchanges.load(SeqCst), n);

    for scenario in [
        "zero",
        "empty",
        "oversized",
        "denied",
        "token-redirect",
        "user-redirect",
        "email-redirect",
    ] {
        api.login(scenario, "user:email", INVALID).await;
    }
    assert_eq!(api.sink.load(SeqCst), 0);
    api.login("unverified", "user:email", LINK).await;
    api.login("old-email", "user:email", LINK).await;
    assert_eq!(api.count("SELECT count(*) FROM users").await, 1);
    assert_eq!(api.count("SELECT count(*) FROM github_identities").await, 0);
}

async fn registration(api: &Api, admin: &str) -> String {
    let flow = api.start("pause-email", "", "user:email").await;
    let (result, ()) = tokio::join!(api.finish(&flow, ""), async {
        api.paused().await;
        api.change(
            admin,
            "/system/settings",
            json!({"registration_mode":"invite"}),
        )
        .await;
        api.mock.resume.notify_one();
    });
    assert_eq!(result.0, CLOSED);
    assert_eq!(api.count("SELECT count(*) FROM users").await, 1);
    api.change(
        admin,
        "/system/settings",
        json!({"registration_mode":"open"}),
    )
    .await;

    // Concurrent replay of the same browser state reaches the token service once.
    let n = api.mock.exchanges.load(SeqCst);
    let flow = api.start("registered", "", "user:email").await;
    let (a, b) = tokio::join!(api.finish(&flow, ""), api.finish(&flow, ""));
    let (valid, invalid) = if a.0 == "/" { (a, b) } else { (b, a) };
    assert_eq!(valid.0, "/");
    assert_eq!(invalid.0, INVALID);
    assert_eq!(api.mock.exchanges.load(SeqCst), n + 1);
    let (user, _) = api.call("GET", "/me", &valid.1, json!({}), 200).await;
    assert_eq!(user["email"], "person@example.test");
    assert_eq!(user["github_login"], "same-name");
    assert_eq!(user["has_password"], false);
    assert_eq!(user["is_admin"], false);
    api.call("DELETE", UNLINK, &valid.1, json!({}), 409).await;
    assert_eq!(
        api.count("SELECT count(*) FROM spaces WHERE kind='personal'")
            .await,
        2
    );

    // Independent states, same immutable ID, different emails. The losing transaction rolls back.
    let a = api.start("race-a", "", "user:email").await;
    let b = api.start("race-b", "", "user:email").await;
    let (a, b) = tokio::join!(api.finish(&a, ""), api.finish(&b, ""));
    assert!((a.0 == "/" && b.0 == LINK) || (b.0 == "/" && a.0 == LINK));
    assert_eq!(api.count("SELECT count(*) FROM users").await, 3);
    assert_eq!(
        api.count("SELECT count(*) FROM spaces WHERE kind='personal'")
            .await,
        3
    );
    assert_eq!(api.count("SELECT count(*) FROM github_identities").await, 2);
    assert_eq!(
        api.count("SELECT count(*) FROM audit_events WHERE action='github.registered'")
            .await,
        2
    );

    let n = api.mock.emails.load(SeqCst);
    let again = api.login("renamed", "user:email", "/").await;
    let (current, _) = api.call("GET", "/me", &again, json!({}), 200).await;
    assert_eq!(current["id"], user["id"]);
    assert_eq!(current["github_login"], "new-name");
    sqlx::query("UPDATE users SET active=false WHERE email='person@example.test'")
        .execute(&api.app.db)
        .await
        .unwrap();
    api.login("registered", "user:email", INVALID).await;
    sqlx::query("UPDATE users SET active=true WHERE email='person@example.test'")
        .execute(&api.app.db)
        .await
        .unwrap();
    api.change(admin, CONFIG, json!({"github_registration":false}))
        .await;
    api.login("unseen", "", CLOSED).await;
    api.login("registered", "", "/").await;
    api.change(
        admin,
        "/system/settings",
        json!({"registration_mode":"invite"}),
    )
    .await;
    api.change(admin, CONFIG, json!({"github_registration":true}))
        .await;
    api.login("registered", "", "/").await;
    let flow = api.start("pause-login", "", "").await;
    let sessions = api.count("SELECT count(*) FROM sessions").await;
    let (result, ()) = tokio::join!(api.finish(&flow, ""), async {
        api.paused().await;
        api.change(admin, CONFIG, json!({"github_enabled":false}))
            .await;
        api.mock.resume.notify_one();
    });
    assert_eq!(result.0, INVALID);
    assert_eq!(api.count("SELECT count(*) FROM sessions").await, sessions);
    assert_eq!(api.mock.emails.load(SeqCst), n);
    api.change(admin, CONFIG, json!({"github_enabled":true}))
        .await;
    valid.1
}

async fn binding(api: &Api, admin: &str, other: &str, credentials: Value) {
    let emails = api.mock.emails.load(SeqCst);
    let flow = api.start("admin", admin, "").await;
    assert_eq!(api.finish(&flow, other).await.0, INVALID);
    let (_, temporary) = api.call("POST", "/auth/login", "", credentials, 200).await;
    let flow = api.start("pause-bind", &temporary, "").await;
    let (result, ()) = tokio::join!(api.finish(&flow, &temporary), async {
        api.paused().await;
        api.call("POST", "/auth/logout", &temporary, json!({}), 200)
            .await;
        api.mock.resume.notify_one();
    });
    assert_eq!(result.0, INVALID);
    let taken = api.start("registered", admin, "").await;
    assert_eq!(api.finish(&taken, admin).await.0, LINK);
    let flow = api.start("admin", admin, "").await;
    let (target, cookie) = api.finish(&flow, admin).await;
    assert_eq!(target, "/");
    assert!(cookie.is_empty());
    api.call("POST", BIND, admin, json!({}), 409).await;
    let session = api.login("admin", "", "/").await;
    let (user, _) = api.call("GET", "/me", &session, json!({}), 200).await;
    assert_eq!(user["is_admin"], true);
    assert_eq!(user["github_login"], "same-name");
    assert_eq!(api.mock.emails.load(SeqCst), emails);
    api.change(admin, CONFIG, json!({"clear_github":true}))
        .await;
    api.call("POST", LOGIN, "", json!({}), 403).await;
    api.call("POST", BIND, admin, json!({}), 403).await;
    api.call("DELETE", UNLINK, admin, json!({}), 200).await;
    api.call("GET", "/me", &session, json!({}), 401).await;
    let (user, _) = api.call("GET", "/me", admin, json!({}), 200).await;
    assert!(user["github_login"].is_null());
    assert_eq!(
        api.count("SELECT count(*) FROM audit_events WHERE action='github.unbound'")
            .await,
        1
    );
    assert_eq!(
        api.count(
            "SELECT count(*) FROM audit_events WHERE action LIKE 'github.%' AND detail<>'{}'::jsonb"
        )
        .await,
        0
    );
    assert_eq!(api.count("SELECT count(*) FROM auth_identities").await, 1);
}

#[tokio::test]
#[ignore = "requires the fresh local services created by github.sh"]
async fn github_site_login() {
    let api = Api::setup().await;
    let password = Uuid::new_v4().to_string();
    let email = "owner@example.test";
    foundation::init_admin(&api.app, email, &password)
        .await
        .unwrap();
    let credentials = json!({"email":email,"password":password});
    let (_, admin) = api
        .call("POST", "/auth/login", "", credentials.clone(), 200)
        .await;
    api.call("POST", LOGIN, "", json!({}), 403).await;
    api.call("POST", BIND, "", json!({}), 401).await;
    let enable = json!({"github_client_id":"test-client","github_client_secret":api.mock.secret,
        "github_enabled":true,"github_registration":true});
    api.change(&admin, CONFIG, enable.clone()).await;
    let cross = api
        .app
        .http
        .post(format!("{}/api/v1{LOGIN}", api.app.public_url))
        .header(header::ORIGIN, "https://other.example.test")
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(cross.status(), 403);
    api.login("registered", "", CLOSED).await;
    assert_eq!(api.mock.emails.load(SeqCst), 0);
    assert_eq!(api.count("SELECT count(*) FROM git_instances").await, 0);
    // An existing per-instance identity with the same numeric ID is unrelated to site login.
    sqlx::query(
        "INSERT INTO auth_identities(instance_id,external_id,user_id)
        SELECT gen_random_uuid(),'41',id FROM users WHERE is_admin",
    )
    .execute(&api.app.db)
    .await
    .unwrap();
    api.login("registered", "", CLOSED).await;
    api.change(
        &admin,
        "/system/settings",
        json!({"registration_mode":"open"}),
    )
    .await;
    state_and_errors(&api, &admin).await;
    let other = registration(&api, &admin).await;
    binding(&api, &admin, &other, credentials).await;
    api.change(&admin, CONFIG, enable).await;
    // Redis failure must not permit an unmetered start.
    let mut offline = api.app.clone();
    let failed = TcpListener::bind("127.0.0.1:0").await.unwrap();
    offline.redis =
        redis::Client::open(format!("redis://{}", failed.local_addr().unwrap())).unwrap();
    tokio::spawn(async move {
        while let Ok((conn, _)) = failed.accept().await {
            drop(conn);
        }
    });
    let local = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}{LOGIN}", local.local_addr().unwrap());
    tokio::spawn(async move {
        axum::serve(local, foundation::routes().with_state(offline))
            .await
            .unwrap()
    });
    assert_eq!(
        api.app
            .http
            .post(url)
            .json(&json!({}))
            .send()
            .await
            .unwrap()
            .status(),
        503
    );
    let mut exceeded = false;
    for _ in 0..=120 {
        let response = api
            .app
            .http
            .post(format!("{}/api/v1{LOGIN}", api.app.public_url))
            .json(&json!({}))
            .send()
            .await
            .unwrap();
        if response.status() == 429 {
            exceeded = true;
            break;
        }
        assert_eq!(response.status(), 200);
    }
    assert!(exceeded);
}
