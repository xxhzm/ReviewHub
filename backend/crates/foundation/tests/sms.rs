//! Only run via tests/sms.sh. Secret-bearing request/response data stays in memory.
use axum::{
    Json, Router,
    extract::{OriginalUri, State},
    http::{HeaderMap, StatusCode, header},
    middleware,
    response::{IntoResponse, Response},
    routing::post,
};
use foundation::App;
use hmac::{Hmac, Mac};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use std::{
    collections::HashSet,
    env,
    net::SocketAddr,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::{net::TcpListener, sync::mpsc, time::timeout};
use uuid::Uuid;

const SEND: &str = "/auth/sms/send";
const LOGIN: &str = "/auth/sms/login";
const BIND_SEND: &str = "/me/phone/send";
const BIND: &str = "/me/phone/bind";
const UNBIND: &str = "/me/phone";
const CONFIG: &str = "/system/quick-login";

struct Cloud {
    id: String,
    key: String,
    host: String,
    nonces: Mutex<HashSet<String>>,
    intercepted: AtomicBool,
    messages: mpsc::Sender<Value>,
    release: tokio::sync::Notify,
}

async fn receive(
    State(cloud): State<Arc<Cloud>>,
    OriginalUri(uri): OriginalUri,
    h: HeaderMap,
) -> Response {
    // Reconstruct a canonical request independently from the wire.
    let query = uri.query().unwrap();
    let fields =
        url::form_urlencoded::parse(query.as_bytes()).collect::<std::collections::HashMap<_, _>>();
    assert_eq!(fields.len(), 4);
    assert!(query.contains(
        "&SignName=%E6%B5%8B%E8%AF%95%20%2B%26%2A~&TemplateCode=SMS_1100&TemplateParam="
    ));
    let params: Value = serde_json::from_str(&fields["TemplateParam"]).unwrap();
    let code = params["otp"].as_str().unwrap();
    assert!(
        params.as_object().unwrap().len() == 1
            && code.len() == 6
            && code.bytes().all(|b| b.is_ascii_digit())
    );
    let phone = &fields["PhoneNumbers"];
    assert!(phone.len() == 11 && phone.bytes().all(|b| b.is_ascii_digit()));
    assert!(
        query
            == format!(
                "PhoneNumbers={phone}&SignName=%E6%B5%8B%E8%AF%95%20%2B%26%2A~&TemplateCode=SMS_1100&TemplateParam=%7B%22otp%22%3A%22{code}%22%7D"
            )
    );
    assert_eq!(h["host"], cloud.host);
    assert_eq!(h["x-acs-action"], "SendSms");
    assert_eq!(h["x-acs-version"], "2017-05-25");
    let nonce = h["x-acs-signature-nonce"].to_str().unwrap();
    assert!(Uuid::parse_str(nonce).is_ok() && cloud.nonces.lock().unwrap().insert(nonce.into()));
    let date = h["x-acs-date"].to_str().unwrap();
    assert!(date.ends_with('Z') && date.len() == 20);
    let time = chrono::DateTime::parse_from_rfc3339(date).unwrap();
    assert!((chrono::Utc::now() - time.to_utc()).num_seconds().abs() < 20);
    let empty = hex::encode(Sha256::digest([]));
    assert_eq!(h["x-acs-content-sha256"], empty);
    let mut names = h
        .keys()
        .map(|k| k.as_str())
        .filter(|k| *k == "host" || k.starts_with("x-acs-") || *k == "content-type")
        .collect::<Vec<_>>();
    names.sort();
    let signed = names.join(";");
    let canonical = names
        .iter()
        .map(|k| format!("{}:{}\n", k, h[*k].to_str().unwrap().trim()))
        .collect::<String>();
    let request = format!("POST\n/\n{query}\n{canonical}\n{signed}\n{empty}");
    let mut mac = Hmac::<Sha256>::new_from_slice(cloud.key.as_bytes()).unwrap();
    mac.update(format!("ACS3-HMAC-SHA256\n{:x}", Sha256::digest(request)).as_bytes());
    let auth = h[header::AUTHORIZATION].to_str().unwrap();
    let prefix = format!(
        "ACS3-HMAC-SHA256 Credential={},SignedHeaders={signed},Signature=",
        cloud.id
    );
    let signature = hex::decode(auth.strip_prefix(&prefix).unwrap()).unwrap();
    mac.verify_slice(&signature).unwrap();

    cloud
        .messages
        .send(json!({"phone":phone,"code":code}))
        .await
        .unwrap();
    match &phone[9..] {
        "91" => Json(json!({"Code":"isv.BUSINESS_LIMIT_CONTROL","Message":code})).into_response(),
        "92" => (StatusCode::BAD_GATEWAY, Json(json!({"Code":"OK"}))).into_response(),
        "93" => (
            StatusCode::TEMPORARY_REDIRECT,
            [(header::LOCATION, "/leak")],
        )
            .into_response(),
        "94" => "malformed".into_response(),
        "95" => {
            tokio::time::sleep(Duration::from_secs(7)).await;
            Json(json!({"Code":"OK"})).into_response()
        }
        "96" => {
            cloud.release.notified().await;
            Json(json!({"Code":"OK"})).into_response()
        }
        _ => Json(json!({"Code":"OK","RequestId":Uuid::new_v4()})).into_response(),
    }
}

fn local(value: &str) -> SocketAddr {
    let addr: SocketAddr = value.parse().unwrap();
    assert!(addr.ip().is_loopback() && addr.port() > 0);
    addr
}

struct Api {
    app: App,
    base: String,
}

struct Reply {
    status: u16,
    value: Value,
    cookie: String,
}

impl Api {
    async fn serve(app: App) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let routes = foundation::routes()
            .layer(middleware::from_fn(foundation::trace))
            .with_state(app.clone());
        tokio::spawn(async move {
            axum::serve(
                listener,
                routes.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .await
            .unwrap();
        });
        Self { app, base }
    }
    async fn call(&self, path: &str, cookie: &str, input: &Value) -> Reply {
        let method = match path {
            CONFIG | "/system/settings" => reqwest::Method::PUT,
            UNBIND => reqwest::Method::DELETE,
            "/me" | "/auth/config" => reqwest::Method::GET,
            _ => reqwest::Method::POST,
        };
        let res = self
            .app
            .http
            .request(method, format!("{}{path}", self.base))
            .header(header::ORIGIN, "http://127.0.0.1")
            .header(header::COOKIE, cookie)
            .json(input)
            .send()
            .await
            .unwrap();
        let status = res.status().as_u16();
        let cookie = res
            .headers()
            .get(header::SET_COOKIE)
            .map(|v| {
                let full = v.to_str().unwrap();
                assert!(
                    full.starts_with("rh_session=")
                        && full.contains("HttpOnly")
                        && full.contains("SameSite=Lax")
                );
                full.split(';').next().unwrap().to_owned()
            })
            .unwrap_or_default();
        assert!(status == 200 || cookie.is_empty());
        let value: Value = res.json().await.unwrap();
        assert!(
            value.get("code").is_none_or(|v| !v
                .as_str()
                .unwrap()
                .bytes()
                .all(|b| b.is_ascii_digit()))
        );
        if let Some(phone) = input["phone"].as_str() {
            assert!(!value.to_string().contains(phone));
        }
        Reply {
            status,
            value,
            cookie,
        }
    }
    async fn expect(&self, path: &str, cookie: &str, input: &Value, status: u16) -> Reply {
        let r = self.call(path, cookie, input).await;
        assert_eq!(r.status, status, "{path}");
        if status == 200 && matches!(path, SEND | BIND_SEND | BIND | UNBIND) {
            assert!(r.value == json!({"ok":true}));
        }
        r
    }
    async fn send(
        &self,
        dest: &str,
        cookie: &str,
        rx: &mut mpsc::Receiver<Value>,
        status: u16,
    ) -> Value {
        let path = if cookie.is_empty() { SEND } else { BIND_SEND };
        let reply = self
            .expect(path, cookie, &json!({"phone":dest}), status)
            .await;
        let received = next_message(rx).await;
        assert!(received["phone"] == dest.trim_start_matches("+86"));
        assert!(
            !reply.value["message"]
                .as_str()
                .unwrap_or_default()
                .contains(received["code"].as_str().unwrap())
        );
        received
    }
    async fn change(&self, cookie: &str, enabled: bool, register: bool) {
        let version: i64 = sqlx::query_scalar("SELECT version FROM quick_login_settings")
            .fetch_one(&self.app.db)
            .await
            .unwrap();
        self.expect(
            CONFIG,
            cookie,
            &json!({"version":version,"sms_enabled":enabled,"sms_registration":register}),
            200,
        )
        .await;
    }
    async fn mode(&self, cookie: &str, mode: &str) {
        let version: i64 = sqlx::query_scalar("SELECT version FROM system_settings")
            .fetch_one(&self.app.db)
            .await
            .unwrap();
        self.expect(
            "/system/settings",
            cookie,
            &json!({"version":version,"registration_mode":mode}),
            200,
        )
        .await;
    }
    // Advance only the test cooldown. Keep all hourly/daily limits in place.
    async fn advance(&self) {
        sqlx::query("UPDATE sms_challenges SET created_at=created_at-interval '61 seconds'")
            .execute(&self.app.db)
            .await
            .unwrap();
        self.reset_window("cooldown").await;
    }
    async fn reset_window(&self, scope: &str) {
        let mut conn = self
            .app
            .redis
            .get_multiplexed_async_connection()
            .await
            .unwrap();
        let keys: Vec<String> = redis::cmd("KEYS")
            .arg(format!("{}:sms:{scope}:*", self.app.prefix))
            .query_async(&mut conn)
            .await
            .unwrap();
        assert!(!keys.is_empty());
        redis::cmd("DEL")
            .arg(keys)
            .query_async::<()>(&mut conn)
            .await
            .unwrap();
    }
}

async fn next_message(rx: &mut mpsc::Receiver<Value>) -> Value {
    timeout(Duration::from_secs(2), rx.recv())
        .await
        .unwrap()
        .unwrap()
}

#[tokio::test]
#[ignore = "run bash crates/foundation/tests/sms.sh from backend with disposable Docker services"]
async fn sms_provider_and_account_lifecycle() {
    assert_eq!(env::var("APP_PROFILE").unwrap(), "demo");
    assert!(env::var("REDIS_KEY_PREFIX").unwrap().starts_with("rh-sms-"));
    let test = env::var("RH_TEST_SMS_URL").unwrap();
    let host = test
        .strip_prefix("http://127.0.0.1:")
        .unwrap()
        .parse::<u16>()
        .unwrap();
    let sock = TcpListener::bind(("127.0.0.1", host)).await.unwrap();
    let (messages, mut rx) = mpsc::channel(64);
    let cloud = Arc::new(Cloud {
        id: Uuid::new_v4().simple().to_string(),
        key: Uuid::new_v4().simple().to_string(),
        host: sock.local_addr().unwrap().to_string(),
        messages,
        nonces: Mutex::default(),
        intercepted: AtomicBool::new(false),
        release: tokio::sync::Notify::new(),
    });
    let router = Router::new()
        .route("/", post(receive))
        .route(
            "/leak",
            post(|State(c): State<Arc<Cloud>>| async move {
                c.intercepted.store(true, Ordering::SeqCst);
            }),
        )
        .with_state(cloud.clone());
    tokio::spawn(async move { axum::serve(sock, router).await.unwrap() });

    let pg = local(&env::var("RH_TEST_PG").unwrap());
    let redis = local(&env::var("RH_TEST_REDIS").unwrap());
    let db = PgPool::connect(&format!(
        "postgresql://postgres:{}@{pg}/postgres",
        env::var("POSTGRES_PASSWORD").unwrap()
    ))
    .await
    .unwrap();
    sqlx::migrate::Migrator::new(std::path::Path::new("../../migrations"))
        .await
        .unwrap()
        .run(&db)
        .await
        .unwrap();
    let app = App::new(
        db.clone(),
        redis::Client::open(format!("redis://{redis}")).unwrap(),
        reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(12))
            .build()
            .unwrap(),
    )
    .unwrap();
    let api = Api::serve(app.clone()).await;
    let mail = "owner@example.test";
    let password = Uuid::new_v4().to_string();
    foundation::init_admin(&app, mail, &password).await.unwrap();
    let account = json!({"email":mail,"password":password});
    let admin = api.expect("/auth/login", "", &account, 200).await;
    let a = &admin.cookie;
    let second = api.expect("/auth/login", "", &account, 200).await.cookie;

    let target = json!({"phone":"13800000001"});
    api.expect(SEND, "", &target, 403).await;
    api.expect(BIND_SEND, a, &target, 403).await;
    api.expect(BIND_SEND, "", &target, 401).await;
    let config = api
        .expect(
            CONFIG,
            a,
            &json!({"version":1,"sms_enabled":true,"sms_registration":true,
        "sms_access_key_id":cloud.id,"sms_access_key_secret":cloud.key,"sms_sign_name":"测试 +&*~",
        "sms_template_code":"SMS_1100","sms_code_param":"otp"}),
            200,
        )
        .await;
    assert!(
        !config.value.to_string().contains(&cloud.id)
            && !config.value.to_string().contains(&cloud.key)
    );
    assert!(rx.try_recv().is_err());
    api.expect(SEND, "", &json!({"phone":"13800000001,13800000002"}), 400)
        .await;
    let cross = api
        .app
        .http
        .post(format!("{}{SEND}", api.base))
        .header(header::ORIGIN, "https://other.example")
        .json(&target)
        .send()
        .await
        .unwrap();
    assert_eq!(cross.status(), 403);
    let first = api.send("+8613800000001", "", &mut rx, 200).await;
    let limited = api.expect(SEND, "", &target, 429).await;
    assert!(
        limited.value["message"]
            .as_str()
            .unwrap()
            .contains("秒后重试")
    );
    api.expect(BIND_SEND, a, &target, 429).await;
    api.expect(LOGIN, "", &first, 403).await;
    api.mode(a, "open").await;
    api.expect(LOGIN, "", &first, 400).await;
    let old = api.send("13800000002", "", &mut rx, 200).await;
    api.change(a, false, false).await;
    api.expect(LOGIN, "", &old, 403).await;
    api.change(a, true, false).await;
    api.expect(LOGIN, "", &old, 400).await;
    let denied = api.send("13800000003", "", &mut rx, 200).await;
    api.expect(LOGIN, "", &denied, 403).await;
    api.change(a, true, true).await;
    let closed = api.send("13800000004", "", &mut rx, 200).await;
    api.mode(a, "invite").await;
    api.expect(LOGIN, "", &closed, 403).await;
    api.mode(a, "open").await;
    let complete = api.send("13800000005", "", &mut rx, 200).await;
    api.expect(BIND, a, &complete, 400).await;
    api.expect(
        LOGIN,
        "",
        &json!({"phone":"13800000006","code":complete["code"]}),
        400,
    )
    .await;
    let (r, s) = tokio::join!(
        api.call(LOGIN, "", &complete),
        api.call(LOGIN, "", &complete)
    );
    let (user, lost) = if r.status == 200 { (r, s) } else { (s, r) };
    assert_eq!((user.status, lost.status), (200, 400));
    assert!(!user.cookie.is_empty());
    assert!(
        user.value["email"] == ""
            && user.value["has_password"] == false
            && user.value["phone_masked"] == "138****0005"
    );
    api.expect(LOGIN, "", &complete, 400).await;
    api.expect(UNBIND, &user.cookie, &Value::Null, 403).await;
    let uid = Uuid::parse_str(user.value["id"].as_str().unwrap()).unwrap();
    let count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM users u JOIN spaces s ON s.owner_id=u.id AND s.kind='personal'
        JOIN memberships m ON m.space_id=s.id AND m.user_id=u.id AND m.role='owner'
        WHERE u.id=$1 AND u.email IS NULL AND u.password_hash IS NULL AND NOT is_admin",
    )
    .bind(uid)
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(count, 1);

    // Returning users still sign in under invite-only policy and with SMS registration off.
    api.change(a, true, false).await;
    api.mode(a, "invite").await;
    api.advance().await;
    let again = api.send("+8613800000005", "", &mut rx, 200).await;
    let returned = api.expect(LOGIN, "", &again, 200).await;
    assert_eq!(returned.value["id"], user.value["id"]);
    api.advance().await;
    let inactive = api.send("13800000005", "", &mut rx, 200).await;
    sqlx::query("UPDATE users SET active=false WHERE id=$1")
        .bind(uid)
        .execute(&db)
        .await
        .unwrap();
    api.expect(LOGIN, "", &inactive, 403).await;
    sqlx::query("UPDATE users SET active=true WHERE id=$1")
        .bind(uid)
        .execute(&db)
        .await
        .unwrap();
    api.expect(LOGIN, "", &inactive, 400).await;
    api.advance().await;
    let taken = api.send("13800000005", a, &mut rx, 200).await;
    api.expect(BIND, a, &taken, 409).await;
    let pending = api.send("13800000007", a, &mut rx, 200).await;
    let bind = api.send("13800000008", a, &mut rx, 200).await;
    api.expect(LOGIN, "", &bind, 400).await;
    api.expect(BIND, &second, &bind, 400).await;
    api.expect(BIND, &user.cookie, &bind, 400).await;
    let (left, right) = tokio::join!(api.call(BIND, a, &bind), api.call(BIND, a, &bind));
    assert!(matches!(
        (left.status, right.status),
        (200, 400) | (400, 200)
    ));
    let me = api.expect("/me", a, &Value::Null, 200).await;
    assert_eq!(me.value["phone_masked"], "138****0008");
    api.expect(BIND_SEND, a, &json!({"phone":"13800000009"}), 409)
        .await;
    api.advance().await;
    let linked = api.send("13800000008", "", &mut rx, 200).await;
    let linked_session = api.expect(LOGIN, "", &linked, 200).await;
    assert_eq!(linked_session.value["id"], admin.value["id"]);
    api.advance().await;
    let unused = api.send("13800000008", "", &mut rx, 200).await;
    api.expect(UNBIND, a, &Value::Null, 200).await;
    api.expect(LOGIN, "", &unused, 400).await;
    api.expect(BIND, a, &pending, 400).await;
    api.expect("/me", &linked_session.cookie, &Value::Null, 401)
        .await;
    api.expect("/me", &second, &Value::Null, 401).await;
    assert!(api.expect("/me", a, &Value::Null, 200).await.value["phone_masked"].is_null());
    let rebind = api.send("13800000010", a, &mut rx, 200).await;
    api.expect(BIND, a, &rebind, 200).await;
    api.change(a, false, false).await;
    api.expect(UNBIND, a, &Value::Null, 200).await;
    api.change(a, true, true).await;
    api.mode(a, "open").await;
    api.expect(BIND_SEND, a, &json!({"phone":"13800000011"}), 429)
        .await;
    let session = api.expect("/auth/login", "", &account, 200).await.cookie;
    let revoked = api.send("13800000016", &session, &mut rx, 200).await;
    api.expect("/auth/logout", &session, &Value::Null, 200)
        .await;
    api.expect(BIND, &session, &revoked, 401).await;
    api.expect(BIND, a, &revoked, 400).await;

    // Attempts survive bad codes. No clock sleeps are necessary for expiry.
    let exhausted = api.send("13800000012", "", &mut rx, 200).await;
    let wrong = if exhausted["code"] == "000000" {
        "000001"
    } else {
        "000000"
    };
    for _ in 0..5 {
        api.expect(
            LOGIN,
            "",
            &json!({"phone":exhausted["phone"],"code":wrong}),
            400,
        )
        .await;
    }
    api.expect(LOGIN, "", &exhausted, 400).await;
    let expired = api.send("13800000013", "", &mut rx, 200).await;
    sqlx::query("UPDATE sms_challenges SET expires_at=clock_timestamp() WHERE used_at IS NULL")
        .execute(&db)
        .await
        .unwrap();
    api.expect(LOGIN, "", &expired, 400).await;
    let dest = json!({"phone":"13800000014"});
    let (one, two) = tokio::join!(api.call(SEND, "", &dest), api.call(SEND, "", &dest));
    assert!(matches!((one.status, two.status), (200, 429) | (429, 200)));
    let once = next_message(&mut rx).await;
    assert!(rx.try_recv().is_err());
    api.reset_window("cooldown").await;
    api.expect(SEND, "", &dest, 429).await; // DB cooldown survives cache loss.
    api.advance().await;
    let replacement = api.send("13800000014", "", &mut rx, 200).await;
    if once["code"] != replacement["code"] {
        api.expect(LOGIN, "", &once, 400).await;
    }
    let before: String = sqlx::query_scalar(
        "SELECT row_to_json(c)::text FROM sms_challenges c ORDER BY created_at DESC LIMIT 1",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    assert!(
        !before.contains("13800000014")
            && !before.contains(&format!("\"{}\"", replacement["code"].as_str().unwrap()))
    );
    api.expect(LOGIN, "", &replacement, 200).await;

    // Business errors, HTTP errors, redirection and malformed JSON never arm a code.
    for suffix in 91..=94 {
        let received = api
            .send(&format!("138000000{suffix}"), "", &mut rx, 503)
            .await;
        api.expect(LOGIN, "", &received, 400).await;
    }
    assert!(!cloud.intercepted.load(Ordering::SeqCst));
    let timeout_phone = json!({"phone":"13800000095"});
    let in_flight = async {
        let message = next_message(&mut rx).await;
        api.expect(LOGIN, "", &message, 400).await;
        message
    };
    let (_, timed_out) = tokio::join!(api.expect(SEND, "", &timeout_phone, 503), in_flight);
    api.expect(LOGIN, "", &timed_out, 400).await;
    api.expect(SEND, "", &timeout_phone, 429).await;
    assert!(rx.try_recv().is_err());

    // Disable while the RPC is in flight, then re-enable. Even a successful
    // response for the previous settings cannot authorize this login.
    let waiting_phone = json!({"phone":"13800000096"});
    let disable = async {
        let message = next_message(&mut rx).await;
        api.change(a, false, false).await;
        cloud.release.notify_one();
        message
    };
    let (_, stale) = tokio::join!(api.expect(SEND, "", &waiting_phone, 403), disable);
    api.change(a, true, true).await;
    api.expect(LOGIN, "", &stale, 400).await;

    let actions: Vec<String> = sqlx::query_scalar("SELECT action FROM audit_events")
        .fetch_all(&db)
        .await
        .unwrap();
    for name in [
        "account.sms.registered",
        "account.login",
        "account.phone.bound",
        "account.phone.unbound",
    ] {
        assert!(actions.iter().any(|v| v == name));
    }
    let audit: String = sqlx::query_scalar("SELECT json_agg(e)::text FROM audit_events e")
        .fetch_one(&db)
        .await
        .unwrap();
    for hidden in [&*cloud.id, &*cloud.key, "13800000008", "13800000005", a] {
        assert!(!audit.contains(hidden));
    }
    // Simulate a Redis outage using an unused ephemeral address.
    let dead = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut broken = app.clone();
    broken.redis = redis::Client::open(format!("redis://{}", dead.local_addr().unwrap())).unwrap();
    drop(dead);
    let offline = Api::serve(broken).await;
    let live = api.send("13800000017", "", &mut rx, 200).await;
    offline
        .expect(SEND, "", &json!({"phone":"13800000018"}), 503)
        .await;
    offline.expect(LOGIN, "", &live, 503).await;
    api.expect(LOGIN, "", &live, 200).await;
    assert!(rx.try_recv().is_err());

    // Four sends have already targeted this number, including a bind request.
    api.advance().await;
    api.send("13800000005", "", &mut rx, 200).await;
    api.advance().await;
    api.expect(SEND, "", &json!({"phone":"+8613800000005"}), 429)
        .await;
    assert!(rx.try_recv().is_err());

    // Saturate each distinct rolling window in the disposable Redis instance.
    let mut conn = app.redis.get_multiplexed_async_connection().await.unwrap();
    for (scope, max) in [("ip-send", 30), ("all-minute", 100), ("all-day", 1000)] {
        let keys: Vec<String> = redis::cmd("KEYS")
            .arg(format!("{}:sms:{scope}:*", app.prefix))
            .query_async(&mut conn)
            .await
            .unwrap();
        assert_eq!(keys.len(), 1);
        redis::Script::new("local t=redis.call('TIME'); for n=1,tonumber(ARGV[1]) do redis.call('ZADD',KEYS[1],t[1]*1000000+t[2],n) end")
            .key(&keys[0]).arg(max).invoke_async::<()>(&mut conn).await.unwrap();
        api.expect(SEND, "", &json!({"phone":"13800000019"}), 429)
            .await;
        api.reset_window(scope).await;
        assert!(rx.try_recv().is_err());
        api.expect(SEND, "", &json!({"phone":format!("139{max:08}")}), 200)
            .await;
        next_message(&mut rx).await;
    }
}
