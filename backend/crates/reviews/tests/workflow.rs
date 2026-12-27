//! End-to-end contract fixture. Only run through tests/fixtures/reviews/integration.py.
use anyhow::{Result, ensure};
use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Method, Request, StatusCode},
};
use foundation::{App, Job};
use hmac::{Hmac, Mac};
use serde_json::{Value, json};
use sqlx::PgPool;
use std::env;
use tower::ServiceExt;
use uuid::Uuid;

fn loopback(key: &str, prefix: &str) -> Result<String> {
    let v = env::var(key)?;
    ensure!(
        v.starts_with(prefix),
        "only disposable loopback dependencies are allowed"
    );
    Ok(v)
}
struct Fixture {
    app: App,
    api: Router,
    cookie: String,
    hook: Uuid,
    secret: String,
    url: String,
}
impl Fixture {
    async fn git(&self, method: Method, path: &str, v: Value, author: bool) -> Result<Value> {
        let key = if author {
            "REVIEW_TEST_AUTHOR"
        } else {
            "REVIEW_TEST_TOKEN"
        };
        let mut request = self
            .app
            .http
            .request(method, format!("{}/api/v1{}", self.url, path))
            .header("Authorization", format!("token {}", env::var(key)?));
        if !v.is_null() {
            request = request.json(&v)
        }
        let r = request.send().await?;
        ensure!(r.status().is_success(), "git {path}: {}", r.status());
        let b = r.bytes().await?;
        Ok(if b.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&b)?
        })
    }
    async fn req(&self, method: &str, path: &str, v: Value) -> Result<(StatusCode, Value)> {
        let req = Request::builder()
            .method(method)
            .uri(format!("/api/v1{path}"))
            .header("cookie", &self.cookie)
            .header("content-type", "application/json")
            .body(Body::from(v.to_string()))?;
        let r = self.api.clone().oneshot(req).await?;
        let status = r.status();
        let b = to_bytes(r.into_body(), 2_000_000).await?;
        Ok((status, serde_json::from_slice(&b)?))
    }
    async fn call(&self, method: &str, path: &str, v: Value) -> Result<Value> {
        let (status, v) = self.req(method, path, v).await?;
        ensure!(
            status.is_success(),
            "{method} {path} {status} {}",
            v["message"]
        );
        Ok(v)
    }
    async fn get(&self, path: &str) -> Result<Value> {
        self.call("GET", path, Value::Null).await
    }
    async fn post(&self, path: &str, v: Value) -> Result<Value> {
        self.call("POST", path, v).await
    }
    async fn hook(&self, kind: &str, mut v: Value, delivery: &str) -> Result<()> {
        v["repository"] = json!({"id":1});
        let raw = v.to_string();
        let mut mac = Hmac::<sha2::Sha256>::new_from_slice(self.secret.as_bytes())?;
        mac.update(raw.as_bytes());
        let r = self
            .api
            .clone()
            .oneshot(
                Request::post(format!("/hooks/gitea/{}", self.hook))
                    .header(
                        "x-gitea-signature",
                        hex::encode(mac.finalize().into_bytes()),
                    )
                    .header("x-gitea-event", kind)
                    .header("x-gitea-delivery", delivery)
                    .body(Body::from(raw))?,
            )
            .await?;
        ensure!(r.status().is_success(), "hook {kind} {}", r.status());
        Ok(())
    }
    async fn command(&self, id: i64, actor: i64, body: &str) -> Result<()> {
        self.hook("issue_comment",json!({"action":"created","sender":{"id":actor},"issue":{"number":1,"pull_request":{}},"comment":{"id":id,"body":body,"user":{"id":actor}}}),&format!("cmd-{id}")).await
    }
    // Do not inject a signed fixture here. Use the actual remote comment ID
    // to wait for the corresponding verified delivery, not a global count.
    async fn git_command(&self, rid: Uuid, number: i64, actor: &str, body: &str) -> Result<String> {
        let credential = match actor {
            "fixtureauthor" => "REVIEW_TEST_AUTHOR",
            "fixturereviewer" => "REVIEW_TEST_REVIEWER",
            _ => anyhow::bail!("unknown fixture user"),
        };
        let comment: Value = self
            .app
            .http
            .post(format!(
                "{}/api/v1/repos/fixtureowner/reviews/issues/{number}/comments",
                self.url
            ))
            .header("Authorization", format!("token {}", env::var(credential)?))
            .json(&json!({"body":body}))
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        assert_eq!(comment["user"]["login"], actor);
        let id = comment["id"].as_i64().unwrap().to_string();
        for _ in 0..100 {
            let delivery: Option<Uuid> = sqlx::query_scalar(
                "select id from deliveries where repo_id=$1 and external_id=$2
                 and kind='comment' and verified and accepted and job_id is not null",
            )
            .bind(rid)
            .bind(format!("comment:{id}"))
            .fetch_optional(&self.app.db)
            .await?;
            if let Some(delivery) = delivery {
                let event = forge::event(&self.app, rid, delivery).await?;
                assert_eq!(event.number, Some(number));
                assert_eq!(event.comment_id.as_ref(), Some(&id));
                assert_eq!(event.actor_id, comment["user"]["id"].to_string());
                assert_eq!(event.body, body);
                self.drain().await?;
                return Ok(id);
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
        anyhow::bail!("missing verified Gitea callback for PR {number} comment {id}")
    }
    async fn wait_event(&self, kind: &str, count: i64) -> Result<()> {
        for _ in 0..100 {
            let seen: i64 = sqlx::query_scalar(
                "select count(*) from deliveries where verified and accepted and kind=$1",
            )
            .bind(kind)
            .fetch_one(&self.app.db)
            .await?;
            if seen >= count {
                return Ok(());
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
        let seen: Vec<(String, Option<String>)> =
            sqlx::query_as("select kind,reason from deliveries order by created_at")
                .fetch_all(&self.app.db)
                .await?;
        anyhow::bail!("missing Gitea callback {kind}: {seen:?}")
    }
    async fn claim(&self) -> Result<Option<Job>> {
        Ok(sqlx::query_as("update outbox_events set status='running',attempt=attempt+1,updated_at=now(),lease_until=now()+interval '120 seconds' where id=(select id from outbox_events where status='pending' order by created_at,id limit 1 for update skip locked) returning *").fetch_optional(&self.app.db).await?)
    }
    async fn drain(&self) -> Result<()> {
        for _ in 0..250 {
            let Some(j) = self.claim().await? else {
                return Ok(());
            };
            if let Err(err) = reviews::process(&self.app, &j).await {
                let h: Option<String> =
                    sqlx::query_scalar("select head from review_snapshots where current limit 1")
                        .fetch_optional(&self.app.db)
                        .await?;
                if let Some(h) = h {
                    let path = format!("/repos/fixtureowner/reviews/commits/{h}/statuses");
                    let st = self.git(Method::GET, &path, Value::Null, false).await?;
                    eprintln!(
                        "Gitea status evidence state={} status={} context={}",
                        st[0]["state"], st[0]["status"], st[0]["context"]
                    );
                }
                return Err(err);
            }
            sqlx::query("update outbox_events set status='done' where id=$1")
                .bind(j.id)
                .execute(&self.app.db)
                .await?;
        }
        anyhow::bail!("unexpected job loop")
    }
}

async fn observer_cannot_change_policy(f: &Fixture, observer: Uuid, owner: Uuid) -> Result<()> {
    // The same authenticated account owns the first space but is only an
    // observer in this independent team and repository.
    let db = &f.app.db;
    let sid: Uuid = sqlx::query_scalar(
        "insert into spaces(name,kind,owner_id) values('Other team','team',$1) returning id",
    )
    .bind(owner)
    .fetch_one(db)
    .await?;
    sqlx::query(
        "insert into memberships(space_id,user_id,role) values($1,$2,'owner'),($1,$3,'observer')",
    )
    .bind(sid)
    .bind(owner)
    .bind(observer)
    .execute(db)
    .await?;
    let iid: Uuid = sqlx::query_scalar(
        "insert into git_instances(space_id,owner_id,provider,base_url,actor_id,token_cipher,api_version,capabilities)
         values($1,$2,'gitea',$3,'2',$4,'1.25.3','{}') returning id"
    ).bind(sid).bind(owner).bind(&f.url).bind(f.app.seal(&env::var("REVIEW_TEST_AUTHOR")?)?).fetch_one(db).await?;
    let rid: Uuid = sqlx::query_scalar(
        "insert into repositories(space_id,instance_id,external_id,path,default_branch,owner_id,mode,status)
         values($1,$2,'1','fixtureowner/reviews','main',$3,'team','active') returning id"
    ).bind(sid).bind(iid).bind(owner).fetch_one(db).await?;
    sqlx::query(
        "insert into repo_members(space_id,repo_id,user_id,role)
         values($1,$2,$3,'owner'),($1,$2,$4,'observer')",
    )
    .bind(sid)
    .bind(rid)
    .bind(owner)
    .bind(observer)
    .execute(db)
    .await?;
    let path = format!("/repos/{rid}/policies");
    let before = f.get(&path).await?;
    let mut update = before.clone();
    update["config"]["commit_mode"] = json!("latest");
    let (status, _) = f.req("PUT", &path, update).await?;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(f.get(&path).await?, before);
    assert_eq!(f.get(&format!("{path}/history")).await?["total"], 0);
    println!("A03 observer GET allowed, PUT 403, policy and history unchanged");
    Ok(())
}

async fn dashboard_metrics(
    f: &Fixture,
    sid: Uuid,
    rid: Uuid,
    dest: Uuid,
    runs: &Value,
) -> Result<()> {
    let path = format!("/dashboard?space_id={sid}&repo_id={rid}");
    let summary = f.get(&path).await?;
    assert_eq!(summary["runs"], 2);
    assert_eq!(summary["queue_samples"], 2);
    assert_eq!(summary["review_samples"], 2);
    assert_eq!(summary["model_calls"], 4);
    assert_eq!(summary["priced_calls"], 4);
    assert_eq!(summary["unmetered_runs"], 0);
    assert_eq!(summary["tokens"], 44);
    assert_eq!(
        summary["model_costs"],
        json!([
            {"currency":"CNY","amount":"0.01002"},
            {"currency":"USD","amount":"0.00250"}
        ])
    );
    let mut queue = 0;
    let mut review = 0;
    let mut model = 0;
    for r in runs["items"].as_array().unwrap() {
        let u = &r["usage"];
        let wait: i64 = sqlx::query_scalar(
            "select floor(extract(epoch from updated_at-created_at)*1000)::bigint
            from outbox_events where kind='reviews' and payload->>'run_id'=$1",
        )
        .bind(r["id"].as_str().unwrap())
        .fetch_one(&f.app.db)
        .await?;
        assert_eq!(u["queue_wait_ms"], wait);
        assert_eq!(u["review_duration_ms"], r["duration_ms"]);
        assert_eq!(u["model_calls"], 2);
        assert_eq!(u["total_tokens"], 22);
        let elapsed = u["review_duration_ms"].as_i64().unwrap();
        let http = u["model_duration_ms"].as_i64().unwrap();
        assert!(elapsed >= http && http >= 20);
        queue += wait;
        review += elapsed;
        model += http;
    }
    assert!(queue > 0);
    assert_eq!(summary["queue_wait_ms"], queue);
    assert_eq!(summary["review_duration_ms"], review);
    assert_eq!(summary["duration_ms"], review);
    assert_eq!(summary["model_duration_ms"], model);
    for empty in [
        format!("/dashboard?space_id={sid}&repo_id={dest}"),
        format!("{path}&from=2999-01-01T00:00:00Z"),
        format!("{path}&to=2000-01-01T00:00:00Z"),
    ] {
        let zero = f.get(&empty).await?;
        assert_eq!(zero["runs"], 0);
        assert_eq!(zero["model_costs"], json!([]));
        assert_eq!(zero["model_calls"], 0);
        for field in ["queue_wait_ms", "review_duration_ms", "model_duration_ms"] {
            assert_eq!(zero.get(field), Some(&Value::Null));
        }
    }
    let old = &runs["items"][0];
    let id = old["id"].as_str().unwrap().parse::<Uuid>()?;
    sqlx::query("update review_runs set usage='{\"total_tokens\":11,\"attempts\":1}' where id=$1")
        .bind(id)
        .execute(&f.app.db)
        .await?;
    let mixed = f.get(&path).await?;
    assert_eq!(mixed["unmetered_runs"], 1);
    assert_eq!(mixed["review_duration_ms"], review);
    assert_eq!(mixed["queue_samples"], 1);
    assert_eq!(mixed["model_calls"], 2);
    assert_eq!(mixed["priced_calls"], 2);
    assert_eq!(mixed["tokens"], 33);
    sqlx::query("update review_runs set usage=$2 where id=$1")
        .bind(id)
        .bind(&old["usage"])
        .execute(&f.app.db)
        .await?;
    println!(
        "Chapter 12: 2 runs queue={queue}ms review={review}ms model={model}ms, 4 calls including retries, grouped CNY and USD, date and legacy checks OK"
    );
    Ok(())
}

#[tokio::test]
#[ignore = "requires fresh Docker dependencies via tests/fixtures/reviews/integration.py"]
async fn workflow() -> Result<()> {
    ensure!(env::var("APP_PROFILE")? == "demo");
    let url = loopback("REVIEW_TEST_GIT", "http://127.0.0.1:")?;
    let pg = loopback("REVIEW_TEST_PG", "postgres://postgres@127.0.0.1:")?;
    let redis = loopback("REVIEW_TEST_REDIS", "redis://127.0.0.1:")?;
    loopback("MODEL_BASE_URL", "http://127.0.0.1:")?;
    let db = PgPool::connect(&pg).await?;
    sqlx::migrate!("../../migrations").run(&db).await?;
    sqlx::migrate!("../../migrations").run(&db).await?;
    let app = App::new(
        db.clone(),
        redis::Client::open(redis)?,
        reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .build()?,
    )?;
    let password = format!("Rh1!{}", Uuid::new_v4());
    let email = "fixture@example.org";
    foundation::init_admin(&app, email, &password).await?;
    let api = Router::new()
        .nest("/api/v1", reviews::routes().merge(foundation::routes()))
        .merge(forge::hooks())
        .with_state(app.clone());
    let login = api
        .clone()
        .oneshot(
            Request::post("/api/v1/auth/login")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"email":email,"password":password}).to_string(),
                ))?,
        )
        .await?;
    ensure!(login.status().is_success(), "login failed");
    let cookie = login.headers()["set-cookie"]
        .to_str()?
        .split(';')
        .next()
        .unwrap()
        .to_string();
    let uid: Uuid = sqlx::query_scalar("select id from users where email=$1")
        .bind(email)
        .fetch_one(&db)
        .await?;
    let sid: Uuid = sqlx::query_scalar(
        "insert into spaces(name,kind,owner_id) values('Reviews','team',$1) returning id",
    )
    .bind(uid)
    .fetch_one(&db)
    .await?;
    let applicant: Uuid = sqlx::query_scalar(
        "insert into users(email,verified_at) values('author@example.org',now()) returning id",
    )
    .fetch_one(&db)
    .await?;
    sqlx::query(
        "insert into memberships(space_id,user_id,role) values($1,$2,'owner'),($1,$3,'developer')",
    )
    .bind(sid)
    .bind(uid)
    .bind(applicant)
    .execute(&db)
    .await?;
    let iid:Uuid=sqlx::query_scalar("insert into git_instances(space_id,owner_id,provider,base_url,actor_id,token_cipher,api_version,capabilities) values($1,$2,'gitea',$3,'1',$4,'1.25.3','{}') returning id")
 .bind(sid).bind(uid).bind(&url).bind(app.seal(&env::var("REVIEW_TEST_TOKEN")?)?).fetch_one(&db).await?;
    sqlx::query("insert into auth_identities(instance_id,user_id,external_id) values($1,$2,'2'),($1,$3,'3')").bind(iid).bind(applicant).bind(uid).execute(&db).await?;
    let mut repos = vec![];
    for x in ["1", "2"] {
        let r:Uuid=sqlx::query_scalar("insert into repositories(space_id,instance_id,external_id,path,default_branch,owner_id,mode,status) values($1,$2,$3,'fixtureowner/reviews','main',$4,'team','active') returning id").bind(sid).bind(iid).bind(x).bind(uid).fetch_one(&db).await?;
        sqlx::query("insert into repo_members(space_id,repo_id,user_id,role) values($1,$2,$3,'owner'),($1,$2,$4,'developer')").bind(sid).bind(r).bind(uid).bind(applicant).execute(&db).await?;
        repos.push(r);
    }
    let rid = repos[0];
    let dest = repos[1];
    let secret = Uuid::new_v4().to_string();
    let hook = sqlx::query_scalar(
        "insert into webhooks(space_id,repo_id,secret_cipher) values($1,$2,$3) returning id",
    )
    .bind(sid)
    .bind(rid)
    .bind(app.seal(&secret)?)
    .fetch_one(&db)
    .await?;
    let f = Fixture {
        app,
        api,
        cookie,
        hook,
        secret,
        url,
    };
    let root = format!("/repos/{rid}");
    let default = f.get(&format!("{root}/policies")).await?;
    assert_eq!(default["config"]["bindings"].as_array().unwrap().len(), 6);
    let doc = f
        .post(
            "/documents",
            json!({"space_id":sid,"name":"规范","config":{"text":"fixture"}}),
        )
        .await?;
    let model=f.post("/models",json!({"space_id":sid,"name":"fixture","config":{"model":"fixture","allow_private":true},"api_key":Uuid::new_v4()})).await?;
    assert!(model.get("secret_ref").is_none());
    assert_eq!(
        f.post(
            &format!("/models/{}/test", model["id"].as_str().unwrap()),
            json!({})
        )
        .await?["ok"],
        true
    );
    let agent=f.post("/agents",json!({"space_id":sid,"name":"变更质量","draft":{"model_id":model["id"],"knowledge_ids":[doc["id"]]}})).await?;
    let agent_path = format!("/agents/{}", agent["id"].as_str().unwrap());
    let trial = f
        .post(
            &format!("{agent_path}/test"),
            json!({"sample":"+++ b/fixture.txt"}),
        )
        .await?;
    assert_eq!(trial["decision"], "FAIL");
    assert_eq!(trial["usage"]["model_calls"], 2);
    assert!(trial["usage"]["queue_wait_ms"].is_null());
    let offline = f
        .post(
            "/agents",
            json!({"space_id":sid,"name":"本地清单","draft":{"kind":"license"}}),
        )
        .await?;
    let local = f
        .post(
            &format!("/agents/{}/test", offline["id"].as_str().unwrap()),
            json!({"sample":"[]"}),
        )
        .await?;
    assert_eq!(local["usage"]["model_calls"], 0);
    assert_eq!(local["usage"]["model_costs"], json!([]));
    assert!(local["usage"]["model_duration_ms"].is_null());
    assert_eq!(local["usage"]["review_duration_ms"], local["duration_ms"]);
    let version = f
        .post(&format!("{agent_path}/publish"), json!({"version":1}))
        .await?;
    f.call(
        "PATCH",
        &format!("{agent_path}/draft"),
        json!({"version":2,"draft":{"description":"第二版"}}),
    )
    .await?;
    f.post(&format!("{agent_path}/publish"), json!({"version":3}))
        .await?;
    let rollback = f
        .post(
            &format!("{agent_path}/publish"),
            json!({"version":4,"rollback_id":version["id"]}),
        )
        .await?;
    assert_eq!(rollback["config"], version["config"]);
    assert_eq!(f.get(&format!("{agent_path}/versions")).await?["total"], 3);
    let policy = json!({"bindings":[{"agent_version_id":version["id"],"pr":"required","commit":"hint"}],"approvers":[uid],"exceptions":true});
    f.call(
        "PUT",
        &format!("{root}/policies"),
        json!({"version":0,"config":policy}),
    )
    .await?;
    let copied = f
        .post(
            &format!("/repos/{dest}/policies/copy"),
            json!({"version":0,"source_repo_id":rid}),
        )
        .await?;
    assert_eq!(copied["config"]["approvers"], json!([]));
    assert_eq!(copied["config"]["exceptions"], false);
    let mut revision = copied["config"].clone();
    revision["commit_mode"] = json!("latest");
    f.call(
        "PUT",
        &format!("/repos/{dest}/policies"),
        json!({"version":1,"config":revision}),
    )
    .await?;
    assert_eq!(
        f.get(&format!("{root}/policies")).await?["config"]["commit_mode"],
        "each"
    );
    assert_eq!(f.get(&format!("/repos/{dest}/runs")).await?["total"], 0);
    let source=f.post("/tools",json!({"space_id":sid,"repo_id":rid,"name":"清单","config":{"sha":"a".repeat(40),"kind":"license","entries":[]}})).await?;
    assert_eq!(f.get(&format!("/tools?space_id={sid}")).await?["total"], 1);
    f.post(
        &format!("/tools/{}/disable", source["id"].as_str().unwrap()),
        json!({}),
    )
    .await?;
    assert_eq!(f.get(&format!("{root}/policies")).await?["version"], 1);
    println!("A06 A07 copy, publish, rollback and isolated trial OK");
    let git = "/repos/fixtureowner/reviews";
    f.git(
        Method::POST,
        "/user/repos",
        json!({"name":"reviews","default_branch":"main","auto_init":true}),
        false,
    )
    .await?;
    f.git(
        Method::PUT,
        &format!("{git}/collaborators/fixtureauthor"),
        json!({"permission":"write"}),
        false,
    )
    .await?;
    observer_cannot_change_policy(&f, uid, applicant).await?;
    let base = f
        .git(
            Method::GET,
            &format!("{git}/branches/main"),
            Value::Null,
            false,
        )
        .await?["commit"]["id"]
        .clone();
    let head = f
        .git(
            Method::POST,
            &format!("{git}/contents/fixture.txt"),
            json!({"branch":"main","new_branch":"change","content":"dGVzdAo=","message":"fixture"}),
            true,
        )
        .await?["commit"]["sha"]
        .clone();
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?;
    let port = listener.local_addr()?.port();
    let hooks = forge::hooks().with_state(f.app.clone());
    tokio::spawn(async move { axum::serve(listener, hooks).await.unwrap() });
    f.git(Method::POST,&format!("{git}/hooks"),json!({"type":"gitea","active":true,"events":["pull_request","issue_comment","pull_request_comment"],"config":{"content_type":"json","secret":f.secret,"url":format!("http://host.docker.internal:{port}/hooks/gitea/{}",f.hook)}}),false).await?;
    let pr = f
        .git(
            Method::POST,
            &format!("{git}/pulls"),
            json!({"title":"fixture","head":"change","base":"main"}),
            true,
        )
        .await?;
    assert_eq!(pr["number"], 1);
    f.wait_event("pull", 1).await?;
    println!("Gitea sent real PR callback");
    let payload = json!({"action":"opened","sender":{"id":2},"pull_request":pr});
    for _ in 0..10 {
        f.hook("pull_request", payload.clone(), "pr1").await?
    }
    let mut stale = f.claim().await?.unwrap();
    stale.attempt += 1;
    assert!(reviews::process(&f.app, &stale).await.is_err());
    stale.attempt -= 1;
    reviews::process(&f.app, &stale).await?;
    reviews::process(&f.app, &stale).await?;
    sqlx::query("update outbox_events set status='done' where id=$1")
        .bind(stale.id)
        .execute(&db)
        .await?;
    f.drain().await?;
    let runs = f.get(&format!("{root}/runs")).await?;
    assert_eq!(runs["total"], 2);
    dashboard_metrics(&f, sid, rid, dest, &runs).await?;
    f.get(&format!(
        "/runs/{}",
        runs["items"][0]["id"].as_str().unwrap()
    ))
    .await?;
    let gate = format!("{root}/pulls/1/gate");
    let result = f.get(&gate).await?;
    assert_eq!(result["strict"], false);
    assert_eq!(result["gate"], "BLOCKED");
    let writes = f.get(&format!("{root}/writebacks")).await?;
    let status_path = format!("{git}/commits/{}/statuses", head.as_str().unwrap());
    let statuses = f.git(Method::GET, &status_path, Value::Null, false).await?;
    let states = statuses
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v["status"].as_str().unwrap_or(""))
        .collect::<Vec<_>>();
    assert!(
        states.contains(&"pending") && states.contains(&"failure") && !states.contains(&"success")
    );
    assert_eq!(writes["total"], 2);
    let comments = format!("{git}/issues/1/comments");
    assert_eq!(
        f.git(Method::GET, &comments, Value::Null, false)
            .await?
            .as_array()
            .unwrap()
            .len(),
        1
    );
    println!(
        "A09 A12 A21 A22 signed delivery, Gitea pending, two runs, one comment, blocked locally OK"
    );
    f.git(
        Method::POST,
        &comments,
        json!({"body":"/reviewhub request\n原因：测试\n补救计划：补测"}),
        true,
    )
    .await?;
    f.wait_event("comment", 1).await?;
    f.drain().await?;
    let ex_path = format!("{root}/exceptions");
    let ex = f.get(&ex_path).await?;
    assert_eq!(ex["total"], 1);
    let ex = &ex["items"][0];
    let code = ex["code"].as_i64().unwrap();
    let short = &head.as_str().unwrap()[..8];
    let command = format!("/reviewhub approve EX-{code} {short} 同意跟踪");
    f.command(1111, 2, &command).await?;
    f.drain().await?;
    assert_eq!(f.get(&ex_path).await?["items"][0]["status"], "PENDING");
    let reviewer = env::var("REVIEW_TEST_REVIEWER")?;
    f.app
        .http
        .post(format!("{}/api/v1{}", f.url, comments))
        .header("Authorization", format!("token {reviewer}"))
        .json(&json!({"body":command}))
        .send()
        .await?
        .error_for_status()?;
    f.wait_event("comment", 3).await?;
    f.drain().await?;
    assert_eq!(f.get(&gate).await?["gate"], "APPROVED_EXCEPTION");
    let path = format!("/exceptions/{}/revoke", ex["id"].as_str().unwrap());
    let (a, b) = tokio::join!(
        f.req("POST", &path, json!({"version":2})),
        f.req("POST", &path, json!({"version":2}))
    );
    let mut statuses = [a?.0, b?.0];
    statuses.sort();
    assert_eq!(statuses, [StatusCode::OK, StatusCode::CONFLICT]);
    f.drain().await?;
    assert_eq!(f.get(&gate).await?["gate"], "BLOCKED");
    let conversation = f.git(Method::GET, &comments, Value::Null, false).await?;
    let conversation = conversation.as_array().unwrap();
    assert_eq!(
        conversation.iter().filter(|v| v["user"]["id"] == 1).count(),
        1
    );
    assert_eq!(conversation.len(), 3);
    println!("A15 A16 A21 comment commands, concurrent revoke and retained failure OK");
    f.hook(
        "push",
        json!({"ref":"refs/heads/change","before":base,"after":head,"commits":[]}),
        "push1",
    )
    .await?;
    f.drain().await?;
    assert_eq!(f.get(&format!("{root}/runs")).await?["total"], 3);
    let stats = f.get(&format!("/dashboard?space_id={sid}")).await?;
    assert_eq!(stats["runs"], 3);
    assert_eq!(f.get(&format!("{root}/manual-reviews")).await?["total"], 0);
    assert_eq!(f.get(&format!("/models?space_id={sid}")).await?["total"], 1);

    // A11: the same head targets an independent branch.
    f.git(
        Method::POST,
        &format!("{git}/branches"),
        json!({"old_branch_name":"main","new_branch_name":"release"}),
        false,
    )
    .await?;
    f.git(
        Method::POST,
        &format!("{git}/pulls"),
        json!({"title":"release","head":"change","base":"release"}),
        true,
    )
    .await?;
    f.wait_event("pull", 3).await?;
    f.drain().await?;
    let gate2 = format!("{root}/pulls/2/gate");
    assert_ne!(f.get(&gate2).await?["id"], result["id"]);
    assert_eq!(f.get(&gate2).await?["head"], head);
    async fn grant(f: &Fixture, exceptions: &str, id: i64, short: &str) -> Result<()> {
        f.command(id, 2, "/reviewhub request\n原因：紧急修复\n补救计划：补测")
            .await?;
        f.drain().await?;
        let code = f.get(exceptions).await?["items"][0]["code"]
            .as_i64()
            .unwrap();
        f.command(
            id + 1,
            3,
            &format!("/reviewhub approve EX-{code} {short} 审批测试"),
        )
        .await?;
        f.drain().await?;
        Ok(())
    }
    grant(&f, &ex_path, 1000, short).await?;
    assert_eq!(f.get(&gate).await?["gate"], "APPROVED_EXCEPTION");
    assert_eq!(f.get(&gate2).await?["gate"], "BLOCKED");
    sqlx::query("update exceptions set expires_at=now() where status='APPROVED'")
        .execute(&db)
        .await?;
    assert_eq!(f.get(&gate).await?["gate"], "PENDING");
    reviews::reconcile(&f.app).await?;
    f.drain().await?;
    assert_eq!(f.get(&ex_path).await?["items"][0]["status"], "EXPIRED");
    f.command(
        1100,
        2,
        "/reviewhub request\n原因：测试拒绝\n补救计划：回滚",
    )
    .await?;
    f.drain().await?;
    let reject = f.get(&ex_path).await?["items"][0].clone();
    let reject_path = format!("/exceptions/{}/reject", reject["id"].as_str().unwrap());
    f.post(
        &reject_path,
        json!({"version":1,"head":head,"opinion":"材料不足"}),
    )
    .await?;
    f.drain().await?;
    assert_eq!(f.get(&ex_path).await?["items"][0]["status"], "REJECTED");
    grant(&f, &ex_path, 1002, short).await?;
    let new_base = f
        .git(
            Method::POST,
            &format!("{git}/contents/base.txt"),
            json!({"branch":"main","message":"target moved","content":"YQo="}),
            false,
        )
        .await?["commit"]["sha"]
        .clone();
    f.hook(
        "push",
        json!({"ref":"refs/heads/main","before":base,"after":new_base}),
        "base-push",
    )
    .await?;
    f.drain().await?;
    let old_code = f.get(&ex_path).await?["items"][0]["code"].as_i64().unwrap();
    f.command(
        1004,
        3,
        &format!("/reviewhub approve EX-{old_code} {short} 过期审批"),
    )
    .await?;
    f.drain().await?;
    let next = f.get(&gate).await?;
    assert_eq!(next["base"], new_base);
    assert_eq!(next["gate"], "BLOCKED");
    assert_eq!(f.get(&ex_path).await?["items"][0]["status"], "EXPIRED");
    assert_ne!(next["id"], result["id"]);
    println!("A10 A11 A16 A17 independent same-head PR, TTL and target invalidation OK");
    // Retry the current report, then leave a task behind for the old epoch.
    let run: Uuid = sqlx::query_scalar("select id from review_runs where snapshot_id=$1 limit 1")
        .bind(next["id"].as_str().unwrap().parse::<Uuid>()?)
        .fetch_one(&db)
        .await?;
    f.post(&format!("/runs/{run}/retry"), json!({})).await?;
    for kind in ["events", "writebacks"] {
        let job = f.claim().await?.unwrap();
        assert_eq!(job.kind, kind);
        reviews::process(&f.app, &job).await?;
        sqlx::query("update outbox_events set status='done' where id=$1")
            .bind(job.id)
            .execute(&db)
            .await?;
    }
    let delayed = f.claim().await?.unwrap();
    assert_eq!(delayed.kind, "reviews");
    let stale_run = delayed.payload["run_id"].as_str().unwrap();
    f.post(&format!("/runs/{stale_run}/retry"), json!({}))
        .await?;
    f.drain().await?;
    let latest = f.get(&gate).await?;
    reviews::process(&f.app, &delayed).await?;
    assert_eq!(
        f.get(&format!("/runs/{stale_run}")).await?["status"],
        "SUPERSEDED"
    );
    assert_eq!(f.get(&gate).await?["id"], latest["id"]);
    assert_ne!(f.get(&gate).await?["id"], next["id"]);
    assert_eq!(
        f.req("POST", &format!("/runs/{run}/retry"), json!({}))
            .await?
            .0,
        StatusCode::CONFLICT
    );
    let invalid=f.post("/models",json!({"space_id":sid,"name":"invalid","config":{"model":"invalid","allow_private":true}})).await?;
    f.call(
        "PATCH",
        &format!("{agent_path}/draft"),
        json!({"version":5,"draft":{"model_id":invalid["id"]}}),
    )
    .await?;
    let invalid_test = f
        .post(
            &format!("{agent_path}/test"),
            json!({"sample":"fixture.txt"}),
        )
        .await?;
    assert_eq!(invalid_test["decision"], "ERROR");
    assert_eq!(invalid_test["usage"]["model_calls"], 2);
    assert_eq!(invalid_test["usage"]["model_costs"], json!([]));
    assert!(invalid_test["summary"].as_str().unwrap().contains("两次"));
    let manual =
        json!({"bindings":[{"agent_version_id":version["id"],"pr":"manual"}],"approvers":[uid]});
    f.call(
        "PUT",
        &format!("{root}/policies"),
        json!({"version":1,"config":manual}),
    )
    .await?;
    f.drain().await?;
    let manual_path = format!("{root}/manual-reviews");
    let m = f.get(&manual_path).await?;
    assert_eq!(m["total"], 2);
    let item = m["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["number"] == 1)
        .unwrap();
    let id = item["id"].as_str().unwrap();
    f.post(
        &format!("/manual-reviews/{id}/decide"),
        json!({"decision":"approve","version":1,"opinion":"已复核"}),
    )
    .await?;
    f.drain().await?;
    assert_eq!(f.get(&gate).await?["gate"], "ALLOWED");
    assert_eq!(f.get(&gate2).await?["gate"], "REVIEW");
    println!("A19 invalid response twice, immutable retry, manual review OK");
    // A19: simulate a busy remote write lease, then retry the same marker.
    let current = f.get(&gate2).await?;
    let item = m["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["number"] == 2)
        .unwrap();
    f.post(
        &format!("/manual-reviews/{}/decide", item["id"].as_str().unwrap()),
        json!({"decision":"reject","version":1,"opinion":"拒绝"}),
    )
    .await?;
    let busy = Uuid::new_v4();
    let marker: String = sqlx::query_scalar(
        "select marker from writebacks where snapshot_id=$1 and status='PENDING'",
    )
    .bind(current["id"].as_str().unwrap().parse::<Uuid>()?)
    .fetch_one(&db)
    .await?;
    sqlx::query("insert into forge_leases(space_id,repo_id,action,holder,expires_at) values($1,$2,$3,$4,now()+interval '1 minute')").bind(sid).bind(rid).bind(format!("comment:Some(2):{marker}")).bind(busy).execute(&db).await?;
    let failed = f.claim().await?.unwrap();
    assert!(reviews::process(&f.app, &failed).await.is_err());
    assert_eq!(f.get(&gate2).await?["gate"], "ERROR");
    sqlx::query("delete from forge_leases where holder=$1")
        .bind(busy)
        .execute(&db)
        .await?;
    let wid = failed.payload["writeback_id"].as_str().unwrap();
    f.post(&format!("/writebacks/{wid}/retry"), json!({}))
        .await?;
    f.drain().await?;
    assert_eq!(f.get(&gate2).await?["gate"], "BLOCKED");
    let attempts: i64 =
        sqlx::query_scalar("select count(*) from writeback_attempts where writeback_id=$1")
            .bind(wid.parse::<Uuid>()?)
            .fetch_one(&db)
            .await?;
    assert_eq!(attempts, 2);
    println!("A19 writeback failure and manual retry OK");
    // Each report is anchored to real commits even if a signed Push omits them.
    let mut tip = Value::Null;
    for i in 0..25 {
        let data = if i == 0 {
            json!({"branch":"main","new_branch":"bulk","message":"first","content":"YQo="})
        } else {
            json!({"branch":"bulk","message":"next","content":"YQo="})
        };
        tip = f
            .git(
                Method::POST,
                &format!("{git}/contents/test{i}.txt"),
                data,
                false,
            )
            .await?["commit"]["sha"]
            .clone();
    }
    for (i, mode, expect, covered) in [(2, "each", 25, 25), (3, "push", 1, 25), (4, "latest", 1, 1)]
    {
        let cfg = json!({"commit_mode":mode,"bindings":[{"agent_version_id":version["id"],"commit":"hint","pr":"required"}],"exceptions":true,"approvers":[uid]});
        f.call(
            "PUT",
            &format!("{root}/policies"),
            json!({"version":i,"config":cfg}),
        )
        .await?;
        f.drain().await?;
        f.hook(
            "push",
            json!({"ref":"refs/heads/bulk","before":new_base,"after":tip,"commits":[{"id":tip}]}),
            &format!("bulk{i}"),
        )
        .await?;
        let (first, second) = tokio::join!(f.claim(), f.claim());
        let claimed: Vec<_> = [first?, second?].into_iter().flatten().collect();
        assert_eq!(claimed.len(), 1);
        let push = claimed.into_iter().next().unwrap();
        reviews::process(&f.app, &push).await?;
        sqlx::query("update outbox_events set status='done' where id=$1")
            .bind(push.id)
            .execute(&db)
            .await?;
        let (count,scope):(i64,i64)=sqlx::query_as("select count(*),sum(cardinality(commits)) from review_snapshots where source='bulk' and policy_version=$1").bind(i+1_i64).fetch_one(&db).await?;
        assert_eq!((count, scope), (expect, covered));
        f.drain().await?;
    }
    println!("A08 real graph 25 commits, each/push/latest = 25/1/1 OK");
    // A15: follow a single exception through two real comments and the
    // author's native merge. The approver takes the code from the bot reply.
    let blocked = f.get(&gate).await?;
    assert_eq!(blocked["gate"], "BLOCKED");
    let request_comment = f
        .git_command(
            rid,
            1,
            "fixtureauthor",
            "/reviewhub request\n原因：合并测试\n补救计划：关联测试单 DEV-15",
        )
        .await?;
    let pending = f.get(&ex_path).await?["items"][0].clone();
    assert_eq!(pending["status"], "PENDING");
    assert_eq!(pending["number"], 1);
    assert_eq!(pending["snapshot_id"], blocked["id"]);
    assert_eq!(pending["head"], head);
    assert_eq!(pending["base"], new_base);
    assert_eq!(pending["applicant_id"], json!(applicant));
    assert_eq!(pending["events"][0]["comment_id"], request_comment);
    let thread = f.git(Method::GET, &comments, Value::Null, false).await?;
    let reply = thread
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["user"]["id"] == 1)
        .unwrap()["body"]
        .as_str()
        .unwrap();
    let command = reply
        .split('`')
        .find(|s| s.starts_with("/reviewhub approve EX-"))
        .unwrap();
    assert_eq!(
        command,
        format!(
            "/reviewhub approve EX-{} {} 意见",
            pending["code"],
            head.as_str().unwrap()
        )
    );
    let approval = command.replace("意见", "同意跟踪 DEV-15");
    let approval_comment = f.git_command(rid, 1, "fixturereviewer", &approval).await?;
    let approved = f.get(&ex_path).await?["items"][0].clone();
    assert_eq!(approved["id"], pending["id"]);
    assert_eq!(approved["status"], "APPROVED");
    assert_eq!(approved["approver_id"], json!(uid));
    assert_eq!(approved["events"][1]["comment_id"], approval_comment);
    assert_eq!(f.get(&gate).await?["gate"], "APPROVED_EXCEPTION");
    // Use the test author's own Gitea credential outside ReviewHub for the native merge.
    f.git(
        Method::POST,
        &format!("{git}/pulls/1/merge"),
        json!({"Do":"merge","head_commit_id":head}),
        true,
    )
    .await?;
    f.wait_event("merged", 1).await?;
    f.drain().await?;
    assert_eq!(f.get(&gate).await?["gate"], "MERGED");
    assert_eq!(f.get(&ex_path).await?["items"][0]["status"], "USED");
    let merged = f
        .git(Method::GET, &format!("{git}/pulls/1"), Value::Null, false)
        .await?;
    assert_eq!(merged["merged"], true);
    let used = f.get(&ex_path).await?["items"][0].clone();
    assert_eq!(used["id"], approved["id"]);
    assert_eq!(used["failures"], pending["failures"]);
    assert!(!used["failures"].as_array().unwrap().is_empty());
    for run in used["failures"].as_array().unwrap() {
        let original = f.get(&format!("/runs/{}", run.as_str().unwrap())).await?;
        assert_eq!(original["decision"], "FAIL");
        assert_eq!(original["snapshot_id"], blocked["id"]);
    }
    assert_eq!(
        used["events"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["status"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["PENDING", "APPROVED", "USED"]
    );
    // New remote IDs bypass delivery deduplication. Neither the merged PR
    // nor another open PR sharing the head may consume this approval again.
    for n in [1, 2] {
        let replay = f.git_command(rid, n, "fixturereviewer", &approval).await?;
        assert_ne!(replay, approval_comment);
    }
    let approve_path = format!("/exceptions/{}/approve", used["id"].as_str().unwrap());
    let retry = json!({"version":used["version"],"head":head,"opinion":"重复审批"});
    assert_eq!(
        f.req("POST", &approve_path, retry).await?.0,
        StatusCode::CONFLICT
    );
    assert_eq!(f.get(&ex_path).await?["items"][0], used);
    assert_eq!(f.get(&gate).await?["gate"], "MERGED");
    assert_eq!(f.get(&gate2).await?["gate"], "BLOCKED");
    println!(
        "A15 PR #1 comments {request_comment}/{approval_comment}, EX-{} APPROVED, native MERGED, USED once, replay denied on PRs #1/#2 and API 409",
        used["code"]
    );
    sqlx::query("update repositories set mode='personal' where id=$1")
        .bind(rid)
        .execute(&db)
        .await?;
    sqlx::query("update auth_identities set external_id='1' where instance_id=$1 and user_id=$2")
        .bind(iid)
        .bind(uid)
        .execute(&db)
        .await?;
    f.git(
        Method::POST,
        &format!("{git}/contents/personal.txt"),
        json!({"branch":"main","new_branch":"own","message":"owner","content":"YQo="}),
        false,
    )
    .await?;
    let own = f
        .git(
            Method::POST,
            &format!("{git}/pulls"),
            json!({"title":"owner","head":"own","base":"main"}),
            false,
        )
        .await?;
    f.wait_event("pull", 4).await?;
    let own_number = own["number"].as_i64().unwrap();
    f.hook(
        "pull_request",
        json!({"action":"opened","pull_request":own}),
        "own-pr",
    )
    .await?;
    f.hook(
        "pull_request",
        json!({"action":"edited","pull_request":{"number":2}}),
        "other-pr",
    )
    .await?;
    f.drain().await?;
    let own_gate = f.get(&format!("{root}/pulls/{own_number}/gate")).await?;
    let can = forge::native_merge(&f.app, rid, "1").await?;
    let permission = f
        .git(
            Method::GET,
            &format!("{git}/collaborators/fixtureowner/permission"),
            Value::Null,
            false,
        )
        .await?;
    let mine = foundation::require_repo(&f.app, uid, rid, "merge")
        .await
        .is_ok();
    println!(
        "A18 native gate available={can} local={mine} owner_permission={} pr_author={}",
        permission["permission"], own_gate["author_id"]
    );
    assert_eq!(own_gate["gate"], "PERSONAL_OVERRIDE");
    assert_eq!(own_gate["strict"], false);
    assert_eq!(f.get(&gate2).await?["gate"], "BLOCKED");
    println!("A18 bound native owner override and nonowner rejection OK");
    // A19: even an eligible personal owner cannot override incomplete checks.
    // Bind the slow gateway only to this branch and keep PR #2 unchanged.
    let delayed_model = f.post("/models", json!({
        "space_id":sid, "name":"slow", "config":{"model":"delayed-pass","allow_private":true}
    })).await?;
    let slow_agent = f
        .post(
            "/agents",
            json!({
                "space_id":sid, "name":"HTTP timeout",
                "draft":{"model_id":delayed_model["id"], "timeout_seconds":1}
            }),
        )
        .await?;
    let publish = format!("/agents/{}/publish", slow_agent["id"].as_str().unwrap());
    let slow = f
        .post(&publish, json!({"version":slow_agent["version"]}))
        .await?;
    let policies = format!("{root}/policies");
    let mut update = f.get(&policies).await?;
    update["config"]["branches"] = json!([{
        "source":"own", "target":"main", "priority":1,
        "bindings":[{"agent_version_id":slow["id"],"pr":"required"}]
    }]);
    f.call("PUT", &policies, update).await?;
    f.drain().await?;
    let own_gate_path = format!("{root}/pulls/{own_number}/gate");
    let timeout_gate = f.get(&own_gate_path).await?;
    assert_ne!(timeout_gate["id"], own_gate["id"]);
    assert_eq!(timeout_gate["gate"], "ERROR");
    let timeout_run: Uuid = sqlx::query_scalar(
        "select id from review_runs where snapshot_id=$1 and agent_version_id=$2",
    )
    .bind(timeout_gate["id"].as_str().unwrap().parse::<Uuid>()?)
    .bind(slow["id"].as_str().unwrap().parse::<Uuid>()?)
    .fetch_one(&db)
    .await?;
    let run_path = format!("/runs/{timeout_run}");
    let timed_out = f.get(&run_path).await?;
    assert_eq!(timed_out["decision"], "TIMEOUT");
    assert_eq!(timed_out["mode"], "required");
    assert!(timed_out["duration_ms"].as_i64().unwrap() >= 1000);
    assert_eq!(timed_out["usage"]["model_calls"], 1);
    assert_eq!(timed_out["usage"]["model_costs"], json!([]));
    assert!(timed_out["usage"]["model_duration_ms"].as_i64().unwrap() > 0);
    assert_eq!(
        timed_out["usage"]["review_duration_ms"],
        timed_out["duration_ms"]
    );
    // The probe confirms a real request reached the isolated HTTP gateway
    // and that it attempted to send a valid PASS after the deadline.
    let gateway = loopback("MODEL_BASE_URL", "http://127.0.0.1:")?;
    let probe = f
        .app
        .http
        .get(format!("{gateway}/fixture/delayed-pass"))
        .timeout(std::time::Duration::from_secs(7))
        .send()
        .await?;
    assert_eq!(probe.status(), StatusCode::NO_CONTENT);
    f.drain().await?;
    assert_eq!(f.get(&run_path).await?["decision"], "TIMEOUT");
    assert_eq!(f.get(&own_gate_path).await?["gate"], "ERROR");
    let own_status_path = format!(
        "{git}/commits/{}/statuses",
        own_gate["head"].as_str().unwrap()
    );
    let checks = f
        .git(Method::GET, &own_status_path, Value::Null, false)
        .await?;
    let context = format!("reviewhub/pr-{own_number}");
    let checks: Vec<_> = checks
        .as_array()
        .unwrap()
        .iter()
        .filter(|check| check["context"] == context)
        .collect();
    assert!(!checks.iter().any(|check| check["status"] == "success"));
    assert!(checks.iter().any(|check| {
        check["status"] == "error"
            && check["target_url"]
                .as_str()
                .unwrap_or_default()
                .ends_with(&run_path)
    }));
    println!(
        "A19 delayed HTTP PASS ignored after {} ms, required TIMEOUT, local ERROR, Gitea error without success",
        timed_out["duration_ms"]
    );
    let dashboard = format!("/dashboard?space_id={sid}");
    let totals = f.get(&dashboard).await?;
    assert!(totals["model_calls"].as_i64().unwrap() > totals["priced_calls"].as_i64().unwrap());
    assert!(totals["priced_calls"].as_i64().unwrap() > 0);
    // Transfer fixture ownership before withdrawing access. An owner must
    // always be active, even in this disposable database.
    let mut tx = db.begin().await?;
    sqlx::query(
        "update repo_members set role='observer', active=false where user_id=$1 and repo_id=$2",
    )
    .bind(uid)
    .bind(rid)
    .execute(&mut *tx)
    .await?;
    sqlx::query("update repo_members set role='owner' where user_id=$1 and repo_id=$2")
        .bind(applicant)
        .bind(rid)
        .execute(&mut *tx)
        .await?;
    sqlx::query("update repositories set owner_id=$1 where id=$2")
        .bind(applicant)
        .bind(rid)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    let hidden = f.get(&dashboard).await?;
    assert_eq!(hidden["runs"], 0);
    assert_eq!(hidden["model_costs"], json!([]));
    assert!(hidden["queue_wait_ms"].is_null());
    assert!(hidden["review_duration_ms"].is_null());
    assert!(hidden["model_duration_ms"].is_null());
    assert!(
        !f.req("GET", &format!("{dashboard}&repo_id={rid}"), Value::Null)
            .await?
            .0
            .is_success()
    );
    println!("Chapter 12: timeout, partial fees, no-model and revoked repo grant checks OK");
    Ok(())
}
