use crate::{Pull, remote::*};
use anyhow::{Context, Result, bail, ensure};
use foundation::App;
use reqwest::Method;
use serde_json::Value;
use std::collections::HashSet;
use uuid::Uuid;

fn shas(rows: &[Value], gl: bool) -> Result<Vec<String>> {
    let mut seen = HashSet::new();
    rows.iter()
        .map(|v| {
            let s = field(v, if gl { "/id" } else { "/sha" })?;
            ensure!(
                valid_sha(s) && seen.insert(s),
                "无效或重复提交，无法确认分页完整"
            );
            Ok(s.to_owned())
        })
        .collect()
}

pub async fn commits(app: &App, rid: Uuid, before: &str, after: &str) -> Result<Vec<String>> {
    ensure!(valid_sha(before) && valid_sha(after), "提交格式错误");
    if after.bytes().all(|b| b == b'0') || after == before {
        return Ok(vec![]);
    }
    let r = Remote::repo(app, rid).await?;
    if r.provider == Provider::Gogs {
        return crate::gogs::commits(&r, before, after).await;
    }
    let new_branch = before.bytes().all(|b| b == b'0');
    if r.provider == Provider::Github && !new_branch {
        let result = github_compare(&r, before, after).await?;
        if !result.is_empty() {
            return Ok(result);
        }
        let tip = r.get(&format!("/git/commits/{after}")).await?;
        ensure!(tip["sha"] == after, "未确认回退提交");
        return Ok(vec![after.into()]);
    }
    let path = if r.provider == Provider::Github {
        format!("/commits?sha={after}")
    } else if r.gitlab() {
        let range = if new_branch {
            after.to_owned()
        } else {
            format!("{before}..{after}")
        };
        format!("/repository/commits?ref_name={range}")
    } else {
        let exclude = if new_branch {
            String::new()
        } else {
            format!("&not={before}")
        };
        format!("/commits?sha={after}{exclude}&stat=false&verification=false&files=false")
    };
    let mut result = shas(&r.all(&path).await?, r.gitlab())?;
    result.reverse();
    // Rewinding to an ancestor produces an empty revision range. Recheck the new tip.
    if result.is_empty() {
        let tip = r
            .get(&if r.gitlab() {
                format!("/repository/commits/{after}")
            } else {
                format!("/git/commits/{after}")
            })
            .await?;
        ensure!(
            tip[if r.gitlab() { "id" } else { "sha" }] == after,
            "未确认回退提交"
        );
        result.push(after.into())
    }
    ensure!(result.iter().any(|s| s == after), "提交范围不完整");
    Ok(result)
}

// GitHub compare is oldest first. Never use the unpaginated, capped response
// or a webhook's partial commits array for push coverage.
async fn github_compare(r: &Remote, before: &str, after: &str) -> Result<Vec<String>> {
    let mut rows = vec![];
    let mut total = None;
    let mut budget = 12 * 1024 * 1024usize;
    for page in 1..=50 {
        let mut data = r
            .get(&format!(
                "/compare/{before}...{after}?page={page}&per_page=30"
            ))
            .await?;
        let count = data["total_commits"].as_u64().context("缺少提交总数")?;
        ensure!(
            count <= 1500
                && total.is_none_or(|n| n == count)
                && data["base_commit"]["sha"] == before
                && data["ahead_by"].as_u64().is_none_or(|n| n == count),
            "提交范围不符或超限"
        );
        total = Some(count);
        let commits = data["commits"].as_array_mut().context("缺少提交列表")?;
        budget = budget
            .checked_sub(serde_json::to_vec(commits)?.len())
            .context("提交列表超限")?;
        ensure!(!commits.is_empty() || count == 0, "提交列表提前结束");
        rows.append(commits);
        ensure!(rows.len() <= count as usize, "提交列表不一致");
        if rows.len() == count as usize {
            let result = shas(&rows, false)?;
            ensure!(result.last().is_none_or(|s| s == after), "提交范围不完整");
            return Ok(result);
        }
    }
    bail!("提交分页超限")
}

fn refs(v: &Value, gl: bool) -> Result<(&str, &str)> {
    if gl {
        Ok((field(v, "/source_branch")?, field(v, "/target_branch")?))
    } else {
        Ok((field(v, "/head/ref")?, field(v, "/base/ref")?))
    }
}
pub async fn open_pulls(app: &App, rid: Uuid, branch: &str) -> Result<Vec<i64>> {
    if Remote::repo_provider(app, rid).await?.local_only() {
        return Ok(Vec::new());
    }
    let r = Remote::repo(app, rid).await?;
    let rows = r
        .all(if r.gitlab() {
            "/merge_requests?state=opened"
        } else {
            "/pulls?state=open"
        })
        .await?;
    let mut numbers = vec![];
    for row in rows {
        let (s, t) = refs(&row, r.gitlab())?;
        if s == branch || t == branch || branch.is_empty() {
            numbers.push(
                row[if r.gitlab() { "iid" } else { "number" }]
                    .as_i64()
                    .context("PR 编号缺失")?,
            );
        }
    }
    numbers.sort_unstable();
    numbers.dedup();
    Ok(numbers)
}

impl Remote {
    pub(crate) async fn snapshot(&self, n: i64) -> Result<Pull> {
        Ok(self.snapshot_meta(n).await?.0)
    }
    async fn snapshot_meta(&self, n: i64) -> Result<(Pull, Value)> {
        ensure!(!self.provider.local_only(), "此平台不支持 PR");
        ensure!(n > 0, "无效 PR 编号");
        let gl = self.gitlab();
        let value = self
            .get(&if gl {
                format!("/merge_requests/{n}")
            } else {
                format!("/pulls/{n}")
            })
            .await?;
        ensure!(value[if gl { "iid" } else { "number" }] == n, "PR 编号不符");
        let (source, target) = refs(&value, gl)?;
        let state = match field(&value, "/state")? {
            "opened" | "open" => "open",
            "merged" => "merged",
            "closed" if value["merged"] == true => "merged",
            "closed" => "closed",
            _ => bail!("PR 状态未知"),
        };
        let head = field(&value, if gl { "/sha" } else { "/head/sha" })?;
        let base = if gl && state == "open" {
            ensure!(!matches!(target, "." | ".."), "无效分支");
            let branch = self
                .get(&format!("/repository/branches/{}", segment(target)))
                .await?;
            field(&branch, "/commit/id")?.to_owned()
        } else {
            field(
                &value,
                if gl {
                    "/diff_refs/start_sha"
                } else {
                    "/base/sha"
                },
            )?
            .to_owned()
        };
        ensure!(valid_sha(head) && valid_sha(&base), "PR 快照不完整");
        let url = field(&value, if gl { "/web_url" } else { "/html_url" })?;
        ensure!(
            matches!(url::Url::parse(url)?.scheme(), "https" | "http"),
            "PR 链接无效"
        );
        Ok((
            Pull {
                number: n,
                source: source.to_owned(),
                target: target.to_owned(),
                head: head.into(),
                base,
                author_id: id(&value[if gl { "author" } else { "user" }]["id"])?,
                state: state.into(),
                url: url.into(),
                commits: vec![],
            },
            value,
        ))
    }
}
fn consistent(a: &Pull, b: &Pull) -> bool {
    a.state == b.state
        && a.head == b.head
        && a.base == b.base
        && a.source == b.source
        && a.target == b.target
        && a.author_id == b.author_id
}
pub async fn pull(app: &App, rid: Uuid, number: i64) -> Result<Pull> {
    let r = Remote::repo(app, rid).await?;
    let (mut p, meta) = r.snapshot_meta(number).await?;
    if p.state != "open" {
        return Ok(p);
    }
    let path = if r.gitlab() {
        format!("/merge_requests/{number}/commits")
    } else {
        format!("/pulls/{number}/commits")
    };
    // GitHub caps /pulls/{number}/commits at 250. A pinned comparison
    // also handles larger PRs, with the same count and tip checks.
    p.commits =
        if r.provider == Provider::Github && meta["commits"].as_u64().is_some_and(|n| n > 250) {
            github_compare(&r, &p.base, &p.head).await?
        } else {
            shas(&r.all(&path).await?, r.gitlab())?
        };
    if r.provider == Provider::Github {
        ensure!(meta["commits"] == p.commits.len(), "PR 提交数量不符");
    }
    ensure!(
        p.commits.contains(&p.head) && consistent(&p, &r.snapshot(number).await?),
        "PR 已更新或提交集不完整"
    );
    Ok(p)
}

pub async fn diff(app: &App, rid: Uuid, sha: &str, number: Option<i64>) -> Result<String> {
    ensure!(valid_sha(sha), "无效 SHA");
    let r = Remote::repo(app, rid).await?;
    let prior = if let Some(n) = number {
        let (p, meta) = r.snapshot_meta(n).await?;
        ensure!(p.head == sha && p.state == "open", "PR 版本已失效");
        Some((p, meta))
    } else {
        None
    };
    let data = if r.provider == Provider::Github {
        if let Some((p, meta)) = &prior {
            let patch = r.github_diff(&format!("/pulls/{}", p.number)).await?;
            github_coverage(
                &patch,
                meta,
                meta["changed_files"].as_u64().context("缺少 PR 文件总数")?,
            )?;
            patch
        } else {
            let path = format!("/commits/{sha}");
            github_commit_diff(&r, &path, sha).await?
        }
    } else if r.provider == Provider::Gogs {
        crate::gogs::diff(&r, sha).await?
    } else if r.gitlab() {
        let path = if let Some(n) = number {
            format!("/merge_requests/{n}/diffs?unidiff=true")
        } else {
            format!("/repository/commits/{sha}/diff?unidiff=true")
        };
        let mut s = String::new();
        for d in r.all(&path).await? {
            ensure!(
                d["collapsed"] != true && d["too_large"] != true,
                "未覆盖折叠或超限文件"
            );
            s.push_str(field(&d, "/diff")?);
            s.push('\n');
            ensure!(s.len() <= MAX_DIFF, "变更超限");
        }
        s
    } else {
        let path = if let Some(n) = number {
            format!("/pulls/{n}.diff")
        } else {
            format!("/git/commits/{sha}.diff")
        };
        let raw = String::from_utf8(r.raw(Method::GET, &path, None, MAX_DIFF).await?)
            .context("非 UTF-8 变更")?;
        if matches!(r.provider, Provider::Gitea | Provider::Forgejo)
            && number.is_none()
            && raw.starts_with("commit ")
        {
            // Gitea 1.25 uses git show (including the log) for parentless commits.
            // A commit message alone must never count as a patch.
            let meta = r
                .get(&format!(
                    "/git/commits/{sha}?verification=false&files=false&stat=false"
                ))
                .await?;
            let patch = root_patch(sha, &raw, &meta)?;
            let tree = r.get(&format!("/git/trees/{sha}?recursive=true")).await?;
            check_root_files(sha, patch, &tree)?;
            patch.to_owned()
        } else {
            raw
        }
    };
    ensure!(
        data.starts_with("diff --git ")
            && !data.contains('\0')
            && !data.contains("GIT binary patch")
            && !data.contains("Binary files "),
        "缺少完整文本变更"
    );
    if let Some((p, _)) = prior {
        ensure!(
            consistent(&p, &r.snapshot(p.number).await?),
            "PR 读取中发生变化"
        )
    }
    Ok(data)
}

async fn github_commit_diff(r: &Remote, path: &str, sha: &str) -> Result<String> {
    // File metadata is paginated independently of the raw diff. Always rebuild
    // the URL on the configured API origin, even when Link headers are present.
    let mut names = HashSet::new();
    let mut stats = None;
    let mut budget = 12 * 1024 * 1024usize;
    for page in 1..=16 {
        let meta = r.get(&format!("{path}?page={page}&per_page=100")).await?;
        ensure!(
            meta["sha"] == sha && stats.as_ref().is_none_or(|s| s == &meta["stats"]),
            "提交或统计不匹配"
        );
        stats = Some(meta["stats"].clone());
        let files = meta["files"].as_array().context("缺少提交文件列表")?;
        budget = budget
            .checked_sub(serde_json::to_vec(files)?.len())
            .context("提交文件列表超限")?;
        ensure!(
            names.len() + files.len() <= 1500,
            "提交文件过多，无法确认覆盖范围"
        );
        for file in files {
            ensure!(
                names.insert(field(file, "/filename")?.to_owned()),
                "提交文件重复"
            );
        }
        if files.len() < 100 {
            let patch = r.github_diff(path).await?;
            github_coverage(&patch, &meta["stats"], names.len() as u64)?;
            return Ok(patch);
        }
    }
    bail!("提交文件分页超限")
}

fn github_coverage(patch: &str, stats: &Value, expected: u64) -> Result<()> {
    let (mut files, mut additions, mut deletions) = (0u64, 0u64, 0u64);
    let mut hunk = false;
    for line in patch.lines() {
        if line.starts_with("diff --git ") {
            files += 1;
            hunk = false;
        } else if line.starts_with("@@ ") {
            hunk = true;
        } else if hunk && line.starts_with('+') {
            additions += 1;
        } else if hunk && line.starts_with('-') {
            deletions += 1;
        }
    }
    ensure!(
        files > 0
            && files == expected
            && additions + deletions > 0
            && stats["additions"] == additions
            && stats["deletions"] == deletions
            && patch.ends_with('\n'),
        "GitHub 变更不完整"
    );
    Ok(())
}

fn root_patch<'a>(sha: &str, raw: &'a str, meta: &Value) -> Result<&'a str> {
    ensure!(
        raw.starts_with(&format!("commit {sha}\n"))
            && meta["sha"] == sha
            && meta["parents"].as_array().is_some_and(Vec::is_empty),
        "未确认根提交身份"
    );
    let start = raw.find("\ndiff --git ").context("根提交无变更")? + 1;
    Ok(&raw[start..])
}

// A root patch consists of whole-file additions. Match every file against the
// untruncated tree, including byte counts, before allowing the text into review.
fn check_root_files(sha: &str, patch: &str, tree: &Value) -> Result<()> {
    let entries = tree["tree"].as_array().context("根提交无文件树")?;
    ensure!(
        tree["sha"] == sha
            && tree["truncated"] == false
            && tree["page"] == 1
            && tree["total_count"] == entries.len()
            && patch.ends_with('\n')
            && patch.len() <= MAX_DIFF
            && !patch.contains('\0'),
        "根提交文件树或补丁不完整"
    );
    let mut files = std::collections::HashMap::new();
    for entry in entries {
        if entry["type"] == "tree" {
            continue;
        }
        let path = field(entry, "/path")?;
        ensure!(
            entry["type"] == "blob"
                && matches!(field(entry, "/mode")?, "100644" | "100755")
                && valid_sha(field(entry, "/sha")?)
                && !path.chars().any(char::is_control)
                && files
                    .insert(format!("diff --git a/{path} b/{path}"), entry)
                    .is_none(),
            "不支持或重复的根提交条目"
        );
    }
    // split_terminator retains CR in CRLF file content.
    let mut lines = patch.split_terminator('\n').peekable();
    let mut has_text = false;
    while let Some(header) = lines.next() {
        let file = files.remove(header).context("根提交文件路径不匹配")?;
        let size = file["size"].as_u64().context("文件大小未知")?;
        let mode = field(file, "/mode")?;
        let path = field(file, "/path")?;
        ensure!(
            lines.next() == Some(format!("new file mode {mode}").as_str()),
            "文件模式不符"
        );
        let (old, new) = lines
            .next()
            .and_then(|s| s.strip_prefix("index "))
            .and_then(|s| s.split_once(".."))
            .context("缺少文件对象编号")?;
        ensure!(
            old.len() >= 7
                && old.bytes().all(|b| b == b'0')
                && new.len() >= 7
                && field(file, "/sha")?.starts_with(new),
            "根提交文件对象不符"
        );
        if size == 0 {
            continue;
        }
        ensure!(
            lines.next() == Some("--- /dev/null")
                && lines
                    .next()
                    .and_then(|s| s.strip_prefix("+++ b/"))
                    .is_some_and(|s| s.trim_end_matches('\t') == path),
            "根提交缺少完整文本变更"
        );
        let range = lines
            .next()
            .and_then(|s| s.strip_prefix("@@ -0,0 +1"))
            .and_then(|s| s.strip_suffix(" @@"))
            .context("缺少根提交文本范围")?;
        let count = if range.is_empty() {
            1
        } else {
            range
                .strip_prefix(',')
                .context("无效文本范围")?
                .parse::<usize>()?
        };
        ensure!(count > 0 && count <= patch.len(), "根提交文本范围异常");
        let mut bytes = 0u64;
        for _ in 0..count {
            let line = lines
                .next()
                .and_then(|s| s.strip_prefix('+'))
                .context("根提交内容截断")?;
            bytes += line.len() as u64 + 1;
        }
        if lines.next_if_eq(&"\\ No newline at end of file").is_some() {
            bytes -= 1;
        }
        ensure!(bytes == size, "根提交字节数不符");
        has_text = true;
    }
    ensure!(has_text && files.is_empty(), "根提交为空或未覆盖全部文件");
    Ok(())
}

pub(crate) fn personal_owner(r: &Remote, actor: &str) -> bool {
    if r.provider.local_only() {
        return false;
    }
    let owner = &r.meta["owner"];
    id(&owner["id"]).is_ok_and(|uid| uid == actor)
        && if r.gitlab() {
            r.meta["namespace"]["kind"] == "user"
        } else if r.provider == Provider::Github {
            owner["type"] == "User"
        } else {
            owner["type"].is_null() || owner["type"] == "individual" || owner["type"] == "user"
        }
}
pub async fn native_merge(app: &App, rid: Uuid, external_user_id: &str) -> Result<bool> {
    async fn check(app: &App, rid: Uuid, actor: &str) -> Result<bool> {
        let r = Remote::repo(app, rid).await?;
        if !matches!(r.provider, Provider::Gitlab | Provider::Gitea) {
            return Ok(false);
        }
        if !personal_owner(&r, actor) || r.meta["archived"] == true || r.meta["mirror"] == true {
            return Ok(false);
        }
        if r.gitlab() {
            let m = r.get(&format!("/members/all/{actor}")).await?;
            if m["state"] != "active" || m["access_level"].as_i64().is_none_or(|v| v < 40) {
                return Ok(false);
            }
        } else {
            let name = field(&r.meta, "/owner/login")?;
            let m = r
                .get(&format!("/collaborators/{}/permission", segment(name)))
                .await?;
            if id(&m["user"]["id"])? != actor || m["permission"] != "owner" {
                return Ok(false);
            }
        }
        let path = if r.gitlab() {
            "/protected_branches"
        } else {
            "/branch_protections"
        };
        // This contract carries no target branch. Never infer a branch-specific exception.
        Ok(r.page(path, 1, 1).await?.is_empty())
    }
    Ok(check(app, rid, external_user_id).await.unwrap_or(false))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const SHA: &str = "fc79ee07a9d514b209113813d66ec4c34208ed6f";
    const PATCH: &str = "diff --git a/README.md b/README.md\nnew file mode 100644\nindex 0000000..713562e\n--- /dev/null\n+++ b/README.md\n@@ -0,0 +1,2 @@\n+# sample\n+\n";

    #[test]
    fn github_rejects_missing_file_or_hunk_lines() {
        let stats = json!({"additions":2,"deletions":0});
        github_coverage(PATCH, &stats, 1).unwrap();
        assert!(github_coverage(PATCH, &stats, 2).is_err());
        assert!(github_coverage(PATCH.trim_end_matches("+\n"), &stats, 1).is_err());
        assert!(github_coverage(PATCH, &json!({"additions":2,"deletions":1}), 1).is_err());
    }

    #[test]
    fn log_prefix_requires_matching_root_and_real_patch() {
        let log =
            format!("commit {SHA}\nAuthor: test\nDate: test\n\n    diff --git a/fake b/fake\n\n");
        let raw = format!("{log}{PATCH}");
        let meta = json!({"sha":SHA,"parents":[]});
        assert_eq!(root_patch(SHA, &raw, &meta).unwrap(), PATCH);
        assert!(root_patch(SHA, &log, &meta).is_err());
        assert!(root_patch(SHA, &raw, &json!({"sha":SHA})).is_err());
        assert!(root_patch(SHA, &raw, &json!({"sha":SHA,"parents":[{}]})).is_err());
        assert!(root_patch(SHA, &raw, &json!({"sha":"wrong","parents":[]})).is_err());
        assert!(root_patch(SHA, &raw.replace(SHA, "wrong"), &meta).is_err());
    }

    #[test]
    fn root_requires_complete_tree_and_each_text_byte() {
        let mut tree = json!({"sha":SHA,"page":1,"truncated":false,"total_count":1,"tree":[{
            "path":"README.md","type":"blob","mode":"100644","size":10,
            "sha":"713562e887a7aabdc46618b42c09fbbdace1e3f4"
        }]});
        check_root_files(SHA, PATCH, &tree).unwrap();
        for bad in [
            PATCH.replace("+# sample", "+# sampl"),
            PATCH.replace("# sample", "# sam\0le"),
            PATCH.replace("713562e", "fffffff"),
            PATCH.replace("+1,2", "+1"),
            PATCH.trim_end_matches("+\n").to_owned(),
        ] {
            assert!(check_root_files(SHA, &bad, &tree).is_err());
        }
        tree["truncated"] = json!(true);
        assert!(check_root_files(SHA, PATCH, &tree).is_err());
        tree["truncated"] = json!(false);
        tree["total_count"] = json!(2);
        assert!(check_root_files(SHA, PATCH, &tree).is_err());
        let mut missing = tree["tree"][0].clone();
        missing["path"] = json!("missing");
        tree["tree"].as_array_mut().unwrap().push(missing);
        assert!(check_root_files(SHA, PATCH, &tree).is_err());
    }
}
