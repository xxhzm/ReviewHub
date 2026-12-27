//! Local HTTP contract only, no GitLab service or real PAT.
use super::*;
use crate::{comment, commits, diff, open_pulls, pull, status};
use anyhow::Result;
use axum::{
    body::Bytes,
    http::{HeaderMap, Method, StatusCode, Uri},
};
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct Lab {
    hook: Option<Value>,
    note: Option<Value>,
    discussion: Option<Value>,
    statuses: Vec<Value>,
    edits: usize,
    created: usize,
}
fn fixture() -> Value {
    serde_json::from_str(include_str!("../../../../tests/fixtures/git/gitlab.json")).unwrap()
}

async fn stub(
    State(state): State<Arc<Mutex<Lab>>>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    raw: Bytes,
) -> Result<Json<Value>, StatusCode> {
    if !headers.contains_key("private-token") {
        return Err(StatusCode::UNAUTHORIZED);
    }
    let f = fixture();
    let mut lab = state.lock().unwrap();
    let path = uri.path().strip_prefix("/api/v4").unwrap();
    if method == Method::GET
        && uri
            .query()
            .unwrap_or_default()
            .split('&')
            .any(|p| p == "page=2")
    {
        return Ok(Json(json!([])));
    }
    let body: Value = serde_json::from_slice(&raw).unwrap_or_default();
    let sha = f["mr"]["sha"].as_str().unwrap();
    let path = path.replace(sha, "HEAD");
    let payload = match (method.as_str(), path.as_str()) {
        ("GET", "/version") => json!({"version":"18.5.0"}),
        ("GET", "/user") => json!({"id":12}),
        ("GET", "/projects/42") => f["project"].clone(),
        ("GET", "/projects/42/test-limit") => return Err(StatusCode::TOO_MANY_REQUESTS),
        ("GET", "/projects/42/protected_branches") => json!([{"name":"main"}]),
        ("GET", "/projects/42/hooks") => json!(lab.hook.as_slice()),
        ("POST", "/projects/42/hooks") | ("PUT", "/projects/42/hooks/77") => {
            assert!(
                body["note_events"] == true
                    && body["push_events"] == true
                    && body["merge_requests_events"] == true
            );
            assert!(body["token"].is_string() && body["enable_ssl_verification"] == true);
            let hook = json!({"id":77,"url":body["url"]});
            lab.hook = Some(hook.clone());
            // The platform committed the write, but an intermediate proxy timed out.
            if method == Method::POST {
                return Err(StatusCode::GATEWAY_TIMEOUT);
            }
            hook
        }
        ("GET", "/projects/42/merge_requests") => json!([f["mr"]]),
        ("GET", "/projects/42/merge_requests/9") => f["mr"].clone(),
        ("GET", "/projects/42/repository/branches/main") => f["branch"].clone(),
        ("GET", "/projects/42/merge_requests/9/commits")
        | ("GET", "/projects/42/repository/commits") => json!([{"id":sha}]),
        ("GET", "/projects/42/merge_requests/9/diffs")
        | ("GET", "/projects/42/repository/commits/HEAD/diff") => f["diff"].clone(),
        ("GET", "/projects/42/merge_requests/9/notes") => json!(lab.note.as_slice()),
        ("POST", "/projects/42/merge_requests/9/notes")
        | ("PUT", "/projects/42/merge_requests/9/notes/5") => {
            let note = json!({"id":5,"author":{"id":12},"body":body["body"]});
            if lab.note.is_some() {
                lab.edits += 1
            } else {
                lab.created += 1
            }
            lab.note = Some(note.clone());
            if method == Method::POST {
                return Err(StatusCode::GATEWAY_TIMEOUT);
            }
            note
        }
        ("GET", "/projects/42/repository/commits/HEAD/discussions") => {
            json!(lab.discussion.as_slice())
        }
        ("POST", "/projects/42/repository/commits/HEAD/discussions")
        | ("PUT", "/projects/42/repository/commits/HEAD/discussions/HEAD/notes/6") => {
            let note = json!({"id":6,"author":{"id":12},"body":body["body"]});
            let d = json!({"id":sha,"notes":[note]});
            let res = if lab.discussion.is_some() {
                lab.edits += 1;
                note
            } else {
                lab.created += 1;
                d.clone()
            };
            lab.discussion = Some(d);
            res
        }
        ("GET", "/projects/42/repository/commits/HEAD/statuses") => json!(lab.statuses),
        ("POST", "/projects/42/statuses/HEAD") => {
            assert_eq!(body["state"], "failed");
            let mut v = f["status"].clone();
            v["status"] = body["state"].clone();
            v["target_url"] = body["target_url"].clone();
            lab.statuses.push(v);
            return Err(StatusCode::GATEWAY_TIMEOUT);
        }
        _ => return Err(StatusCode::NOT_FOUND),
    };
    Ok(Json(payload))
}

pub(super) async fn contract(app: &App, sid: Uuid, uid: Uuid) -> Result<()> {
    let state = Arc::new(Mutex::new(Lab::default()));
    let router = Router::new().fallback(stub).with_state(state.clone());
    let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let base_url = format!("http://{}", socket.local_addr()?);
    let server = tokio::spawn(async move { axum::serve(socket, router).await.unwrap() });
    let a = || State(app.clone());
    let u = || User {
        id: uid,
        email: "lab@example.invalid".into(),
    };
    let i = Instance {
        space_id: sid,
        provider: "gitlab".into(),
        base_url,
        token: Uuid::new_v4().to_string(),
    };
    let instance = connect(a(), u(), Json(i)).await?.0;
    let instance_id = serde_json::from_value(instance["id"].clone())?;
    let input = Repo {
        instance_id,
        external_id: "42".into(),
        mode: "team".into(),
    };
    let repo = create(a(), u(), Json(input)).await?.0;
    assert_eq!(repo["status"], "active");
    assert_eq!(repo["strict"], false);
    let rid = serde_json::from_value(repo["id"].clone())?;
    let h = repair(a(), u(), Path(rid)).await?.0;
    assert_eq!(h["remote_id"], 77);
    let url = h["endpoint"]
        .as_str()
        .unwrap()
        .replace("host.docker.internal", "127.0.0.1");
    let b = Binding::get(app, rid).await?;
    let post = |token: String| {
        app.http
            .post(&url)
            .header("x-gitlab-event", "Note Hook")
            .header("x-gitlab-token", token)
            .header("idempotency-key", "fixture-1")
            .json(&fixture()["comment"])
            .send()
    };
    assert_eq!(post("invalid".into()).await?.status(), 403);
    assert_eq!(post(app.open(&b.secret_cipher)?).await?.status(), 202);
    let did: Uuid = sqlx::query_scalar("SELECT id FROM deliveries WHERE repo_id=$1 AND accepted")
        .bind(rid)
        .fetch_one(&app.db)
        .await?;
    assert_eq!(crate::event(app, rid, did).await?.actor_id, "7");
    let p = pull(app, rid, 9).await?;
    assert_eq!(p.base, "b".repeat(40));
    assert_eq!(open_pulls(app, rid, "team/topic").await?, vec![9]);
    assert_eq!(commits(app, rid, &p.base, &p.head).await?, p.commits);
    assert!(
        comment(app, rid, Some(9), &p.head, "lab", "first")
            .await
            .is_err()
    );
    for n in [None, Some(9)] {
        assert!(diff(app, rid, &p.head, n).await?.contains("+after"));
        for msg in ["first", "second", "second"] {
            comment(app, rid, n, &p.head, "lab", msg).await?;
        }
    }
    assert!(
        status(
            app,
            rid,
            &p.head,
            "reviewhub/pr-9",
            "failure",
            "check",
            &app.public_url
        )
        .await
        .is_err()
    );
    for _ in 0..2 {
        status(
            app,
            rid,
            &p.head,
            "reviewhub/pr-9",
            "failure",
            "check",
            &app.public_url,
        )
        .await?;
    }
    let remote = Remote::repo(app, rid).await?;
    let err = remote.get("/test-limit").await.unwrap_err();
    assert!(matches!(
        err.downcast_ref::<RemoteError>(),
        Some(RemoteError(429))
    ));
    assert!(Remote::instance(app, instance_id).await.is_err());
    let lab = state.lock().unwrap();
    assert_eq!((lab.created, lab.edits, lab.statuses.len()), (2, 2, 1));
    server.abort();
    println!(
        "GitLab HTTP fixture only: hooks, token, MR and commit diffs, notes, discussions and status verified"
    );
    Ok(())
}
