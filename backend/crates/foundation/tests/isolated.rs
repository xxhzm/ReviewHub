//! Run only through tests/isolated.sh with fresh Docker instances.
use axum::{
    Form, Json, Router,
    http::header,
    middleware,
    response::{IntoResponse, Redirect},
    routing::{get, post},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use foundation::{App, Job, enqueue, fence, init_admin, require_repo, require_space};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use std::{collections::HashMap, env, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::TcpListener,
    sync::mpsc,
};
use uuid::Uuid;

async fn smtp() -> mpsc::Receiver<String> {
    let listener = TcpListener::bind(format!("127.0.0.1:{}", env::var("SMTP_PORT").unwrap()))
        .await
        .unwrap();
    let (tx, rx) = mpsc::channel(8);
    tokio::spawn(async move {
        while let Ok((sock, _)) = listener.accept().await {
            let tx = tx.clone();
            tokio::spawn(async move {
                let (rd, mut w) = sock.into_split();
                let mut lines = BufReader::new(rd).lines();
                w.write_all(b"220 localhost\r\n").await.unwrap();
                while let Ok(Some(line)) = lines.next_line().await {
                    if line == "QUIT" {
                        break;
                    }
                    if line == "DATA" {
                        w.write_all(b"354 send\r\n").await.unwrap();
                        let mut msg = String::new();
                        while let Some(part) = lines.next_line().await.unwrap() {
                            if part == "." {
                                break;
                            }
                            msg.push_str(&part);
                            msg.push_str("\r\n");
                        }
                        let (headers, body) = msg.split_once("\r\n\r\n").unwrap();
                        let plain = if headers.to_ascii_lowercase().contains("base64") {
                            STANDARD.decode(body.replace("\r\n", "")).unwrap()
                        } else {
                            quoted_printable::decode(body, quoted_printable::ParseMode::Robust)
                                .unwrap()
                        };
                        tx.send(String::from_utf8(plain).unwrap()).await.unwrap();
                    }
                    w.write_all(b"250 ok\r\n").await.unwrap();
                }
            });
        }
    });
    rx
}
async fn next_mail(rx: &mut mpsc::Receiver<String>) -> String {
    tokio::time::timeout(Duration::from_secs(5), rx.recv())
        .await
        .unwrap()
        .unwrap()
}
fn code(body: &str) -> String {
    body.split(|c: char| !c.is_ascii_digit())
        .find(|s| s.len() == 8)
        .unwrap()
        .to_owned()
}
fn invitation(body: &str) -> String {
    body.split_once("#invite_token=")
        .unwrap()
        .1
        .trim()
        .to_owned()
}
fn uid(v: &Value) -> Uuid {
    Uuid::parse_str(v.as_str().unwrap()).unwrap()
}
struct Api {
    app: App,
    base: String,
}
impl Api {
    async fn call(
        &self,
        method: &str,
        url: &str,
        cookie: &str,
        body: Value,
        expected: u16,
    ) -> (Value, String) {
        let res = self
            .app
            .http
            .request(method.parse().unwrap(), format!("{}{url}", self.base))
            .header(header::COOKIE, cookie)
            .json(&body)
            .send()
            .await
            .unwrap();
        let trace = res.headers()["x-trace-id"].to_str().unwrap().to_owned();
        let status = res.status().as_u16();
        let cookies = res
            .headers()
            .get_all(header::SET_COOKIE)
            .iter()
            .map(|h| h.to_str().unwrap().split(';').next().unwrap())
            .collect::<Vec<_>>()
            .join("; ");
        let data = if status == 303 {
            Value::Null
        } else {
            res.json::<Value>().await.unwrap()
        };
        assert_eq!(
            status,
            expected,
            "{method} {}: {:?}",
            url.split('?').next().unwrap(),
            data.get("message")
        );
        if status >= 400 {
            assert_eq!(data["trace_id"], trace);
        }
        (data, cookies)
    }
    async fn send(&self, url: &str, cookie: &str, data: Value, status: u16) -> Value {
        self.call("POST", url, cookie, data, status).await.0
    }
    async fn get(&self, url: &str, cookie: &str) -> Value {
        self.call("GET", url, cookie, json!({}), 200).await.0
    }
}
async fn serve(router: Router) -> String {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(l, router).await.unwrap() });
    format!("http://{addr}")
}
async fn mock_git() -> String {
    let routes = Router::new()
        .route(
            "/login/oauth/access_token",
            post(|Form(req): Form<HashMap<String, String>>| async move {
                assert_eq!(req["grant_type"], "authorization_code");
                assert_eq!(req["code_verifier"].len(), 64);
                Json(json!({"access_token":Uuid::new_v4()}))
            }),
        )
        .route(
            "/api/v1/user",
            get(|| async { Json(json!({"id":777,"email":"unrelated@example.test"})) }),
        );
    serve(routes).await
}
#[tokio::test]
#[ignore = "run bash crates/foundation/tests/isolated.sh from backend to create disposable Docker dependencies"]
async fn identity_authorization_and_fencing() {
    let pg = env::var("RH_TEST_PG").unwrap();
    let redis = env::var("RH_TEST_REDIS").unwrap();
    assert!(pg.starts_with("127.0.0.1:") && redis.starts_with("127.0.0.1:"));
    let db = PgPool::connect(&format!(
        "postgresql://postgres:{}@{pg}/postgres",
        env::var("POSTGRES_PASSWORD").unwrap()
    ))
    .await
    .unwrap();
    let m = sqlx::migrate::Migrator::new(std::path::Path::new("../../migrations"))
        .await
        .unwrap();
    let previous = sqlx::migrate::Migrator {
        migrations: m
            .iter()
            .filter(|m| m.version <= 3)
            .cloned()
            .collect::<Vec<_>>()
            .into(),
        ..sqlx::migrate::Migrator::DEFAULT
    };
    previous.run(&db).await.unwrap();
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT max(version) FROM _sqlx_migrations")
            .fetch_one(&db)
            .await
            .unwrap(),
        3
    );
    sqlx::raw_sql(
        "UPDATE system_settings SET version=11, registration_mode='invite';
         INSERT INTO users(email,verified_at) VALUES('existing@example.test',now());
         INSERT INTO verification_tokens(email,purpose,digest,expires_at)
         VALUES ('migration@example.test','verify','before-upgrade',now()-interval '10 days')",
    )
    .execute(&db)
    .await
    .unwrap();
    m.run(&db).await.unwrap();
    m.run(&db).await.unwrap();
    assert!(
        sqlx::query_scalar::<_, bool>(
            "SELECT version=11 AND registration_mode='invite' AND identity_retention_days=7
            AND EXISTS (SELECT FROM _sqlx_migrations WHERE version=4 AND success)
            AND EXISTS (SELECT FROM _sqlx_migrations WHERE version=7 AND success)
            AND EXISTS (SELECT FROM users WHERE email='existing@example.test' AND verified_at IS NOT NULL)
            AND EXISTS (SELECT FROM verification_tokens WHERE digest='before-upgrade')
         FROM system_settings"
        )
        .fetch_one(&db)
        .await
        .unwrap()
    );
    assert_eq!(env::var("SMTP_HOST").unwrap(), "127.0.0.1");
    let mut mailbox = smtp().await;
    let http = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(15))
        .build()
        .unwrap();
    let app = App::new(
        db.clone(),
        redis::Client::open(format!("redis://{redis}")).unwrap(),
        http,
    )
    .unwrap();
    let router = foundation::routes()
        .layer(middleware::from_fn(foundation::trace))
        .with_state(app.clone());
    let api = Api {
        app: app.clone(),
        base: serve(router).await,
    };
    let owner_mail = "owner@example.test";
    let email = "developer@example.test";
    let password = Uuid::new_v4().to_string();
    let owner_login = json!({"email":owner_mail,"password":password});
    init_admin(&app, owner_mail, &password).await.unwrap();
    assert!(init_admin(&app, email, &password).await.is_err());
    let (owner, a) = api
        .call("POST", "/auth/login", "", owner_login.clone(), 200)
        .await;
    let owner_id = uid(&owner["id"]);
    assert!(owner["is_admin"].as_bool().unwrap());
    let personal = uid(&api.get("/spaces", &a).await["items"][0]["id"]);
    let team = uid(&api.send("/spaces", &a, json!({"name":"团队"}), 200).await["id"]);
    let inv = format!("/spaces/{team}/invitations");
    let r = api
        .send(&inv, &a, json!({"email":email,"role":"observer"}), 200)
        .await;
    let invitation_id = uid(&r["id"]);
    let token = invitation(&next_mail(&mut mailbox).await);
    assert!(!r.to_string().contains(&token));
    let login = json!({"email":email,"password":password});
    api.send("/auth/register", "", login.clone(), 403).await;
    api.send(
        "/auth/register",
        "",
        json!({"email":email,"password":password,"invitation_id":invitation_id,"token":token}),
        200,
    )
    .await;
    let verify = json!({"email":email,"code":code(&next_mail(&mut mailbox).await)});
    api.send(
        "/auth/verify",
        "",
        json!({"email":email,"code":"incorrect"}),
        400,
    )
    .await;
    api.send("/auth/verify", "", verify.clone(), 200).await;
    api.send("/auth/verify", "", verify, 400).await;
    let (member, b) = api
        .call("POST", "/auth/login", "", login.clone(), 200)
        .await;
    let member_id = uid(&member["id"]);
    assert!(require_space(&app, member_id, team, "view").await.is_err());
    assert_eq!(
        api.get("/me/invitations", &b).await["items"][0]["id"],
        r["id"]
    );
    let active_sessions = api.get("/me/sessions", &b).await;
    assert_eq!(active_sessions["items"][0]["current"], true);
    let session_id = uid(&active_sessions["items"][0]["id"]);
    api.call(
        "DELETE",
        &format!("/me/sessions/{session_id}"),
        &a,
        json!({}),
        403,
    )
    .await;
    let accept = format!("/invitations/{invitation_id}/accept");
    let acceptance = json!({"token":token});
    api.send(&accept, &a, acceptance.clone(), 403).await;
    api.send(&accept, &b, json!({"token":"wrong"}), 403).await;
    let (one, two) = tokio::join!(
        api.app
            .http
            .post(format!("{}{accept}", api.base))
            .header(header::COOKIE, &b)
            .json(&acceptance)
            .send(),
        api.app
            .http
            .post(format!("{}{accept}", api.base))
            .header(header::COOKIE, &b)
            .json(&acceptance)
            .send()
    );
    let mut statuses = [
        one.unwrap().status().as_u16(),
        two.unwrap().status().as_u16(),
    ];
    statuses.sort();
    assert_eq!(statuses, [200, 409]);
    api.send(&accept, &b, acceptance, 409).await;
    assert_eq!(api.get(&inv, &a).await["items"][0]["status"], "accepted");
    let second = uid(&api.send("/spaces", &a, json!({"name":"团队二"}), 200).await["id"]);
    let second_inv = format!("/spaces/{second}/invitations");
    let withdrawn = uid(&api
        .send(&second_inv, &a, json!({"email":email,"role":"admin"}), 200)
        .await["id"]);
    let token2 = invitation(&next_mail(&mut mailbox).await);
    api.call(
        "DELETE",
        &format!("{second_inv}/{withdrawn}"),
        &a,
        json!({}),
        200,
    )
    .await;
    api.send(
        &format!("/invitations/{withdrawn}/accept"),
        &b,
        json!({"token":token2}),
        409,
    )
    .await;
    assert!(
        require_space(&app, member_id, personal, "view")
            .await
            .is_err()
    );
    api.call(
        "GET",
        &format!("/spaces/{personal}/members"),
        &b,
        json!({}),
        403,
    )
    .await;
    let target = format!("/spaces/{team}/members/{member_id}");
    api.call(
        "PUT",
        &target,
        &b,
        json!({"role":"owner","active":true}),
        403,
    )
    .await;
    api.call(
        "PUT",
        &format!("/spaces/{team}/members/{owner_id}"),
        &a,
        json!({"role":"observer","active":false}),
        403,
    )
    .await;
    assert_eq!(
        api.get(
            &format!("/audit-events?space_id={team}&q=authorization.denied"),
            &a
        )
        .await["total"],
        2
    );
    let git = mock_git().await;
    let instance:Uuid=sqlx::query_scalar("INSERT INTO git_instances(space_id,owner_id,provider,base_url,actor_id,token_cipher,api_version,capabilities) VALUES($1,$2,'gitea',$3,'1',$4,'test','{}') RETURNING id").bind(team).bind(owner_id).bind(git).bind(app.seal(&password).unwrap()).fetch_one(&db).await.unwrap();
    let rid:Uuid=sqlx::query_scalar("INSERT INTO repositories(space_id,instance_id,external_id,path,default_branch,owner_id,mode) VALUES($1,$2,'1','team/project','main',$3,'team') RETURNING id").bind(team).bind(instance).bind(owner_id).fetch_one(&db).await.unwrap();
    sqlx::query("INSERT INTO repo_members(space_id,repo_id,user_id,role) VALUES($1,$2,$3,'owner')")
        .bind(team)
        .bind(rid)
        .bind(owner_id)
        .execute(&db)
        .await
        .unwrap();
    assert!(require_repo(&app, member_id, rid, "view").await.is_err());
    let repo_member = format!("/repos/{rid}/members/{member_id}");
    api.call(
        "PUT",
        &repo_member,
        &a,
        json!({"role":"observer","active":true}),
        200,
    )
    .await;
    assert_eq!(
        require_repo(&app, member_id, rid, "view").await.unwrap(),
        team
    );
    assert!(require_repo(&app, member_id, rid, "manage").await.is_err());
    api.call(
        "PUT",
        &repo_member,
        &b,
        json!({"role":"admin","active":true}),
        403,
    )
    .await;
    api.call(
        "PUT",
        &repo_member,
        &a,
        json!({"role":"reviewer","active":true,"version":1}),
        200,
    )
    .await;
    require_repo(&app, member_id, rid, "approve").await.unwrap();
    let roles = format!("/repos/{rid}/roles");
    let ver = api.get(&roles, &b).await["version"].clone();
    let change = json!({"role":"reviewer","version":ver,"permissions":["view"]});
    api.call("PUT", &roles, &b, change.clone(), 403).await;
    sqlx::query("INSERT INTO review_snapshots(space_id,repo_id,target,number,head,base,source,target_branch,author_id,url,commits,policy_version,policy,input_digest,epoch,gate) VALUES($1,$2,'test',1,'h','b','x','y','a','',ARRAY['h'],1,'{}','x',1,'APPROVED_EXCEPTION')").bind(team).bind(rid).execute(&db).await.unwrap();
    api.call("PUT", &roles, &a, change.clone(), 200).await;
    api.call("PUT", &roles, &a, change, 409).await;
    assert!(require_repo(&app, member_id, rid, "approve").await.is_err());
    assert!(
        sqlx::query_scalar::<_, bool>(
            "SELECT dirty AND gate='PENDING' FROM review_snapshots WHERE repo_id=$1"
        )
        .bind(rid)
        .fetch_one(&db)
        .await
        .unwrap()
    );
    assert_eq!(
        api.get(&format!("/repos/{rid}/effective-permissions"), &b)
            .await["permissions"],
        json!(["view"])
    );
    assert_eq!(
        api.get(&format!("/repos/{rid}/members"), &a).await["total"],
        2
    );
    let notifications = api.get("/notifications", &a).await;
    let n = uid(&notifications["items"][0]["id"]);
    api.send(&format!("/notifications/{n}/read"), &b, json!({}), 403)
        .await;
    api.send(&format!("/notifications/{n}/read"), &a, json!({}), 200)
        .await;
    oauth(&api, &a, &b, instance, &password).await;
    jobs(&app, team, personal, rid).await;
    api.call(
        "PUT",
        &target,
        &a,
        json!({"active":false,"role":"observer"}),
        200,
    )
    .await;
    assert!(require_repo(&app, member_id, rid, "view").await.is_err());
    api.call(
        "PUT",
        &target,
        &a,
        json!({"active":true,"role":"observer"}),
        200,
    )
    .await;
    assert!(require_repo(&app, member_id, rid, "view").await.is_err());
    api.call(
        "PUT",
        &repo_member,
        &a,
        json!({"role":"admin","active":true}),
        200,
    )
    .await;
    api.send(
        &format!("/repos/{rid}/transfer"),
        &a,
        json!({"user_id":member_id}),
        200,
    )
    .await;
    assert!(require_repo(&app, owner_id, rid, "owner").await.is_err());
    require_repo(&app, member_id, rid, "owner").await.unwrap();
    api.send(
        &format!("/spaces/{team}/transfer"),
        &a,
        json!({"user_id":member_id}),
        200,
    )
    .await;
    require_space(&app, member_id, team, "owner").await.unwrap();
    retention(&api, &a, &b, personal, instance, owner_id, &owner_login).await;
    configure_quick_login(&api, &a, &b).await;
    api.send("/auth/forgot", "", json!({"email":email}), 200)
        .await;
    let new_password = Uuid::new_v4().to_string();
    let reset =
        json!({"email":email,"code":code(&next_mail(&mut mailbox).await),"password":new_password});
    api.send("/auth/reset", "", reset.clone(), 200).await;
    api.send("/auth/reset", "", reset, 400).await;
    api.call("GET", "/me", &b, json!({}), 401).await;
    api.send("/auth/login", "", login, 401).await;
    let (_, c) = api
        .call(
            "POST",
            "/auth/login",
            "",
            json!({"email":email,"password":new_password}),
            200,
        )
        .await;
    api.send("/auth/logout", &c, json!({}), 200).await;
    api.call("GET", "/me", &c, json!({}), 401).await;
    assert_eq!(
        api.get("/system/settings", &a).await["registration_mode"],
        "invite"
    );
    // A pre-0004 client only sends the registration policy and version.
    let (saved, _) = api
        .call(
            "PUT",
            "/system/settings",
            &a,
            json!({"registration_mode":"open","version":12}),
            200,
        )
        .await;
    assert_eq!(saved["identity_retention_days"], 2);
    assert_eq!(saved["version"], 13);
    assert_eq!(
        api.get("/system/settings", &a).await["identity_retention_days"],
        2
    );
    assert_eq!(
        api.get("/auth/config", "").await["registration_mode"],
        "open"
    );
    disable_quick_login(&api, &a).await;
    for _ in 0..5 {
        api.send("/auth/register", "", owner_login.clone(), 200)
            .await;
    }
    api.send("/auth/register", "", owner_login, 429).await;
    let fresh = "fresh@example.test";
    let registration = json!({"email":fresh,"password":password});
    api.send("/auth/register", "", registration.clone(), 200)
        .await;
    let locked = code(&next_mail(&mut mailbox).await);
    for _ in 0..5 {
        api.send(
            "/auth/verify",
            "",
            json!({"email":fresh,"code":"wrong"}),
            400,
        )
        .await;
    }
    api.send(
        "/auth/verify",
        "",
        json!({"email":fresh,"code":locked}),
        400,
    )
    .await;
    api.send("/auth/register", "", registration.clone(), 200)
        .await;
    let expired = code(&next_mail(&mut mailbox).await);
    sqlx::query("UPDATE verification_tokens SET expires_at=now() WHERE email=$1")
        .bind(fresh)
        .execute(&db)
        .await
        .unwrap();
    api.send(
        "/auth/verify",
        "",
        json!({"email":fresh,"code":expired}),
        400,
    )
    .await;
    api.send("/auth/register", "", registration.clone(), 200)
        .await;
    let valid = code(&next_mail(&mut mailbox).await);
    api.send("/auth/verify", "", json!({"email":fresh,"code":valid}), 200)
        .await;
    let (_, jar) = api
        .call("POST", "/auth/login", "", registration.clone(), 200)
        .await;
    let my_session = uid(&api.get("/me/sessions", &jar).await["items"][0]["id"]);
    api.call(
        "DELETE",
        &format!("/me/sessions/{my_session}"),
        &jar,
        json!({}),
        200,
    )
    .await;
    api.call("GET", "/me", &jar, json!({}), 401).await;
    email_binding(&api, &mut mailbox, registration, &a, team, rid).await;
    let mut conn = db.acquire().await.unwrap();
    assert!(
        foundation::audit(
            &mut conn,
            personal,
            Some(rid),
            Some(owner_id),
            "wrong.space",
            json!({})
        )
        .await
        .is_err()
    );
    foundation::audit(
        &mut conn,
        personal,
        None,
        Some(owner_id),
        "redaction",
        json!({"api_key":password,"safe":"yes"}),
    )
    .await
    .unwrap();
    let result = api
        .get(
            &format!("/audit-events?space_id={personal}&q=redaction"),
            &a,
        )
        .await;
    assert_eq!(result["items"][0]["detail"]["safe"], "yes");
    assert!(!result.to_string().contains(&password));
    assert!(
        sqlx::query("UPDATE audit_events SET action='changed' WHERE action='redaction'")
            .execute(&db)
            .await
            .is_err()
    );
    let mut offline = app.clone();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    offline.redis = redis::Client::open(format!("redis://127.0.0.1:{port}")).unwrap();
    let offline_server = serve(foundation::routes().with_state(offline)).await;
    let response = app
        .http
        .post(format!("{offline_server}/auth/login"))
        .json(&json!({"email":owner_mail,"password":password}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 503);
}
const QUICK: &str = "/system/quick-login";

async fn configure_quick_login(api: &Api, admin: &str, member: &str) {
    let initial = api.get(QUICK, admin).await;
    assert_eq!(initial["version"], 1);
    assert_eq!(initial["sms_code_param"], "code");
    assert_eq!(initial["sms_configured"], false);
    assert_eq!(initial["github_configured"], false);
    assert_eq!(
        initial["github_callback_url"],
        format!("{}/api/v1/auth/github/callback", api.app.public_url)
    );
    let public = api.get("/auth/config", "").await;
    assert_eq!(
        public,
        json!({"registration_mode":"invite","sms_enabled":false,"sms_registration":false,"github_enabled":false,"github_registration":false})
    );
    for (cookie, status) in [("", 401), (member, 403)] {
        api.call("GET", QUICK, cookie, json!({}), status).await;
        api.call("PUT", QUICK, cookie, json!({"version":1}), status)
            .await;
    }
    for bad in [
        json!({"version":1,"sms_enabled":true}),
        json!({"version":1,"github_enabled":true,"github_client_id":"local"}),
        json!({"version":1,"sms_code_param":"bad value"}),
        json!({"version":1,"sms_template_code":"invalid"}),
    ] {
        api.call("PUT", QUICK, admin, bad, 400).await;
    }
    let access = Uuid::new_v4().simple().to_string();
    let sms = Uuid::new_v4().simple().to_string();
    let github = Uuid::new_v4().simple().to_string();
    let replacement = Uuid::new_v4().simple().to_string();
    let (error, _) = api
        .call(
            "PUT",
            QUICK,
            admin,
            json!({
                "version":1, "sms_access_key_id":access, "sms_access_key_secret":sms,
                "github_client_secret":github,"sms_enabled":true
            }),
            400,
        )
        .await;
    let update = json!({
        "version":1,"sms_enabled":true,"sms_registration":true,
        "sms_sign_name":"本地签名","sms_template_code":"SMS_10001","sms_code_param":"pin",
        "sms_access_key_id":access,"sms_access_key_secret":sms,
        "github_enabled":true,"github_registration":true,
        "github_client_id":"local","github_client_secret":github
    });
    let put = || {
        api.app
            .http
            .put(format!("{}{QUICK}", api.base))
            .header(header::COOKIE, admin)
            .json(&update)
            .send()
    };
    let (a, b) = tokio::join!(put(), put());
    let (a, b) = (a.unwrap(), b.unwrap());
    let mut statuses = [a.status().as_u16(), b.status().as_u16()];
    statuses.sort();
    assert_eq!(statuses, [200, 409]);
    let visible = api.get(QUICK, admin).await;
    assert_eq!(visible["version"], 2);
    for field in [
        "sms_registration",
        "github_registration",
        "sms_configured",
        "github_configured",
    ] {
        assert_eq!(visible[field], true);
    }
    let public = api.get("/auth/config", "").await;
    assert_eq!(
        public,
        json!({"registration_mode":"invite","sms_enabled":true,"sms_registration":false,"github_enabled":true,"github_registration":false})
    );
    let (rotated, _) = api
        .call(
            "PUT",
            QUICK,
            admin,
            json!({
                "version":2, "sms_access_key_id":"", "sms_access_key_secret":"",
                "github_client_secret":replacement
            }),
            200,
        )
        .await;
    assert_eq!(rotated["version"], 3);
    assert_eq!(rotated["sms_code_param"], "pin");
    let row: Value = sqlx::query_scalar("SELECT to_jsonb(q) FROM quick_login_settings q")
        .fetch_one(&api.app.db)
        .await
        .unwrap();
    for (field, value) in [
        ("sms_access_key_id_cipher", &access),
        ("sms_access_key_secret_cipher", &sms),
        ("github_client_secret_cipher", &replacement),
    ] {
        assert!(api.app.open(row[field].as_str().unwrap()).unwrap() == *value);
    }
    let audit: Vec<Value> = sqlx::query_scalar(
        "SELECT detail FROM audit_events WHERE action='system.quick_login.changed' ORDER BY created_at"
    ).fetch_all(&api.app.db).await.unwrap();
    assert_eq!(audit.len(), 2);
    assert_eq!(audit[1]["before"]["version"], 2);
    assert_eq!(audit[1]["after"]["version"], 3);
    assert_eq!(audit[1]["github_rotated"], true);
    assert_eq!(audit[1]["sms_rotated"], false);
    let responses = [
        a.text().await.unwrap(),
        b.text().await.unwrap(),
        visible.to_string(),
        rotated.to_string(),
        public.to_string(),
        error.to_string(),
        json!(audit).to_string(),
    ]
    .join(" ");
    for key in [
        "sms_access_key_id",
        "sms_access_key_secret",
        "github_client_secret",
        "_cipher",
    ] {
        assert!(!responses.contains(key));
    }
    for value in [&access, &sms, &github, &replacement] {
        assert!(!responses.contains(value));
        assert!(!row.to_string().contains(value));
    }
}

async fn disable_quick_login(api: &Api, admin: &str) {
    // A legacy settings PUT changed only global policy. Both registration preferences now apply.
    assert_eq!(
        api.get("/auth/config", "").await,
        json!({
            "registration_mode":"open","sms_enabled":true,"sms_registration":true,
            "github_enabled":true,"github_registration":true
        })
    );
    let (disabled, _) = api
        .call(
            "PUT",
            QUICK,
            admin,
            json!({
                "version":3,"sms_enabled":false,"github_enabled":false,"github_client_secret":""
            }),
            200,
        )
        .await;
    assert_eq!(disabled["sms_configured"], true);
    assert_eq!(disabled["github_configured"], true);
    assert_eq!(disabled["sms_registration"], false);
    assert_eq!(disabled["github_registration"], false);
    let (saved, _) = api
        .call(
            "PUT",
            QUICK,
            admin,
            json!({
                "version":4,"clear_sms":true,"sms_enabled":true,"github_enabled":true
            }),
            200,
        )
        .await;
    assert_eq!(saved["sms_sign_name"], "");
    assert_eq!(saved["sms_template_code"], "");
    assert_eq!(saved["sms_code_param"], "code");
    assert_eq!(saved["sms_enabled"], false);
    assert_eq!(saved["sms_configured"], false);
    assert_eq!(saved["github_enabled"], true);
    assert_eq!(saved["github_registration"], false);
    let (cleared, _) = api
        .call(
            "PUT",
            QUICK,
            admin,
            json!({"version":5,"clear_github":true}),
            200,
        )
        .await;
    assert_eq!(cleared["github_client_id"], "");
    assert_eq!(cleared["github_enabled"], false);
    assert_eq!(cleared["github_configured"], false);
    assert!(
        sqlx::query_scalar::<_, bool>(
            "SELECT sms_access_key_id_cipher IS NULL AND sms_access_key_secret_cipher IS NULL
         AND github_client_secret_cipher IS NULL FROM quick_login_settings"
        )
        .fetch_one(&api.app.db)
        .await
        .unwrap()
    );
    assert_eq!(api.get("/system/settings", admin).await["version"], 13);
}

async fn email_binding(
    api: &Api,
    mailbox: &mut mpsc::Receiver<String>,
    credentials: Value,
    admin: &str,
    team: Uuid,
    repo: Uuid,
) {
    let db = &api.app.db;
    let (user, first) = api
        .call("POST", "/auth/login", "", credentials.clone(), 200)
        .await;
    let (_, second) = api.call("POST", "/auth/login", "", credentials, 200).await;
    let id = uid(&user["id"]);
    // Convert only this disposable fixture to an account with no mailbox. Keep both
    // real sessions, so the same user can exercise the cross-session refusal.
    sqlx::query("UPDATE users SET email=NULL,password_hash=NULL WHERE id=$1")
        .bind(id)
        .execute(db)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO sms_identities(user_id,phone_digest,phone_masked)
                 VALUES ($1,repeat('a',64),'138****0000')",
    )
    .bind(id)
    .execute(db)
    .await
    .unwrap();
    let me = api.get("/me", &first).await;
    assert_eq!(me["email"], "");
    assert_eq!(me["phone_masked"], "138****0000");
    assert!(me["github_login"].is_null());
    assert_eq!(me["has_password"], false);
    assert_eq!(api.get("/me/invitations", &first).await["total"], 0);
    let address = json!({"email":"  Bound@Example.Test "});
    let send = "/me/email/send";
    let bind = "/me/email/bind";
    api.send(send, "", address.clone(), 401).await;
    api.send(send, admin, address.clone(), 409).await;
    api.send(send, &first, json!({"email":"invalid"}), 400)
        .await;
    api.send(send, &first, json!({"email":"owner@example.test"}), 200)
        .await;
    assert!(mailbox.try_recv().is_err());
    let invite = api
        .send(
            &format!("/spaces/{team}/invitations"),
            admin,
            json!({"email":"bound@example.test","role":"observer"}),
            200,
        )
        .await;
    let accept = format!("/invitations/{}/accept", uid(&invite["id"]));
    let token = json!({"token":invitation(&next_mail(mailbox).await)});
    api.send(&accept, &first, token.clone(), 403).await;
    assert_eq!(api.get("/me/invitations", &first).await["total"], 0);
    assert!(require_repo(&api.app, id, repo, "view").await.is_err());

    let personal = uid(&api.get("/spaces", &first).await["items"][0]["id"]);
    let members = api
        .get(
            &format!("/spaces/{personal}/members?q={}", &id.to_string()[..8]),
            &first,
        )
        .await;
    assert_eq!(members["total"], 1);
    assert_eq!(
        members["items"][0]["email"],
        format!("用户-{}", &id.to_string()[..8])
    );
    assert!(!members.to_string().contains("138****0000"));

    let password = Uuid::new_v4().to_string();
    api.send(send, &first, address.clone(), 200).await;
    let expired = code(&next_mail(mailbox).await);
    sqlx::query(
        "UPDATE email_bind_challenges SET expires_at=now()-interval '3 days' WHERE user_id=$1",
    )
    .bind(id)
    .execute(db)
    .await
    .unwrap();
    api.send(
        bind,
        &first,
        json!({"email":address["email"],"code":expired,"password":password}),
        400,
    )
    .await;
    sqlx::raw_sql(
        "INSERT INTO sms_challenges(id,phone_digest,purpose,config_version,digest,expires_at)
         VALUES (gen_random_uuid(),repeat('b',64),'login',1,'expired',now()-interval '3 days');
         INSERT INTO github_states(digest,browser_digest,settings_version,registration_requested,encrypted_verifier,expires_at)
         VALUES ('expired','browser',1,false,'fixture',now()-interval '3 days');"
    ).execute(db).await.unwrap();
    assert_eq!(
        foundation::purge_expired_identity_data(&api.app)
            .await
            .unwrap(),
        3
    );
    assert!(
        sqlx::query_scalar::<_, bool>(
            "SELECT NOT EXISTS (SELECT FROM email_bind_challenges)
          AND NOT EXISTS (SELECT FROM github_states)
          AND NOT EXISTS (SELECT FROM sms_challenges)"
        )
        .fetch_one(db)
        .await
        .unwrap()
    );

    api.send(send, &first, address.clone(), 200).await;
    let locked = code(&next_mail(mailbox).await);
    for _ in 0..5 {
        api.send(
            bind,
            &first,
            json!({"email":address["email"],"code":"wrong","password":password}),
            400,
        )
        .await;
    }
    api.send(
        bind,
        &first,
        json!({"email":address["email"],"code":locked,"password":password}),
        400,
    )
    .await;
    api.send(send, &first, address.clone(), 200).await;
    let valid = code(&next_mail(mailbox).await);
    let verify = json!({"email":address["email"],"code":valid,"password":password});
    api.send(bind, &second, verify.clone(), 400).await;
    api.send(
        bind,
        &first,
        json!({"email":"different@example.test","code":valid,"password":password}),
        400,
    )
    .await;
    api.send("/auth/reset", "", verify.clone(), 400).await;
    let submit = || {
        api.app
            .http
            .post(format!("{}{bind}", api.base))
            .header(header::COOKIE, &first)
            .json(&verify)
            .send()
    };
    let (a, b) = tokio::join!(submit(), submit());
    let mut statuses = [a.unwrap().status().as_u16(), b.unwrap().status().as_u16()];
    statuses.sort();
    assert_eq!(statuses, [200, 409]);
    api.send(bind, &first, verify, 409).await;
    let (logged, _) = api
        .call(
            "POST",
            "/auth/login",
            "",
            json!({
                "email":"bound@example.test","password":password
            }),
            200,
        )
        .await;
    assert_eq!(logged["id"], user["id"]);
    assert_eq!(logged["email"], "bound@example.test");
    assert_eq!(logged["has_password"], true);
    assert!(logged == api.get("/me", &first).await);
    assert_eq!(api.get("/me/invitations", &first).await["total"], 1);
    api.send(&accept, &first, token, 200).await;
    assert!(require_repo(&api.app, id, repo, "view").await.is_err());
    let events: Vec<Value> = sqlx::query_scalar(
        "SELECT detail FROM audit_events WHERE user_id=$1 AND action='account.email.bound'",
    )
    .bind(id)
    .fetch_all(db)
    .await
    .unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0], json!({}));
}

async fn retention(
    api: &Api,
    admin: &str,
    space_owner: &str,
    personal: Uuid,
    instance: Uuid,
    owner_id: Uuid,
    login: &Value,
) {
    let db = &api.app.db;
    let settings = "/system/settings";
    let initial = api.get(settings, admin).await;
    assert_eq!(initial["identity_retention_days"], 7);
    assert_eq!(initial["version"], 11);
    let change = json!({"identity_retention_days":2, "version":11});
    api.call("GET", settings, "", json!({}), 401).await;
    api.call("GET", settings, space_owner, json!({}), 403).await;
    api.call("PUT", settings, space_owner, change.clone(), 403)
        .await;
    for days in [0, -1, 366] {
        api.call(
            "PUT",
            settings,
            admin,
            json!({"identity_retention_days":days,"version":11}),
            400,
        )
        .await;
    }
    assert!(
        sqlx::query("UPDATE system_settings SET identity_retention_days=0")
            .execute(db)
            .await
            .is_err()
    );
    let (saved, _) = api.call("PUT", settings, admin, change.clone(), 200).await;
    assert_eq!(
        saved,
        json!({"registration_mode":"invite","version":12,"identity_retention_days":2})
    );
    api.call("PUT", settings, admin, change, 409).await;
    let history = api
        .get(
            &format!("/audit-events?space_id={personal}&q=system.settings.changed"),
            admin,
        )
        .await;
    assert_eq!(history["total"], 1);
    let detail = &history["items"][0]["detail"];
    assert_eq!(detail["before"]["identity_retention_days"], 7);
    assert_eq!(detail["after"], saved);

    // 502 expired per table, one within the grace period and one still valid.
    // The 0003 fixture also contributed one already-expired verification token.
    for insert in [
        "INSERT INTO verification_tokens(email,purpose,digest,expires_at)
            SELECT label || '@example.test','reset',label,expiry FROM samples",
        "INSERT INTO sessions(user_id,digest,expires_at)
            SELECT $1,label,expiry FROM samples",
        "INSERT INTO oauth_states(instance_id,digest,client_version,browser_digest,encrypted_verifier,expires_at)
            SELECT $2,label,1,label,label,expiry FROM samples"
    ] {
        let sql=format!(
            "WITH samples AS (
                SELECT 'retention-' || n AS label,
                    CASE n WHEN 503 THEN now()-interval '47 hours'
                           WHEN 504 THEN now()+interval '1 hour'
                           ELSE now()-interval '49 hours' END AS expiry
                FROM generate_series(1,504) n
                WHERE $1::uuid IS NOT NULL AND $2::uuid IS NOT NULL
            ) {insert}"
        );
        sqlx::query(&sql).bind(owner_id).bind(instance).execute(db).await.unwrap();
    }
    // Starting new logins must not bypass the configured grace period or batch cap.
    api.send("/auth/login", "", login.clone(), 200).await;
    api.send(&format!("/auth/oauth/{instance}/login"), "", json!({}), 200)
        .await;
    let protected = "SELECT jsonb_build_array(
        (SELECT count(*) FROM users), (SELECT count(*) FROM invitations),
        (SELECT count(*) FROM audit_events), (SELECT count(*) FROM review_snapshots),
        (SELECT count(*) FROM outbox_events), (SELECT count(*) FROM repositories),
        (SELECT count(*) FROM exceptions), (SELECT count(*) FROM review_runs),
        (SELECT count(*) FROM oauth_clients))";
    let baseline: Value = sqlx::query_scalar(protected).fetch_one(db).await.unwrap();
    let mut refresh = db.begin().await.unwrap();
    sqlx::query(
        "UPDATE verification_tokens SET expires_at=now()+interval '10 minutes'
         WHERE digest='before-upgrade'",
    )
    .execute(&mut *refresh)
    .await
    .unwrap();
    assert_eq!(
        foundation::purge_expired_identity_data(&api.app)
            .await
            .unwrap(),
        1500
    );
    assert_eq!(
        foundation::purge_expired_identity_data(&api.app)
            .await
            .unwrap(),
        6
    );
    refresh.commit().await.unwrap();
    assert_eq!(
        foundation::purge_expired_identity_data(&api.app)
            .await
            .unwrap(),
        0
    );
    assert!(sqlx::query_scalar::<_,bool>(
        "SELECT EXISTS (SELECT FROM verification_tokens WHERE digest='before-upgrade' AND expires_at>now())"
    ).fetch_one(db).await.unwrap());
    for table in ["verification_tokens", "sessions", "oauth_states"] {
        let remaining: Vec<String> = sqlx::query_scalar(&format!(
            "SELECT digest FROM {table} WHERE digest LIKE 'retention-%' ORDER BY digest"
        ))
        .fetch_all(db)
        .await
        .unwrap();
        assert_eq!(remaining, ["retention-503", "retention-504"]);
    }
    assert_eq!(
        sqlx::query_scalar::<_, Value>(protected)
            .fetch_one(db)
            .await
            .unwrap(),
        baseline
    );
    assert_eq!(uid(&api.get("/me", admin).await["id"]), owner_id);
}

async fn jobs(app: &App, sid: Uuid, other: Uuid, rid: Uuid) {
    let mut tx = app.db.begin().await.unwrap();
    let id = enqueue(&mut tx, sid, rid, "events", "delivery", json!({"v":1}))
        .await
        .unwrap();
    assert_eq!(
        enqueue(&mut tx, sid, rid, "events", "delivery", json!({"v":2}))
            .await
            .unwrap(),
        id
    );
    assert!(
        enqueue(&mut tx, other, rid, "events", "delivery", json!({}))
            .await
            .is_err()
    );
    let mut job:Job=sqlx::query_as("UPDATE outbox_events SET status='running',attempt=1,lease_until=now()+interval '1 minute' WHERE id=$1 RETURNING *").bind(id).fetch_one(&mut *tx).await.unwrap();
    assert_eq!(job.payload["v"], 1);
    fence(&mut tx, &job).await.unwrap();
    job.attempt = 0;
    assert!(fence(&mut tx, &job).await.is_err());
    job.attempt = 1;
    sqlx::query("UPDATE outbox_events SET lease_until=now() WHERE id=$1")
        .bind(id)
        .execute(&mut *tx)
        .await
        .unwrap();
    assert!(fence(&mut tx, &job).await.is_err());
    tx.commit().await.unwrap();
    // The attempt is still current when fence starts, but expires during lock contention.
    sqlx::query("UPDATE outbox_events SET lease_until=clock_timestamp()+interval '300 milliseconds' WHERE id=$1").bind(id).execute(&app.db).await.unwrap();
    let mut blocker = app.db.begin().await.unwrap();
    sqlx::query("SELECT id FROM outbox_events WHERE id=$1 FOR UPDATE")
        .bind(id)
        .fetch_one(&mut *blocker)
        .await
        .unwrap();
    let mut publisher = app.db.begin().await.unwrap();
    let release = async move {
        tokio::time::sleep(Duration::from_millis(450)).await;
        blocker.commit().await.unwrap();
    };
    let (result, ()) = tokio::join!(fence(&mut publisher, &job), release);
    assert!(result.is_err());
}
async fn oauth(api: &Api, a: &str, b: &str, id: Uuid, password: &str) {
    let config = json!({"client_id":"local","client_secret":password});
    let endpoint = format!("/git-instances/{id}/oauth");
    api.call("PUT", &endpoint, b, config.clone(), 403).await;
    api.call("PUT", &endpoint, a, config, 200).await;
    let cipher: String =
        sqlx::query_scalar("SELECT encrypted_secret FROM oauth_clients WHERE instance_id=$1")
            .bind(id)
            .fetch_one(&api.app.db)
            .await
            .unwrap();
    assert!(!cipher.contains(password));
    assert!(api.app.open(&cipher).unwrap() == password);
    assert!(api.app.open(&format!("{cipher}ff")).is_err());
    assert!(api.app.open("v1.00").is_err());
    let mut oauth_cookie = String::new();
    for (mode, status) in [("login", 403), ("bind", 303), ("login", 303)] {
        let (start, cookie) = api
            .call(
                "POST",
                &format!("/auth/oauth/{id}/{mode}"),
                if mode == "bind" { b } else { "" },
                json!({}),
                200,
            )
            .await;
        let url = url::Url::parse(start["authorization_url"].as_str().unwrap()).unwrap();
        let q = url.query_pairs().collect::<HashMap<_, _>>();
        assert_eq!(q["code_challenge_method"], "S256");
        let cb = format!("/auth/oauth/{id}/callback?code=local&state={}", q["state"]);
        api.call("GET", &cb, "", json!({}), 403).await;
        let jar = if mode == "bind" {
            format!("{cookie}; {b}")
        } else {
            cookie
        };
        let (_, s) = api.call("GET", &cb, &jar, json!({}), status).await;
        api.call("GET", &cb, &jar, json!({}), 403).await;
        if mode == "login" && status == 303 {
            assert_eq!(api.get("/me", &s).await["email"], "developer@example.test");
            oauth_cookie = s;
        }
    }
    assert_eq!(
        api.get("/me/identities", b).await["items"][0]["external_id"],
        "777"
    );
    // A second instance returns the same external number. It cannot log the first user in.
    let id2:Uuid=sqlx::query_scalar("INSERT INTO git_instances(space_id,owner_id,provider,base_url,actor_id,token_cipher,api_version,capabilities) SELECT space_id,owner_id,provider,$2,actor_id,token_cipher,api_version,capabilities FROM git_instances WHERE id=$1 RETURNING id")
        .bind(id).bind(mock_git().await).fetch_one(&api.app.db).await.unwrap();
    api.call(
        "PUT",
        &format!("/git-instances/{id2}/oauth"),
        a,
        json!({"client_id":"second","client_secret":password}),
        200,
    )
    .await;
    let (data, cookie) = api
        .call(
            "POST",
            &format!("/auth/oauth/{id2}/login"),
            "",
            json!({}),
            200,
        )
        .await;
    let url = url::Url::parse(data["authorization_url"].as_str().unwrap()).unwrap();
    let state = url.query_pairs().find(|pair| pair.0 == "state").unwrap().1;
    api.call(
        "GET",
        &format!("/auth/oauth/{id}/callback?code=sample&state={state}"),
        &cookie,
        json!({}),
        403,
    )
    .await;
    api.call(
        "GET",
        &format!("/auth/oauth/{id2}/callback?code=sample&state={state}"),
        &cookie,
        json!({}),
        403,
    )
    .await;
    // Inspect both browser URLs without navigating to a host outside this test.
    sqlx::query("UPDATE git_instances SET base_url='http://gitea:3000' WHERE id=$1")
        .bind(id2)
        .execute(&api.app.db)
        .await
        .unwrap();
    for (mode, jar) in [("login", ""), ("bind", b)] {
        let start = api
            .send(&format!("/auth/oauth/{id2}/{mode}"), jar, json!({}), 200)
            .await;
        let url = url::Url::parse(start["authorization_url"].as_str().unwrap()).unwrap();
        assert_eq!(url.origin().ascii_serialization(), "http://127.0.0.1:23123");
        assert_eq!(url.path(), "/login/oauth/authorize");
        let query = url.query_pairs().collect::<HashMap<_, _>>();
        assert_eq!(
            query["redirect_uri"],
            format!("http://127.0.0.1/api/v1/auth/oauth/{id2}/callback")
        );
        assert_eq!(query["code_challenge_method"], "S256");
        assert!(!query["state"].is_empty());
    }
    api.call("DELETE", &format!("/me/identities/{id}"), b, json!({}), 200)
        .await;
    api.call("GET", "/me", &oauth_cookie, json!({}), 401).await;
    provider_oauth(api, a, b, id, password).await;
}

// Each issuer returns the same ID. No issuer can log in using another instance's binding.
async fn provider_oauth(api: &Api, admin: &str, member: &str, source: Uuid, secret: &str) {
    for provider in ["forgejo", "github", "gogs", "generic"] {
        let pkce = provider == "forgejo";
        let (sender, mut challenges) = mpsc::channel(2);
        let (unexpected, mut redirects) = mpsc::channel(1);
        let server = Router::new()
            .route(
                "/redirect-target",
                axum::routing::any(move || async move {
                    unexpected.send(()).await.unwrap();
                    Json(json!({}))
                }),
            )
            .route(
                "/login/oauth/access_token",
                post(
                    move |headers: axum::http::HeaderMap,
                          Form(form): Form<HashMap<String, String>>| {
                        let sender = sender.clone();
                        async move {
                            assert_eq!(headers[header::ACCEPT], "application/json");
                            assert_eq!(headers[header::USER_AGENT], "ReviewHub");
                            assert_eq!(form["client_id"], provider);
                            assert!(!form["client_secret"].is_empty());
                            match form["code"].as_str() {
                                "redirect" => {
                                    return Redirect::temporary("/redirect-target").into_response();
                                }
                                "denied" => {
                                    return Json(json!({"error":"access_denied"})).into_response();
                                }
                                "contract" => (),
                                _ => panic!("unexpected fixture code"),
                            }
                            assert_eq!(form.contains_key("code_verifier"), pkce);
                            let challenge = form.get("code_verifier").map(|value| {
                                base64::engine::general_purpose::URL_SAFE_NO_PAD
                                    .encode(Sha256::digest(value.as_bytes()))
                            });
                            sender.send(challenge).await.unwrap();
                            Json(json!({"access_token":"fixture","token_type":"bearer"}))
                                .into_response()
                        }
                    },
                ),
            )
            .route(
                if pkce { "/api/v1/user" } else { "/api/v3/user" },
                get(|headers: axum::http::HeaderMap| async move {
                    assert_eq!(headers[header::AUTHORIZATION], "Bearer fixture");
                    assert_eq!(headers[header::USER_AGENT], "ReviewHub");
                    Json(json!({"id":777}))
                }),
            );
        let base = serve(server).await;
        let id: Uuid = sqlx::query_scalar(
            "INSERT INTO git_instances(space_id,owner_id,provider,base_url,actor_id,token_cipher,api_version,capabilities)
             SELECT space_id,owner_id,$2,$3,actor_id,token_cipher,api_version,capabilities FROM git_instances WHERE id=$1 RETURNING id"
        ).bind(source).bind(provider).bind(&base).fetch_one(&api.app.db).await.unwrap();
        let config = json!({"client_id":provider,"client_secret":secret});
        let allowed = matches!(provider, "github" | "forgejo");
        let path = format!("/git-instances/{id}/oauth");
        api.call("PUT", &path, member, config.clone(), 403).await;
        api.call("PUT", &path, admin, config, if allowed { 200 } else { 403 })
            .await;
        if !allowed {
            // Even stale credentials cannot enable an unsupported provider.
            sqlx::query("INSERT INTO oauth_clients(instance_id,space_id,client_id,encrypted_secret) SELECT id,space_id,provider,token_cipher FROM git_instances WHERE id=$1")
                .bind(id).execute(&api.app.db).await.unwrap();
            api.send(&format!("/auth/oauth/{id}/login"), "", json!({}), 403)
                .await;
            api.send(&format!("/auth/oauth/{id}/bind"), member, json!({}), 403)
                .await;
            assert!(
                !api.get("/me/identities", member).await["items"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|row| row["instance_id"] == id.to_string())
            );
            continue;
        }
        for (mode, code, status) in [
            ("login", "redirect", 503),
            ("login", "denied", 503),
            ("login", "contract", 403),
            ("bind", "contract", 303),
            ("login", "contract", 303),
        ] {
            let jar = if mode == "bind" { member } else { "" };
            let (data, cookie) = api
                .call(
                    "POST",
                    &format!("/auth/oauth/{id}/{mode}"),
                    jar,
                    json!({}),
                    200,
                )
                .await;
            let url = url::Url::parse(data["authorization_url"].as_str().unwrap()).unwrap();
            assert_eq!(url.origin().ascii_serialization(), base);
            assert_eq!(url.path(), "/login/oauth/authorize");
            let query = url.query_pairs().collect::<HashMap<_, _>>();
            assert_eq!(query["scope"], "read:user");
            assert_eq!(
                query
                    .get("code_challenge_method")
                    .map(|method| method.as_ref()),
                pkce.then_some("S256")
            );
            let cb = format!(
                "/auth/oauth/{id}/callback?code={code}&state={}",
                query["state"]
            );
            let jar = format!("{cookie}; {jar}");
            api.call("GET", &cb, &jar, json!({}), status).await;
            assert!(redirects.try_recv().is_err());
            if code == "contract" {
                assert_eq!(
                    challenges.recv().await.unwrap().as_deref(),
                    query
                        .get("code_challenge")
                        .map(|challenge| challenge.as_ref())
                );
            }
            api.call("GET", &cb, &jar, json!({}), 403).await;
        }
    }
}
