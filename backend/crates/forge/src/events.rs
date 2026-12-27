use crate::{Event, remote::*};
use axum::{
    Router,
    body::Bytes,
    extract::{DefaultBodyLimit, Path, State},
    http::{HeaderMap, StatusCode},
    routing::post,
};
use foundation::{ApiError, App, enqueue};
use hmac::{Hmac, Mac};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use uuid::Uuid;

pub fn hooks() -> Router<App> {
    Router::new()
        .route("/hooks/{provider}/{endpointId}", post(receive))
        .layer(DefaultBodyLimit::max(2 * 1024 * 1024))
}

fn header<'a>(h: &'a HeaderMap, k: &str) -> &'a str {
    h.get(k).and_then(|s| s.to_str().ok()).unwrap_or("")
}
fn verify(provider: Provider, h: &HeaderMap, key: &str, raw: &[u8]) -> bool {
    if key.is_empty() {
        return false;
    }
    if provider == Provider::Gitlab {
        return bool::from(header(h, "x-gitlab-token").as_bytes().ct_eq(key.as_bytes()));
    }
    let mut sig = [0u8; 32];
    let Ok(mut mac) = Hmac::<Sha256>::new_from_slice(key.as_bytes()) else {
        return false;
    };
    let signature = match provider {
        Provider::Github => header(h, "x-hub-signature-256")
            .strip_prefix("sha256=")
            .unwrap_or(""),
        Provider::Forgejo => header(h, "x-forgejo-signature"),
        Provider::Gogs => header(h, "x-gogs-signature"),
        Provider::Generic | Provider::Gitea => header(h, "x-gitea-signature"),
        Provider::Gitlab => return false,
    };
    if hex::decode_to_slice(signature, &mut sig).is_err() {
        return false;
    }
    mac.update(raw);
    mac.verify_slice(&sig).is_ok()
}
fn bot(v: &Value) -> bool {
    v["bot"] == true || v["is_bot"] == true || v["type"] == "bot" || v["type"] == "Bot"
}
fn normalize(provider: Provider, name: &str, b: &Value, actor: &str) -> Option<Event> {
    let gl = provider == Provider::Gitlab;
    if provider.local_only() && name != "push" {
        return None;
    }
    if provider == Provider::Generic && b["sender"]["id"] != 1 {
        return None;
    }
    if provider == Provider::Github && !provider.events().contains(&name) {
        return None;
    }
    let user = &b[if gl { "user" } else { "sender" }];
    let mut e = Event {
        actor_id: id(&user["id"]).unwrap_or_default(),
        ..Default::default()
    };
    let obj = if gl { &b["object_attributes"] } else { b };
    let action = obj["action"].as_str().unwrap_or("");
    match (gl, name) {
        (false, "push") | (true, "Push Hook") => {
            if gl && b["object_kind"] != "push" {
                return None;
            }
            e.branch = b["ref"].as_str()?.strip_prefix("refs/heads/")?.to_string();
            e.before = b["before"].as_str()?.into();
            e.after = b["after"].as_str()?.into();
            if e.branch.is_empty()
                || !valid_sha(&e.before)
                || !valid_sha(&e.after)
                || e.before == e.after
            {
                return None;
            }
            if gl {
                e.actor_id = id(&b["user_id"]).ok()?
            }
            e.kind = "push".into();
        }
        (false, "pull_request" | "pull_request_sync") | (true, "Merge Request Hook") => {
            if gl && b["object_kind"] != "merge_request" {
                return None;
            }
            let pr = if gl { obj } else { &b["pull_request"] };
            e.number = Some(pr[if gl { "iid" } else { "number" }].as_i64()?);
            e.kind = match action {
                "closed" | "close" if pr["merged"] == true => "merged",
                "merge" | "merged" => "merged",
                "closed" | "close" => "closed",
                "open" | "opened" | "reopen" | "reopened" | "update" | "edited"
                | "synchronized" | "synchronize" | "ready_for_review" => "pull",
                _ => return None,
            }
            .into();
            e.branch = if gl {
                &pr["source_branch"]
            } else {
                &pr["head"]["ref"]
            }
            .as_str()
            .unwrap_or_default()
            .into();
        }
        (false, "issue_comment" | "pull_request_comment") | (true, "Note Hook") => {
            if e.actor_id.is_empty() || e.actor_id == actor || bot(user) {
                return None;
            }
            if gl {
                if b["object_kind"] != "note"
                    || action != "create"
                    || obj["noteable_type"] != "MergeRequest"
                    || obj["system"] == true
                    || id(&obj["author_id"]).ok()? != e.actor_id
                {
                    return None;
                }
                e.number = Some(b["merge_request"]["iid"].as_i64()?);
                e.comment_id = Some(id(&obj["id"]).ok()?);
                e.body = obj["note"].as_str()?.to_owned();
            } else {
                let c = &b["comment"];
                if action != "created"
                    || bot(&c["user"])
                    || id(&c["user"]["id"]).ok()? != e.actor_id
                {
                    return None;
                }
                if provider == Provider::Github && !b["issue"]["pull_request"].is_object() {
                    return None;
                }
                if !b["pull_request"].is_object() && !b["issue"]["pull_request"].is_object() {
                    return None;
                }
                e.number = Some(
                    b["issue"]["number"]
                        .as_i64()
                        .or_else(|| b["pull_request"]["number"].as_i64())?,
                );
                e.comment_id = Some(id(&c["id"]).ok()?);
                e.body = c["body"].as_str()?.to_owned();
            }
            if e.body.is_empty() || e.body.len() > 16384 {
                return None;
            }
            e.kind = "comment".into()
        }
        _ => return None,
    }
    (!e.number.is_some_and(|n| n <= 0)).then_some(e)
}
#[derive(sqlx::FromRow)]
struct Binding {
    space_id: Uuid,
    repo_id: Uuid,
    external_id: String,
    status: String,
    secret_cipher: String,
    actor_id: String,
}

#[utoipa::path(post,path="/hooks/{provider}/{endpointId}",params(("provider"=String,Path),("endpointId"=Uuid,Path)),request_body=Value,responses((status=202,description="已持久化或重复"),(status=403,description="验签或绑定失败")))]
pub(crate) async fn receive(
    State(app): State<App>,
    Path((provider, endpoint)): Path<(String, Uuid)>,
    h: HeaderMap,
    raw: Bytes,
) -> Result<StatusCode, ApiError> {
    let platform = Provider::parse(&provider).ok_or_else(|| ApiError::not_found("未找到回调"))?;
    let mut tx = app.db.begin().await?;
    let Binding{space_id:sid,repo_id:rid,status,external_id,secret_cipher,actor_id}=sqlx::query_as("SELECT r.space_id,r.id AS repo_id,r.status,r.external_id,w.secret_cipher,i.actor_id
        FROM webhooks w JOIN repositories r ON w.repo_id=r.id JOIN git_instances i ON i.id=r.instance_id
        WHERE w.id=$1 AND i.provider=$2 AND r.status!='detached' FOR SHARE OF r")
        .bind(endpoint).bind(&provider).fetch_optional(&mut *tx).await?.ok_or_else(||ApiError::not_found("未找到回调"))?;
    let gl = platform == Provider::Gitlab;
    let verified = verify(platform, &h, &app.open(&secret_cipher)?, &raw);
    let (event_header, delivery_header) = match platform {
        Provider::Gitea | Provider::Generic => ("x-gitea-event", "x-gitea-delivery"),
        Provider::Gogs => ("x-gogs-event", "x-gogs-delivery"),
        Provider::Forgejo => ("x-forgejo-event", "x-forgejo-delivery"),
        Provider::Github => ("x-github-event", "x-github-delivery"),
        Provider::Gitlab => ("x-gitlab-event", "webhook-id"),
    };
    let name = header(&h, event_header);
    let b = if verified {
        serde_json::from_slice::<Value>(&raw).unwrap_or_default()
    } else {
        Value::Null
    };
    let bound =
        id(&b[if gl { "project" } else { "repository" }]["id"]).is_ok_and(|id| id == external_id);
    let parsed = normalize(platform, name, &b, &actor_id);
    let reason = if !verified {
        Some("签名无效")
    } else if !bound {
        Some("仓库不匹配或载荷无效")
    } else if status != "active" {
        Some("仓库已暂停或待配置")
    } else if parsed.is_none() {
        Some("测试、机器人、编辑或不支持的事件")
    } else {
        None
    };
    let mut event = parsed.unwrap_or_default();
    if event.kind.is_empty() || !bound {
        event.kind = "ignored".into()
    }
    let remote_key = if gl {
        [
            "webhook-id",
            "idempotency-key",
            "x-gitlab-webhook-uuid",
            "x-gitlab-event-uuid",
        ]
        .iter()
        .map(|k| header(&h, k))
        .find(|s| !s.is_empty())
        .unwrap_or("")
    } else {
        header(&h, delivery_header)
    };
    let key = if !verified {
        // Bound bad-signature log growth per endpoint and minute.
        format!("invalid:{}", chrono::Utc::now().timestamp() / 60)
    } else if !bound {
        format!("wrong:{}", hex::encode(Sha256::digest(&raw)))
    } else if let Some(c) = &event.comment_id {
        format!("comment:{c}")
    } else if remote_key.is_empty() {
        format!("payload:{}", hex::encode(Sha256::digest(&raw)))
    } else {
        format!("delivery:{}", hex::encode(Sha256::digest(remote_key)))
    };
    let cipher = if reason.is_none() {
        Some(app.seal(&serde_json::to_string(&event).map_err(|_| ApiError::bad("事件格式无效"))?)?)
    } else {
        None
    };
    let (did,duplicates):(Uuid,i64)=sqlx::query_as("INSERT INTO deliveries(space_id,repo_id,external_id,kind,verified,accepted,reason,event_cipher)
        VALUES($1,$2,$3,$4,$5,$6,$7,$8) ON CONFLICT(repo_id,external_id) DO UPDATE SET duplicates=deliveries.duplicates+1,updated_at=now() RETURNING id,duplicates")
        .bind(sid).bind(rid).bind(key).bind(event.kind).bind(verified).bind(reason.is_none()).bind(reason).bind(cipher).fetch_one(&mut *tx).await?;
    if reason.is_none() && duplicates == 0 {
        let job = enqueue(
            &mut tx,
            sid,
            rid,
            "events",
            &format!("delivery:{did}"),
            json!({"delivery_id":did}),
        )
        .await?;
        sqlx::query("UPDATE deliveries SET job_id=$2 WHERE id=$1")
            .bind(did)
            .bind(job)
            .execute(&mut *tx)
            .await?;
    }
    if bound {
        sqlx::query("UPDATE webhooks SET verified_at=now(),updated_at=now() WHERE id=$1")
            .bind(endpoint)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    if !bound {
        return Err(ApiError::forbidden("签名或仓库不匹配"));
    }
    Ok(StatusCode::ACCEPTED)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture(gl: bool) -> Value {
        serde_json::from_str(if gl {
            include_str!("../../../../tests/fixtures/git/gitlab.json")
        } else {
            include_str!("../../../../tests/fixtures/git/gitea.json")
        })
        .unwrap()
    }
    #[test]
    fn gitlab_token_and_gitea_hmac() {
        let mut h = HeaderMap::new();
        let key = Uuid::new_v4().to_string();
        h.insert("x-gitlab-token", key.parse().unwrap());
        assert!(verify(Provider::Gitlab, &h, &key, b"data"));
        assert!(!verify(Provider::Gitlab, &h, "other", b"data"));
        assert!(!verify(Provider::Gitea, &h, &key, b"data"));
        let mut mac = Hmac::<Sha256>::new_from_slice(key.as_bytes()).unwrap();
        mac.update(b"data");
        h.insert(
            "x-gitea-signature",
            hex::encode(mac.finalize().into_bytes()).parse().unwrap(),
        );
        assert!(verify(Provider::Gitea, &h, &key, b"data"));
        assert!(!verify(Provider::Gitea, &h, &key, b"data "));
    }
    #[test]
    fn rejects_non_pull_and_edited_comments() {
        for gl in [true, false] {
            let mut b = fixture(gl)["comment"].take();
            let name = if gl { "Note Hook" } else { "issue_comment" };
            let parse = |v: &Value| {
                normalize(
                    if gl {
                        Provider::Gitlab
                    } else {
                        Provider::Gitea
                    },
                    name,
                    v,
                    "100",
                )
            };
            let e = parse(&b).unwrap();
            assert_eq!(e.kind, "comment");
            assert_eq!(e.body, "/reviewhub request");
            assert!(
                normalize(
                    if gl {
                        Provider::Gitlab
                    } else {
                        Provider::Gitea
                    },
                    name,
                    &b,
                    &e.actor_id
                )
                .is_none()
            );
            let mut wrong = b.clone();
            if gl {
                wrong["object_attributes"]["author_id"] = json!(8)
            } else {
                wrong["sender"]["id"] = json!(8)
            }
            assert!(parse(&wrong).is_none());
            let mut edited = b.clone();
            if gl {
                edited["object_attributes"]["action"] = json!("update")
            } else {
                edited["action"] = json!("edited")
            }
            assert!(parse(&edited).is_none());
            if gl {
                b["object_attributes"]["noteable_type"] = json!("Issue")
            } else {
                b["pull_request"] = Value::Null;
                b["issue"]["pull_request"] = Value::Null;
            }
            assert!(parse(&b).is_none());
        }
    }
    #[test]
    fn closure_and_merge() {
        for gl in [true, false] {
            let mut b = fixture(gl)["pull"].take();
            let name = if gl {
                "Merge Request Hook"
            } else {
                "pull_request"
            };
            let kind = |v: &Value| {
                normalize(
                    if gl {
                        Provider::Gitlab
                    } else {
                        Provider::Gitea
                    },
                    name,
                    v,
                    "100",
                )
                .unwrap()
                .kind
            };
            assert_eq!(kind(&b), "pull");
            if gl {
                b["object_attributes"]["action"] = json!("close")
            } else {
                b["action"] = json!("closed")
            }
            assert_eq!(kind(&b), "closed");
            if gl {
                b["object_attributes"]["action"] = json!("merge")
            } else {
                b["pull_request"]["merged"] = json!(true)
            }
            assert_eq!(kind(&b), "merged");
        }
    }
    #[test]
    fn push_keeps_full_range_and_ignores_tags() {
        let mut p = fixture(true)["push"].take();
        let e = normalize(Provider::Gitlab, "Push Hook", &p, "100").unwrap();
        assert_eq!(e.before, p["before"]);
        assert_eq!(e.after, p["after"]);
        assert_eq!(e.branch, "team/topic");
        p["ref"] = json!("refs/tags/v2");
        assert!(normalize(Provider::Gitlab, "Push Hook", &p, "100").is_none());
        p["ref"] = json!("refs/heads/topic");
        p["after"] = json!("0".repeat(40));
        assert!(normalize(Provider::Gitlab, "Push Hook", &p, "100").is_some());
        p["after"] = p["before"].take();
        p["before"] = p["after"].clone();
        assert!(normalize(Provider::Gitlab, "Push Hook", &p, "100").is_none());
    }

    #[test]
    fn provider_signatures_are_not_interchangeable() {
        // GitHub's public webhook validation example.
        let raw = b"Hello, World!";
        let key = "It's a Secret to Everybody";
        let expected = "757107ea0eb2509fc211221cce984b8a37570b6d7586c22c46f4379c8b043e17";
        let mut mac = Hmac::<Sha256>::new_from_slice(key.as_bytes()).unwrap();
        mac.update(raw);
        let sig = hex::encode(mac.finalize().into_bytes());
        assert_eq!(sig, expected);
        for (p, name, prefix) in [
            (Provider::Github, "x-hub-signature-256", "sha256="),
            (Provider::Gogs, "x-gogs-signature", ""),
            (Provider::Forgejo, "x-forgejo-signature", ""),
            (Provider::Generic, "x-gitea-signature", ""),
        ] {
            let mut h = HeaderMap::new();
            h.insert(name, format!("{prefix}{sig}").parse().unwrap());
            for target in [
                Provider::Github,
                Provider::Gogs,
                Provider::Forgejo,
                Provider::Generic,
            ] {
                assert_eq!(verify(target, &h, key, raw), target == p);
                assert!(!verify(target, &h, key, b"Hello, World! "));
            }
            h.insert(name, sig.parse().unwrap());
            assert!(!verify(Provider::Github, &h, key, raw));
        }
    }
    #[test]
    fn only_signed_push_profiles_exclude_all_pull_actions() {
        let f: Value =
            serde_json::from_str(include_str!("../../../../tests/fixtures/git/github.json"))
                .unwrap();
        for p in [Provider::Generic, Provider::Gogs] {
            for name in [
                "pull_request",
                "issue_comment",
                "pull_request_comment",
                "pull_request_sync",
            ] {
                assert!(normalize(p, name, &f["pull"], "20").is_none());
                assert!(normalize(p, name, &f["comment"], "20").is_none());
            }
            let mut push = f["push"].clone();
            push["sender"]["id"] = json!(1);
            assert!(normalize(p, "push", &push, "1").is_some());
            push["before"] = push["after"].clone();
            assert!(normalize(p, "push", &push, "1").is_none());
        }
    }
    #[test]
    fn github_and_forgejo_pull_lifecycle_and_authorship() {
        let f: Value =
            serde_json::from_str(include_str!("../../../../tests/fixtures/git/github.json"))
                .unwrap();
        for p in [Provider::Github, Provider::Forgejo] {
            let mut pr = f["pull"].clone();
            if p == Provider::Forgejo {
                pr["action"] = json!("synchronized");
            }
            let kind = |v: &Value| normalize(p, "pull_request", v, "20").unwrap().kind;
            assert_eq!(kind(&pr), "pull");
            pr["action"] = json!("closed");
            assert_eq!(kind(&pr), "closed");
            pr["pull_request"]["merged"] = json!(true);
            assert_eq!(kind(&pr), "merged");
            let c = &f["comment"];
            let parse = |v: &Value| normalize(p, "issue_comment", v, "20");
            let event = parse(c).unwrap();
            assert_eq!(event.actor_id, "7");
            assert_eq!(event.number, Some(9));
            assert_eq!(event.comment_id.as_deref(), Some("987"));
            for (field, value) in [
                ("/action", json!("edited")),
                ("/sender/id", json!(9)),
                ("/comment/user/type", json!("Bot")),
                ("/issue/pull_request", Value::Null),
            ] {
                let mut wrong = c.clone();
                *wrong.pointer_mut(field).unwrap() = value;
                assert!(parse(&wrong).is_none());
            }
            assert!(normalize(p, "issue_comment", c, "7").is_none());
        }
    }
}
