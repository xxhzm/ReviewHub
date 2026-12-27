//! Invoked only by scripts/forge-probe.py against the containers it owns.
use super::*;
use crate::{comment, commits, diff, event, open_pulls, pull, status};
use anyhow::{Result, ensure};
use hmac::{Hmac, Mac};
use sha2::Sha256;
use std::{env, time::Duration};
use tokio::time::sleep;

async fn push_batch(token: &str, count: usize) -> Result<()> {
    use tokio::io::AsyncWriteExt;
    let container = env::var("FORGE_TEST_CONTAINER")?;
    ensure!(container.len() == 64 && container.bytes().all(|c| c.is_ascii_hexdigit()));
    let mut process = tokio::process::Command::new("docker")
        .args(["exec", "-i", &container, "sh", "-eu"])
        .stdin(std::process::Stdio::piped())
        .spawn()?;
    let script = format!(
        r#"export LAB_TOKEN='{token}'
cd /tmp
git clone --quiet -b topic http://127.0.0.1:3000/rhlab/sample.git lab
cd lab
for i in $(seq 1 {count}); do echo "$i" >> batch.txt; git add batch.txt; git -c user.name=lab -c user.email=lab@example.invalid commit --quiet --allow-empty -m "$i"; done
git -c 'credential.helper=!f() {{ echo username=rhlab; echo password=$LAB_TOKEN; }}; f' push --quiet origin topic
"#
    );
    process
        .stdin
        .take()
        .unwrap()
        .write_all(script.as_bytes())
        .await?;
    ensure!(process.wait().await?.success(), "Git push failed");
    Ok(())
}

#[tokio::test]
#[ignore = "Requires fresh Gitea and PostgreSQL containers started by scripts/forge-probe.py"]
async fn live_gitea() -> Result<()> {
    let forgejo = env::var("FORGEJO_INTEGRATION").as_deref() == Ok("1");
    let provider = if forgejo { "forgejo" } else { "gitea" };
    let pg = env::var("FORGE_TEST_PG_PORT")?.parse::<u16>()?;
    let port = env::var("FORGE_TEST_PORT")?.parse::<u16>()?;
    let token = env::var("FORGE_TEST_TOKEN")?;
    ensure!(token.bytes().all(|c| c.is_ascii_hexdigit()));
    let db = sqlx::PgPool::connect_with(
        sqlx::postgres::PgConnectOptions::new()
            .host("127.0.0.1")
            .port(pg)
            .username("postgres")
            .password(&env::var("FORGE_TEST_DB_PASSWORD")?)
            .database("forge"),
    )
    .await?;
    sqlx::raw_sql(include_str!("../../../migrations/0001_foundation.sql"))
        .execute(&db)
        .await?;
    sqlx::raw_sql(include_str!("../../../migrations/0002_forge.sql"))
        .execute(&db)
        .await?;
    sqlx::raw_sql(include_str!("../../../migrations/0005_git_providers.sql"))
        .execute(&db)
        .await?;
    let app = App::new(
        db,
        redis::Client::open("redis://127.0.0.1:1")?,
        reqwest::Client::new(),
    )?;
    let listener = tokio::net::TcpListener::bind((
        "127.0.0.1",
        url::Url::parse(&app.public_url)?.port().unwrap(),
    ))
    .await?;
    let server = crate::hooks().with_state(app.clone());
    tokio::spawn(async move { axum::serve(listener, server).await.unwrap() });
    let uid: Uuid = sqlx::query_scalar(
        "INSERT INTO users(email,verified_at) VALUES('forge@example.invalid',now()) RETURNING id",
    )
    .fetch_one(&app.db)
    .await?;
    let sid: Uuid = sqlx::query_scalar(
        "INSERT INTO spaces(name,kind,owner_id) VALUES('lab','team',$1) RETURNING id",
    )
    .bind(uid)
    .fetch_one(&app.db)
    .await?;
    sqlx::query("INSERT INTO memberships(space_id,user_id,role) VALUES($1,$2,'owner')")
        .bind(sid)
        .bind(uid)
        .execute(&app.db)
        .await?;
    let a = || State(app.clone());
    let u = || User {
        id: uid,
        email: "forge@example.invalid".into(),
    };
    let query = || {
        Query(Filter {
            space_id: Some(sid),
            page: None,
            page_size: None,
            status: None,
            q: None,
        })
    };
    let i = |token: String| Instance {
        space_id: sid,
        provider: provider.into(),
        base_url: format!("http://127.0.0.1:{port}"),
        token,
    };
    let instance = connect(a(), u(), Json(i(env::var("FORGE_TEST_READ")?)))
        .await?
        .0;
    let iid = serde_json::from_value(instance["id"].clone())?;
    assert_eq!(instances(a(), u(), query()).await?.0["total"], 1);
    assert_eq!(choices(a(), u(), Path(iid), query()).await?.0["total"], 1);
    let input = || {
        Json(Repo {
            instance_id: iid,
            external_id: "1".into(),
            mode: "team".into(),
        })
    };
    let limited = create(a(), u(), input()).await?.0;
    assert_eq!(limited["status"], "pending");
    assert!(!limited["last_error"].is_null());
    let _ = connect(a(), u(), Json(i(token.clone()))).await?;
    let check = preflight(a(), u(), input()).await?.0;
    println!("preflight {check}");
    assert_eq!(check["ready"], true);
    let result = create(a(), u(), input()).await?.0;
    assert_eq!(result["id"], limited["id"]);
    assert_eq!(result["status"], "active", "{:?}", result["last_error"]);
    let rid = serde_json::from_value(result["id"].clone())?;
    let path = || Path(rid);
    assert_eq!(create(a(), u(), input()).await?.0["id"], result["id"]);
    assert_eq!(repos(a(), u(), query()).await?.0["total"], 1);
    let remote = Remote::repo(&app, rid).await?;
    let h = hook(a(), u(), path()).await?.0;
    // Simulate a lost response after a successful POST, before local confirmation.
    sqlx::query("UPDATE webhooks SET remote_id=NULL WHERE repo_id=$1")
        .bind(rid)
        .execute(&app.db)
        .await?;
    let repaired = repair(a(), u(), path()).await?.0;
    assert_eq!(repaired["remote_id"], h["remote_id"]);
    assert_eq!(remote.all("/hooks").await?.len(), 2);
    let _ = test_hook(a(), u(), path()).await?;
    let first = pull(&app, rid, 1).await?;
    let second = pull(&app, rid, 2).await?;
    // The release branch still points to the auto_init README root.
    let initial = commits(&app, rid, &"0".repeat(40), &first.head).await?;
    assert_eq!(initial, [second.base.clone(), first.head.clone()]);
    let root = diff(&app, rid, &initial[0], None).await?;
    assert!(root.starts_with("diff --git a/README.md b/README.md\n"));
    assert!(root.ends_with("@@ -0,0 +1,2 @@\n+# sample\n+\n"));
    for branch in ["nested", "empty", "binary", "large"] {
        let tip = remote.get(&format!("/branches/{branch}")).await?;
        let sha = field(&tip, "/commit/id")?;
        let result = diff(&app, rid, sha, None).await;
        if branch == "nested" {
            let patch = result?;
            assert!(
                patch.contains("+++ b/dir/name\n@@ -0,0 +1 @@\n+go\n\\ No newline at end of file")
            );
            assert!(patch.ends_with("+text\r\n"));
        } else {
            assert!(result.is_err(), "unexpected root coverage for {branch}");
        }
    }
    println!(
        "Root diff verified: auto_init README, nested CRLF/no newline, rejected empty/binary/oversize"
    );
    assert_eq!(first.head, second.head);
    assert_ne!(first.base, second.base);
    assert_eq!(open_pulls(&app, rid, "topic").await?, vec![1, 2]);
    assert_eq!(open_pulls(&app, rid, "main").await?, vec![1]);
    for n in [Some(1), None] {
        assert!(diff(&app, rid, &first.head, n).await?.contains("change"))
    }
    let count = if forgejo { 35 } else { 25 };
    push_batch(&token, count).await?;
    let item = tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            if let Ok(id) = sqlx::query_scalar::<_, Uuid>(
                "SELECT id FROM deliveries WHERE repo_id=$1 AND kind='push' AND accepted LIMIT 1",
            )
            .bind(rid)
            .fetch_one(&app.db)
            .await
            {
                break id;
            }
            sleep(Duration::from_millis(200)).await;
        }
    })
    .await?;
    let e = event(&app, rid, item).await?;
    assert_eq!(e.before, first.head);
    let batch = commits(&app, rid, &e.before, &e.after).await?;
    assert_eq!(batch.len(), count);
    assert_eq!(batch.last(), Some(&e.after));
    let latest = pull(&app, rid, 1).await?;
    assert_eq!(latest.head, e.after);
    assert_eq!(latest.commits.len(), count + 1);
    assert!(
        comment(&app, rid, Some(1), &first.head, "lab", "stale")
            .await
            .is_err()
    );
    // A human copying a bot marker must never give the bot ownership of that comment.
    let human = Remote::new(
        &app,
        provider,
        &format!("http://127.0.0.1:{port}"),
        &env::var("FORGE_TEST_HUMAN")?,
        String::new(),
    )?
    .select("1")
    .await?;
    let other = human
        .send(
            reqwest::Method::POST,
            "/issues/1/comments",
            Some(&json!({"body":"<!-- lab -->\\nplain text"})),
        )
        .await?;
    let mut cid = String::new();
    for text in ["first", "updated", "updated"] {
        let next = comment(&app, rid, Some(1), &latest.head, "lab", text).await?;
        if !cid.is_empty() {
            assert_eq!(cid, next)
        }
        cid = next;
    }
    assert_ne!(id(&other["id"])?, cid);
    assert!(
        comment(&app, rid, None, &latest.head, "lab", "downgrade")
            .await
            .is_err()
    );
    for state in ["pending", "failure", "failure"] {
        status(
            &app,
            rid,
            &latest.head,
            "reviewhub/test",
            state,
            "test",
            &app.public_url,
        )
        .await?;
    }
    assert_eq!(
        remote
            .all(&format!("/commits/{}/statuses", latest.head))
            .await?
            .len(),
        2
    );
    sleep(Duration::from_secs(1)).await;
    assert!(!hook(a(), u(), path()).await?.0["verified_at"].is_null());
    let list = deliveries(a(), u(), path(), query()).await?.0;
    let pull_events: Vec<_> = list["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|x| x["kind"] == "pull" && x["accepted"] == true)
        .collect();
    assert_eq!(pull_events.len(), 2);
    let user_comments: Vec<_> = list["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|x| x["kind"] == "comment")
        .collect();
    assert_eq!(user_comments.len(), 1);
    let human_event = event(
        &app,
        rid,
        serde_json::from_value(user_comments[0]["id"].clone())?,
    )
    .await?;
    assert_eq!(human_event.actor_id, id(&other["user"]["id"])?);
    assert_eq!(human_event.comment_id, Some(id(&other["id"])?));
    let binding = Binding::get(&app, rid).await?;
    let raw=json!({"repository":{"id":1},"ref":"refs/heads/topic","before":first.head,"after":latest.head}).to_string();
    let mut mac = Hmac::<Sha256>::new_from_slice(app.open(&binding.secret_cipher)?.as_bytes())?;
    mac.update(raw.as_bytes());
    let sig = hex::encode(mac.finalize().into_bytes());
    let endpoint = h["endpoint"]
        .as_str()
        .unwrap()
        .replace("host.docker.internal", "127.0.0.1");
    let post = |key: &str, v: &str| {
        app.http
            .post(&endpoint)
            .header(format!("x-{provider}-delivery"), key)
            .header(format!("x-{provider}-event"), "push")
            .header(format!("x-{provider}-signature"), v)
            .body(raw.clone())
            .send()
    };
    assert_eq!(post("bad", "bad").await?.status(), 403);
    for _ in 0..10 {
        assert_eq!(post("ten", &sig).await?.status(), 202)
    }
    let duplicate: Uuid =
        sqlx::query_scalar("SELECT id FROM deliveries WHERE duplicates=9 AND job_id IS NOT NULL")
            .fetch_one(&app.db)
            .await?;
    sqlx::query("UPDATE outbox_events SET status='done' WHERE payload->>'delivery_id'=$1")
        .bind(duplicate.to_string())
        .execute(&app.db)
        .await?;
    let _ = replay(
        a(),
        u(),
        Path((rid, duplicate)),
        Json(ForgeReplay { replays: 0 }),
    )
    .await?;
    assert!(
        replay(
            a(),
            u(),
            Path((rid, duplicate)),
            Json(ForgeReplay { replays: 0 })
        )
        .await
        .is_err()
    );
    let _ = pause(a(), u(), path()).await?;
    assert_eq!(post("paused", &sig).await?.status(), 202);
    let skipped:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM deliveries WHERE repo_id=$1 AND verified AND NOT accepted AND job_id IS NULL AND reason LIKE '%暂停%')").bind(rid).fetch_one(&app.db).await?;
    assert!(skipped);
    let detail = repo(a(), u(), path()).await?.0;
    assert_eq!(detail["status"], "paused");
    let _ = update(
        a(),
        u(),
        path(),
        Json(Change {
            version: detail["version"].as_i64().unwrap(),
            status: Some("detached".into()),
            confirm: true,
            mode: None,
            delete_hook: true,
        }),
    )
    .await?;
    assert_eq!(remote.all("/hooks").await?.len(), 1);
    assert_eq!(post("detached", &sig).await?.status(), 404);
    let detached = repo(a(), u(), path()).await?.0;
    let _ = update(
        a(),
        u(),
        path(),
        Json(Change {
            version: detached["version"].as_i64().unwrap(),
            status: Some("pending".into()),
            confirm: true,
            mode: None,
            delete_hook: false,
        }),
    )
    .await?;
    assert_eq!(repair(a(), u(), path()).await?.0["status"], "active");
    assert_eq!(post("old-key", &sig).await?.status(), 403);
    let actor = id(&remote.meta["owner"]["id"])?;
    assert!(!crate::native_merge(&app, rid, &actor).await?);
    // Remove only the rule this test created, after examining the protected case.
    remote
        .raw(
            reqwest::Method::DELETE,
            "/branch_protections/main",
            None,
            65536,
        )
        .await?;
    assert_eq!(crate::native_merge(&app, rid, &actor).await?, !forgejo);
    assert!(!crate::native_merge(&app, rid, &human_event.actor_id).await?);
    super::gitlab_test::contract(&app, sid, uid).await?;
    super::provider_test::contract(&app, sid, uid).await?;
    println!(
        "{count} commits, 2 PRs, one updated bot comment {cid}, persisted delivery, replay, pause and managed removal confirmed"
    );
    Ok(())
}
