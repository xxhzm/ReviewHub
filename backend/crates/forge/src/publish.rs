use crate::remote::*;
use anyhow::{Context, Result, bail, ensure};
use foundation::App;
use reqwest::Method;
use serde_json::{Value, json};
use uuid::Uuid;

fn owned(v: &Value, actor: &str, marker: &str, gitlab: bool) -> bool {
    let owner = &v[if gitlab { "author" } else { "user" }]["id"];
    id(owner).is_ok_and(|a| a == actor)
        && v["body"]
            .as_str()
            .is_some_and(|s| s.lines().next() == Some(marker))
}

pub async fn comment(
    app: &App,
    rid: Uuid,
    number: Option<i64>,
    sha: &str,
    marker: &str,
    body: &str,
) -> Result<String> {
    ensure!(number.is_none_or(|n| n > 0), "无效 PR 编号");
    ensure!(
        valid_sha(sha)
            && !marker.is_empty()
            && marker.len() < 240
            && !marker.contains(['\n', '\r', '<', '>']),
        "无效评论标记或 SHA"
    );
    ensure!(
        !Remote::repo_provider(app, rid).await?.local_only(),
        "该平台仅支持本地报告，不支持远端评论"
    );
    let key = format!("comment:{number:?}:{marker}");
    leased(app, rid, &key, async {
        let r = Remote::repo(app, rid).await?;
        let gl = r.gitlab();
        let path = match (gl, number) {
            (true, None) => format!("/repository/commits/{sha}/discussions"),
            (false, None) => bail!("该适配器不支持原生提交评论，请降级为检查摘要和报告链接"),
            (true, Some(n)) => format!("/merge_requests/{n}/notes"),
            (false, Some(n)) => format!("/issues/{n}/comments"),
        };
        let marker = format!("<!-- {marker} -->");
        let body = format!("{marker}\n{body}");
        ensure!(body.len() <= 64 * 1024, "评论超限");
        let mut existing = None;
        for row in r.all(&path).await? {
            let note = if number.is_some() {
                &row
            } else {
                &row["notes"][0]
            };
            if !owned(note, &r.actor, &marker, gl) {
                continue;
            }
            let cid = id(&note["id"])?;
            let edit_path = if number.is_none() {
                let d = field(&row, "/id")?;
                ensure!(valid_sha(d), "无效讨论标识");
                format!("{path}/{d}/notes/{cid}")
            } else if gl {
                format!("{path}/{cid}")
            } else {
                format!("/issues/comments/{cid}")
            };
            ensure!(existing.is_none(), "发现重复机器人评论，请人工核查");
            existing = Some((cid, edit_path, note["body"] == body));
        }
        if let Some(n) = number {
            let p = r.snapshot(n).await?;
            ensure!(p.state == "open" && p.head == sha, "PR 版本已过期");
        }
        let data = json!({"body":body});
        let res = if let Some((cid, path, same)) = existing {
            if same {
                return Ok(cid);
            }
            r.send(
                if gl { Method::PUT } else { Method::PATCH },
                &path,
                Some(&data),
            )
            .await?
        } else {
            let v = r.send(Method::POST, &path, Some(&data)).await?;
            if number.is_none() {
                v["notes"][0].clone()
            } else {
                v
            }
        };
        ensure!(
            owned(&res, &r.actor, &marker, gl) && res["body"] == body,
            "机器人身份或内容未确认"
        );
        id(&res["id"])
    })
    .await
}

fn reported(v: &Value) -> Option<&str> {
    ["status", "state"]
        .into_iter()
        .filter_map(|k| v[k].as_str())
        .find(|s| {
            matches!(
                *s,
                "pending"
                    | "success"
                    | "failure"
                    | "error"
                    | "failed"
                    | "running"
                    | "canceled"
                    | "skipped"
                    | "warning"
            )
        })
}
pub async fn status(
    app: &App,
    rid: Uuid,
    sha: &str,
    context: &str,
    state: &str,
    description: &str,
    link: &str,
) -> Result<()> {
    ensure!(
        valid_sha(sha) && !context.is_empty() && context.len() <= 100,
        "无效检查目标"
    );
    ensure!(
        matches!(state, "pending" | "success" | "failure" | "error"),
        "检查状态不受支持"
    );
    ensure!(
        link == app.public_url
            || link
                .strip_prefix(&app.public_url)
                .is_some_and(|p| p.starts_with('/')),
        "报告地址错误"
    );
    ensure!(
        !Remote::repo_provider(app, rid).await?.local_only(),
        "该平台仅支持本地报告，不支持远端状态"
    );
    let key = format!("status:{sha}:{context}");
    leased(app, rid, &key, async {
        let r = Remote::repo(app, rid).await?;
        let gl = r.gitlab();
        let mapped = if gl && matches!(state, "failure" | "error") {
            "failed"
        } else {
            state
        };
        let path = if gl {
            format!(
                "/repository/commits/{sha}/statuses?name={}&all=true",
                segment(context)
            )
        } else if r.provider == Provider::Github {
            format!("/commits/{sha}/statuses")
        } else {
            format!("/commits/{sha}/statuses?sort=recentupdate")
        };
        let rows = r.all(&path).await?;
        let name = if gl { "name" } else { "context" };

        let desc: String = description.chars().take(140).collect();
        if let Some(v) = rows
            .iter()
            .filter(|v| v[name] == context)
            .max_by_key(|v| v["id"].as_i64())
        {
            let actor = &v[if gl { "author" } else { "creator" }]["id"];
            if id(actor).is_ok_and(|a| a == r.actor)
                && reported(v) == Some(mapped)
                && v["description"] == desc
                && v["target_url"] == link
            {
                return Ok(());
            }
        }
        let mut data = json!({"state":mapped,"description":desc,"target_url":link});
        data[name] = json!(context);
        let written = r
            .send(Method::POST, &format!("/statuses/{sha}"), Some(&data))
            .await?;
        if matches!(r.provider, Provider::Github | Provider::Forgejo) {
            ensure!(
                id(&written["creator"]["id"])? == r.actor
                    && written["description"] == desc
                    && written["target_url"] == link,
                "检查作者或内容未确认"
            );
        }
        ensure!(
            reported(&written).context("检查结果缺失")? == mapped && written[name] == context,
            "检查结果未确认"
        );
        Ok(())
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn gitea_125_response_status() {
        let mut v = serde_json::from_str::<Value>(include_str!(
            "../../../../tests/fixtures/git/gitea.json"
        ))
        .unwrap()["status"]
            .take();
        assert_eq!(reported(&v), Some("pending"));
        v["state"] = json!("success");
        assert_eq!(reported(&v), Some("pending"));
        v["status"] = Value::Null;
        assert_eq!(reported(&v), Some("success"));
    }
    #[test]
    fn only_edit_bot_owned_matching_first_line() {
        let note = json!({"user":{"id":1},"body":"<!-- marker -->\nhello"});
        assert!(owned(&note, "1", "<!-- marker -->", false));
        assert!(!owned(&note, "2", "<!-- marker -->", false));
        assert!(!owned(&note, "1", "hello", false));
    }
}
