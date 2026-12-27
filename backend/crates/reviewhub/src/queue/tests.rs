use super::*;
use crate::{config, migrate};
use serde_json::json;
use sqlx::PgPool;
use std::env;

#[test]
fn retry_after() {
    assert_eq!(
        classify(&anyhow::anyhow!("Git HTTP 429 Retry-After 60")).delay,
        60
    );
    assert!(classify(&anyhow::anyhow!("Git HTTP 403")).permanent);
    assert!(!classify(&anyhow::anyhow!("Git HTTP 503")).permanent);
}

async fn wait_for(db: &PgPool, id: Uuid, status: &str) -> Result<Job> {
    timeout(Duration::from_secs(18), async {
        loop {
            if let Some(j) = sqlx::query_as("SELECT * FROM outbox_events WHERE id=$1 AND status=$2")
                .bind(id)
                .bind(status)
                .fetch_optional(db)
                .await?
            {
                return Ok::<Job, anyhow::Error>(j);
            }
            sleep(Duration::from_millis(80)).await;
        }
    })
    .await?
}
async fn fixture(db: &PgPool) -> Result<(Uuid, Uuid)> {
    let uid: Uuid = sqlx::query_scalar("SELECT id FROM users WHERE email='fixture@example.test'")
        .fetch_one(db)
        .await?;
    let sid: Uuid = sqlx::query_scalar(
        "INSERT INTO spaces(name,kind,owner_id) VALUES('test','team',$1) RETURNING id",
    )
    .bind(uid)
    .fetch_one(db)
    .await?;
    let iid:Uuid=sqlx::query_scalar("INSERT INTO git_instances(space_id,owner_id,provider,base_url,actor_id,token_cipher,api_version,capabilities)
 VALUES($1,$2,'gitea','http://invalid.test','1','test','1','{}') RETURNING id").bind(sid).bind(uid).fetch_one(db).await?;
    let rid:Uuid=sqlx::query_scalar("INSERT INTO repositories(space_id,owner_id,instance_id,external_id,path,default_branch,mode,status)
 VALUES($1,$2,$3,'5','test/fixture','main','team','active') RETURNING id").bind(sid).bind(uid).bind(iid).fetch_one(db).await?;
    sqlx::query("INSERT INTO memberships(space_id,user_id,role) VALUES($1,$2,'owner')")
        .bind(sid)
        .bind(uid)
        .execute(db)
        .await?;
    sqlx::query("INSERT INTO repo_members(space_id,repo_id,user_id,role) VALUES($1,$2,$3,'owner')")
        .bind(sid)
        .bind(rid)
        .bind(uid)
        .execute(db)
        .await?;
    sqlx::query("CREATE TABLE test_effects(id uuid PRIMARY KEY)")
        .execute(db)
        .await?;
    Ok((sid, rid))
}
async fn job(app: &App, sid: Uuid, rid: Uuid, key: &str) -> Result<Uuid> {
    Ok(foundation::enqueue(
        &mut *app.db.acquire().await?,
        sid,
        rid,
        "writebacks",
        key,
        json!({"case":key}),
    )
    .await?)
}
// Tests inject only the terminal side effect. Reads, acks, leases, recovery and fences use production code.
async fn effect(app: &App, j: &Job) -> Result<()> {
    if j.payload["case"] == "crash" && j.attempt == 1 {
        std::future::pending::<()>().await;
    }
    if j.payload["case"] == "renew" {
        sleep(Duration::from_millis(4100)).await;
    }
    if j.payload["case"] == "retry" {
        anyhow::bail!("temporary failure")
    }
    let mut tx = app.db.begin().await?;
    foundation::fence(&mut tx, j).await?;
    sqlx::query("INSERT INTO test_effects VALUES($1)")
        .bind(j.id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "run scripts/test-queue.sh to provision a disposable PG and Redis"]
async fn two_workers_recover() -> Result<()> {
    ensure!(
        env::var("POSTGRES_DB")? == "rh_queue_fixture"
            && env::var("APP_PROFILE")? == "demo"
            && env::var("DB_HOST")? == "127.0.0.1"
            && env::var("REDIS_HOST")? == "127.0.0.1",
        "disposable loopback test only"
    );
    let app = config::app().await?;
    ensure!(
        app.prefix.starts_with("rh_queue_test_"),
        "isolated prefix required"
    );
    let db = &app.db;
    tokio::try_join!(migrate(db), migrate(db))?;
    migrate(db).await?;
    assert!(crate::schema_ready(db).await?);
    let password = Uuid::new_v4().to_string();
    foundation::init_admin(&app, "fixture@example.test", &password).await?;
    let (sid, rid) = fixture(db).await?;
    let hook = env::var("RH_HOOK_TEST_KEY")?;
    sqlx::query("INSERT INTO webhooks(space_id,repo_id,secret_cipher) VALUES($1,$2,$3)")
        .bind(sid)
        .bind(rid)
        .bind(app.seal(&hook)?)
        .execute(db)
        .await?;
    let opts = Options {
        timeout: Duration::from_secs(12),
        retries: 1,
        lease: 3,
        concurrency: 2,
    };
    let mut redis = connect(&app).await?;
    groups(&app, &mut redis).await?;
    let key = stream(&app, "writebacks");
    let lost = job(&app, sid, rid, "lost").await?;
    assert_eq!(job(&app, sid, rid, "lost").await?, lost);
    let mut second = connect(&app).await?;
    let (a, b) = tokio::try_join!(
        dispatch(&app, opts, &mut redis),
        dispatch(&app, opts, &mut second)
    )?;
    assert_eq!(a + b, 1);
    let len = cmd("XLEN").arg(&key).query_async::<i64>(&mut redis).await?;
    assert_eq!(len, 1);
    cmd("DEL").arg(&key).query_async::<i64>(&mut redis).await?;
    sqlx::query("UPDATE outbox_events SET sent_at=now()-interval '65 seconds' WHERE id=$1")
        .bind(lost)
        .execute(db)
        .await?;
    groups(&app, &mut redis).await?;
    assert_eq!(dispatch(&app, opts, &mut redis).await?, 1);
    let (a, b) = tokio::try_join!(
        acquire(&app, lost, "writebacks", 1, opts),
        acquire(&app, lost, "writebacks", 1, opts)
    )?;
    assert_ne!(a.is_some(), b.is_some());
    let old = a.or(b).ok_or_else(|| anyhow::anyhow!("no owner"))?;
    sqlx::query("UPDATE outbox_events SET lease_until=now()-interval '1 second' WHERE id=$1")
        .bind(lost)
        .execute(db)
        .await?;
    assert!(finish(&app, &old, None, opts).await.is_err());
    assert!(
        foundation::fence(&mut *db.acquire().await?, &old)
            .await
            .is_err()
    );
    assert_eq!(dispatch(&app, opts, &mut redis).await?, 1);
    // An abruptly terminated task must leave a PEL entry and an expiring lease.
    let crash = job(&app, sid, rid, "crash").await?;
    dispatch(&app, opts, &mut redis).await?;
    let stopped = tokio::spawn(slot(app.clone(), opts, CancellationToken::new(), effect));
    let crashed = wait_for(db, crash, "running").await?;
    stopped.abort();
    let _ = stopped.await;
    let stop = CancellationToken::new();
    let dispatcher = tokio::spawn(scheduler(app.clone(), opts, stop.clone()));
    let w1 = tokio::spawn(slot(app.clone(), opts, stop.clone(), effect));
    let w2 = tokio::spawn(slot(app.clone(), opts, stop.clone(), effect));
    let slow = job(&app, sid, rid, "renew").await?;
    let retry = job(&app, sid, rid, "retry").await?;
    let duplicate = wait_for(db, slow, "running").await?;
    let mut message = duplicate.clone();
    message.attempt -= 1;
    publish(&app, &mut redis, &message, false).await?;
    assert_eq!(wait_for(db, crash, "done").await?.attempt, 2);
    assert!(
        foundation::fence(&mut *db.acquire().await?, &crashed)
            .await
            .is_err()
    );
    assert_eq!(wait_for(db, lost, "done").await?.attempt, 2);
    assert_eq!(wait_for(db, slow, "done").await?.attempt, 1);
    assert_eq!(wait_for(db, retry, "dead").await?.attempt, 2);
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM test_effects")
            .fetch_one(db)
            .await?,
        3
    );
    timeout(Duration::from_secs(12), async {
        loop {
            let len = cmd("XLEN").arg(&key).query_async::<i64>(&mut redis).await?;
            let dead = cmd("XLEN")
                .arg(stream(&app, "dead"))
                .query_async::<i64>(&mut redis)
                .await?;
            if len == 0 && dead == 1 {
                return Ok::<(), anyhow::Error>(());
            }
            sleep(Duration::from_millis(150)).await;
        }
    })
    .await??;
    stop.cancel();
    tokio::try_join!(w1, w2, dispatcher)?;
    use axum::{body::Body, http::Request};
    use tower::ServiceExt;
    let api = crate::api::router(app.clone());
    let login = api
        .clone()
        .oneshot(
            Request::post("/api/v1/auth/login")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"email":"fixture@example.test","password":password}).to_string(),
                ))?,
        )
        .await?;
    assert_eq!(login.status(), 200);
    let cookie = login.headers()["set-cookie"]
        .to_str()?
        .split(';')
        .next()
        .unwrap_or_default();
    let prefix = format!("/api/v1/repos/{rid}/dead-letters");
    let get = |path: &str| {
        api.clone().oneshot(
            Request::get(path)
                .header("cookie", cookie)
                .body(Body::empty())
                .unwrap(),
        )
    };
    assert_eq!(get("/api/v1/metrics").await?.status(), 200);
    assert_eq!(get(&prefix).await?.status(), 403);
    // The fixture owns this repo. Only its non-platform role may manage it.
    sqlx::query("UPDATE users SET is_admin=false WHERE email='fixture@example.test'")
        .execute(db)
        .await?;
    assert_eq!(get("/api/v1/metrics").await?.status(), 403);
    assert_eq!(get(&prefix).await?.status(), 200);
    let send = |key: &str| {
        api.clone().oneshot(
            Request::post(format!("{prefix}/{retry}/retry"))
                .header("cookie", cookie)
                .header("content-type", "application/json")
                .header("idempotency-key", key)
                .body(Body::from(r#"{"attempt":2}"#))
                .unwrap(),
        )
    };
    let first = send("retry-1").await?;
    assert_eq!(first.status(), 200);
    let duplicate = send("retry-1").await?;
    assert_eq!(duplicate.status(), 409);
    assert_eq!(duplicate.headers()["idempotency-original-status"], "200");
    assert_eq!(send("retry-2").await?.status(), 409);
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM audit_events WHERE action='queue.retry'"
        )
        .fetch_one(db)
        .await?,
        1
    );
    Ok(())
}
