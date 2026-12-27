//! Loopback HTTP fixtures. No external token, repository or GitHub account.
use super::*;
use crate::{comment, commits, diff, open_pulls, pull, status};
use anyhow::Result;
use axum::{
    body::Bytes,
    http::{HeaderMap, Method, StatusCode, Uri},
    response::{IntoResponse, Redirect},
};
use hmac::{Hmac, Mac};
use sha2::Sha256;
use std::sync::{Arc, Mutex};

const PATCH: &str = "diff --git a/file b/file\n--- a/file\n+++ b/file\n@@ -1 +1 @@\n-old\n+new\n";
fn fixture() -> Value {
    serde_json::from_str(include_str!("../../../../tests/fixtures/git/github.json")).unwrap()
}

#[derive(Default)]
struct Store {
    protocol: bool,
    redirected: bool,
    unexpected: Vec<String>,
    hook: Option<Value>,
    created: i64,
    remove_error: bool,
    note: Option<Value>,
    posts: u32,
    edits: u32,
    statuses: Vec<Value>,
    truncated: bool,
    large: bool,
}
type TestState = (Provider, Arc<Mutex<Store>>);

async fn stub(
    State((p, db)): State<TestState>,
    method: Method,
    uri: Uri,
    h: HeaderMap,
    raw: Bytes,
) -> axum::response::Response {
    let mut store = db.lock().unwrap();
    let gh = p == Provider::Github;
    let gogs = p == Provider::Gogs;
    let generic = p == Provider::Generic;
    let auth = h["authorization"].to_str().unwrap();
    assert!(auth.starts_with(if gh { "Bearer " } else { "token " }));
    let mut f = fixture();
    let mut pr = f["pull"]["pull_request"].take();
    if store.large {
        pr["commits"] = json!(251);
    }
    let head = "a".repeat(40);
    let base = "b".repeat(40);
    let mid = "c".repeat(40);
    let mut repo = f["repository"].take();
    if generic {
        repo["has_pull_requests"] = json!(false);
        repo["permissions"]["push"] = json!(false);
    }
    let path = uri
        .path()
        .strip_prefix(if gh { "/api/v3" } else { "/api/v1" })
        .unwrap()
        .replace("/repos/team/sample", "")
        .replace(&head, "HEAD")
        .replace(&base, "BASE");
    let q: std::collections::HashMap<_, _> =
        url::form_urlencoded::parse(uri.query().unwrap_or_default().as_bytes()).collect();
    let page = q
        .get("page")
        .and_then(|n| n.parse::<usize>().ok())
        .unwrap_or(1);
    if q.contains_key("page") {
        assert!(!gogs);
        assert!(q.contains_key(if gh { "per_page" } else { "limit" }));
    }
    let mut data: Value = serde_json::from_slice(&raw).unwrap_or_default();
    let is_diff = h
        .get("accept")
        .is_some_and(|s| s == "application/vnd.github.diff");
    let result = match (method.as_str(), path.as_str()) {
        ("GET", "/redirect") => {
            return Redirect::temporary(if gh { "/api/v3/sink" } else { "/api/v1/sink" })
                .into_response();
        }
        ("GET", "/sink") => {
            store.redirected = true;
            Value::Null
        }
        ("GET", "/user") => json!({"id":1,"login":"reviewhub-bridge"}),
        ("GET", "/version") if generic => {
            json!({"version":"reviewhub-git-bridge/1","protocol":if store.protocol{"reviewhub-git-bridge/1"}else{"old"}})
        }
        ("GET", "/user/repos") => match page {
            1 => json!([repo]),
            2 => json!([{"id":43,"full_name":"second/repo"}]),
            _ => json!([]),
        },
        ("GET", "/repositories/42") if !gogs => repo,
        ("GET", "") if gogs => repo,
        ("GET", "/branches/main/protection") if gh => return StatusCode::FORBIDDEN.into_response(),
        ("GET", "/hooks") => {
            if page == 1 {
                json!(store.hook.as_slice())
            } else {
                json!([])
            }
        }
        ("POST", "/hooks") | ("PATCH", "/hooks/1") => {
            if method == Method::POST {
                assert!(store.hook.is_none());
                assert_eq!(data[if gh { "name" } else { "type" }], p.hook_type());
                store.created += 1;
            }
            assert_eq!(data["events"], json!(p.events()));
            assert!(data["config"]["secret"].is_string());
            assert_eq!(data["active"], true);
            let hook = json!({"id":store.created,"config":{"url":data["config"]["url"]},"type":if gh{"Repository"}else{p.hook_type()},"name":p.hook_type(),"events":data["events"],"active":true});
            store.hook = Some(hook.clone());
            if method == Method::POST {
                return StatusCode::GATEWAY_TIMEOUT.into_response();
            }
            hook
        }
        ("DELETE", "/hooks/1") if gogs => {
            if store.remove_error {
                store.remove_error = false;
                return StatusCode::SERVICE_UNAVAILABLE.into_response();
            }
            store.hook = None;
            return StatusCode::NO_CONTENT.into_response();
        }
        ("POST", "/hooks/1/pings") if gh => return StatusCode::NO_CONTENT.into_response(),
        ("POST", "/hooks/1/tests") if generic => return StatusCode::NO_CONTENT.into_response(),
        ("GET", "/compare/BASE...HEAD") if gh && store.large => {
            let items: Vec<_> = ((page - 1) * 30..(page * 30).min(251))
                .map(|i| json!({"sha":if i==250{head.clone()}else{format!("{:040x}",i+1)}}))
                .collect();
            json!({"base_commit":{"sha":base},"total_commits":251,"ahead_by":251,"commits":items})
        }
        ("GET", "/compare/BASE...HEAD") if gh => {
            let rows = match page {
                1 => json!([{"sha":mid}]),
                2 if !store.truncated => json!([{"sha":head}]),
                _ => json!([]),
            };
            json!({"base_commit":{"sha":base},"commits":rows,"total_commits":2,"ahead_by":2})
        }
        ("GET", "/commits") if !gogs => {
            assert_eq!(q["sha"], head);
            if generic {
                assert_eq!(q["not"], base);
            } else {
                assert!(!q.contains_key("not"));
            }
            match page {
                1 => json!([{"sha":head}]),
                2 => json!([{"sha":mid}]),
                _ => json!([]),
            }
        }
        ("GET", "/git/commits/HEAD.diff") if generic => return PATCH.into_response(),
        ("GET", "/pulls/9" | "/commits/HEAD") if gh && is_diff => return PATCH.into_response(),
        ("GET", "/commits/HEAD") if gh => {
            json!({"sha":head,"stats":{"additions":1,"deletions":1},"files":[{"filename":"file"}]})
        }
        ("GET", "/pulls") if gh => {
            if page == 1 {
                json!([pr])
            } else {
                json!([])
            }
        }
        ("GET", "/pulls/9") if gh => pr,
        ("GET", "/pulls/9/commits") if gh => match page {
            1 => json!([{"sha":mid}]),
            2 => json!([{"sha":head}]),
            _ => json!([]),
        },
        ("GET", "/issues/9/comments") if gh => match page {
            1 => json!([{"id":74,"user":{"id":3},"body":"<!-- marker -->\nfirst"}]),
            2 => json!(store.note.as_slice()),
            _ => json!([]),
        },
        ("POST", "/issues/9/comments") | ("PATCH", "/issues/comments/75") if gh => {
            let note = json!({"id":75,"user":{"id":1},"body":data["body"]});
            store.note = Some(note.clone());
            if method == Method::POST {
                store.posts += 1;
                return StatusCode::GATEWAY_TIMEOUT.into_response();
            }
            store.edits += 1;
            note
        }
        ("GET", "/commits/HEAD/statuses") if gh => {
            if page == 1 {
                json!(store.statuses)
            } else {
                json!([])
            }
        }
        ("POST", "/statuses/HEAD") if gh => {
            data["creator"] = json!({"id":1});
            data["id"] = json!(store.statuses.len() + 1);
            store.statuses.push(data.clone());
            if store.statuses.len() == 1 {
                return StatusCode::GATEWAY_TIMEOUT.into_response();
            }
            data
        }
        _ => {
            store.unexpected.push(path);
            return StatusCode::NOT_FOUND.into_response();
        }
    };
    Json(result).into_response()
}

pub(super) async fn contract(app: &App, sid: Uuid, uid: Uuid) -> Result<()> {
    for p in [Provider::Github, Provider::Generic, Provider::Gogs] {
        let db = Arc::new(Mutex::new(Store::default()));
        let router = Router::new().fallback(stub).with_state((p, db.clone()));
        let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let base_url = format!("http://{}", socket.local_addr()?);
        let server = tokio::spawn(async move { axum::serve(socket, router).await.unwrap() });
        let a = || State(app.clone());
        let u = || User {
            id: uid,
            email: "lab@example.invalid".into(),
        };
        let input = || {
            Json(Instance {
                space_id: sid,
                provider: p.name().into(),
                token: Uuid::new_v4().to_string(),
                base_url: base_url.clone(),
            })
        };
        if p == Provider::Generic {
            assert!(connect(a(), u(), input()).await.is_err());
            db.lock().unwrap().protocol = true;
        }
        let instance = connect(a(), u(), input()).await?.0;
        let iid = serde_json::from_value(instance["id"].clone())?;
        let remote = Remote::instance(app, iid).await?;
        let err = remote.get("/redirect").await.unwrap_err();
        assert!(matches!(
            err.downcast_ref::<RemoteError>(),
            Some(RemoteError(307))
        ));
        let list = choices(
            a(),
            u(),
            Path(iid),
            Query(Filter {
                space_id: Some(sid),
                q: None,
                status: None,
                page: None,
                page_size: None,
            }),
        )
        .await?
        .0;
        assert_eq!(list["total"], if p == Provider::Gogs { 1 } else { 2 });
        let repo = |mode: &str| {
            Json(Repo {
                instance_id: iid,
                external_id: "42".into(),
                mode: mode.into(),
            })
        };
        if p.local_only() {
            assert!(create(a(), u(), repo("personal")).await.is_err());
        }
        let result = create(a(), u(), repo("team")).await?.0;
        assert_eq!(result["status"], "active");
        assert_eq!(result["protection"]["available"], false);
        assert_eq!(result["strict"], false);
        assert_eq!(result["permissions"]["status"], !p.local_only());
        let rid = serde_json::from_value(result["id"].clone())?;
        let h = repair(a(), u(), Path(rid)).await?.0;
        assert_eq!(h["remote_id"], 1);
        assert_eq!(
            test_hook(a(), u(), Path(rid)).await.is_ok(),
            p != Provider::Gogs
        );
        let base = "b".repeat(40);
        let head = "a".repeat(40);
        let expected = ["c".repeat(40), head.clone()];
        let check = |state: &'static str| {
            status(
                app,
                rid,
                &head,
                "reviewhub/test",
                state,
                "summary",
                &app.public_url,
            )
        };
        let note = |body: &'static str| comment(app, rid, Some(9), &head, "marker", body);
        if p != Provider::Gogs {
            assert_eq!(commits(app, rid, &base, &head).await?, expected);
            assert_eq!(diff(app, rid, &head, None).await?, PATCH);
        }
        if p.local_only() {
            assert!(open_pulls(app, rid, "main").await?.is_empty());
            assert!(note("no").await.is_err());
            assert!(check("pending").await.is_err());
            if p == Provider::Gogs {
                let change = |version: i64, status: &str| {
                    update(
                        a(),
                        u(),
                        Path(rid),
                        Json(Change {
                            version,
                            mode: None,
                            confirm: true,
                            status: Some(status.into()),
                            delete_hook: false,
                        }),
                    )
                };
                let detached = change(h["version"].as_i64().unwrap(), "detached").await?.0;
                let _ = change(detached["version"].as_i64().unwrap(), "pending").await?;
                db.lock().unwrap().remove_error = true;
                assert_eq!(repair(a(), u(), Path(rid)).await?.0["status"], "pending");
                assert_eq!(repair(a(), u(), Path(rid)).await?.0["remote_id"], 2);
            }
        } else {
            assert_eq!(commits(app, rid, &"0".repeat(40), &head).await?, expected);
            db.lock().unwrap().truncated = true;
            assert!(commits(app, rid, &base, &head).await.is_err());
            assert_eq!(open_pulls(app, rid, "main").await?, vec![9]);
            let pr = pull(app, rid, 9).await?;
            assert_eq!(pr.author_id, "15");
            assert_eq!(pr.commits, expected);
            db.lock().unwrap().large = true;
            let large = pull(app, rid, 9).await?;
            assert_eq!(large.commits.len(), 251);
            assert_eq!(large.commits.last(), Some(&head));
            db.lock().unwrap().large = false;
            assert_eq!(diff(app, rid, &head, Some(9)).await?, PATCH);
            assert!(note("first").await.is_err());
            for body in ["first", "second", "second"] {
                assert_eq!(note(body).await?, "75");
            }
            assert!(check("pending").await.is_err());
            for state in ["pending", "failure", "failure"] {
                check(state).await?;
            }
            let state = db.lock().unwrap();
            assert_eq!((state.posts, state.edits, state.statuses.len()), (1, 1, 2));
        }
        let binding = Binding::get(app, rid).await?;
        let endpoint = h["endpoint"]
            .as_str()
            .unwrap()
            .replace("host.docker.internal", "127.0.0.1");
        let mut body = fixture()[if p.local_only() { "push" } else { "comment" }].clone();
        if p == Provider::Generic {
            body["sender"]["id"] = json!(1);
        }
        let raw = body.to_string();
        let mut mac = Hmac::<Sha256>::new_from_slice(app.open(&binding.secret_cipher)?.as_bytes())?;
        mac.update(raw.as_bytes());
        let signature = hex::encode(mac.finalize().into_bytes());
        let (prefix, key, sig, event) = match p {
            Provider::Github => (
                "github",
                "x-hub-signature-256",
                format!("sha256={signature}"),
                "issue_comment",
            ),
            Provider::Gogs => ("gogs", "x-gogs-signature", signature, "push"),
            _ => ("gitea", "x-gitea-signature", signature, "push"),
        };
        for _ in 0..2 {
            assert_eq!(
                app.http
                    .post(&endpoint)
                    .header(key, &sig)
                    .header(format!("x-{prefix}-event"), event)
                    .header(format!("x-{prefix}-delivery"), "repeat")
                    .body(raw.clone())
                    .send()
                    .await?
                    .status(),
                202
            );
        }
        let did: Uuid = sqlx::query_scalar(
            "SELECT id FROM deliveries WHERE repo_id=$1 AND accepted AND duplicates=1",
        )
        .bind(rid)
        .fetch_one(&app.db)
        .await?;
        assert_eq!(
            crate::event(app, rid, did).await?.kind,
            if p.local_only() { "push" } else { "comment" }
        );
        server.abort();
        let state = db.lock().unwrap();
        assert!(!state.redirected);
        assert_eq!(state.created, if p == Provider::Gogs { 2 } else { 1 });
        assert!(state.unexpected.is_empty(), "{:?}", state.unexpected);
        println!("{p:?} loopback HTTP contract passed");
    }
    Ok(())
}
