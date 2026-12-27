//! Gogs 0.13.3. Only use the selected repository and immutable, full object IDs.
//! The list endpoint logs HEAD even when sha/not/page are supplied.
use crate::remote::{MAX_DIFF, Remote, field};
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use reqwest::Method;
use serde_json::Value;
use sha1::{Digest, Sha1};
use similar::TextDiff;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    fmt::Write,
    io::{Cursor, Write as _},
    time::Duration,
};
use zip::ZipArchive;

const ZERO: &str = "0000000000000000000000000000000000000000";
const MAX_COMMITS: usize = 1500;
const MAX_ENTRIES: usize = 10000;
const MAX_TREES: usize = 256;
const MAX_FILES: usize = 128;
const MAX_ARCHIVE: usize = 8 * 1024 * 1024;

fn oid(s: &str) -> Result<&str> {
    ensure!(
        s.len() == 40
            && s != ZERO
            && s.bytes()
                .all(|c| c.is_ascii_digit() || matches!(c, b'a'..=b'f')),
        "Gogs 对象编号无效"
    );
    Ok(s)
}

fn complete(v: &Value, sha: &str) -> Result<()> {
    ensure!(
        v["sha"] == sha && v.get("truncated").is_none_or(|t| t == false),
        "Gogs 对象不匹配或已截断"
    );
    Ok(())
}

fn parents(commit: &Value, sha: &str) -> Result<Vec<String>> {
    complete(commit, sha)?;
    let rows = commit["parents"].as_array().context("Gogs 父提交缺失")?;
    ensure!(rows.len() <= 32, "Gogs 父提交超限");
    let mut seen = HashSet::new();
    rows.iter()
        .map(|row| {
            let id = oid(field(row, "/sha")?)?;
            ensure!(id != sha && seen.insert(id), "Gogs 父提交异常");
            Ok(id.to_owned())
        })
        .collect()
}

async fn read_parents(r: &Remote, sha: &str) -> Result<Vec<String>> {
    oid(sha)?;
    parents(&r.get(&format!("/commits/{sha}")).await?, sha)
}

type Graph = HashMap<String, Vec<String>>;

// Iterative postorder puts every parent before its children, including merges.
// The boolean records whether any path got to a root without hitting stop.
async fn walk<F, Fut>(
    graph: &mut Graph,
    start: &str,
    stop: &str,
    load: &F,
) -> Result<(Vec<String>, bool)>
where
    F: Fn(String) -> Fut,
    Fut: Future<Output = Result<Vec<String>>>,
{
    let mut todo = vec![(start.to_owned(), false)];
    let mut active = HashSet::new();
    let mut done = HashSet::new();
    let mut order = Vec::new();
    let mut root = false;
    while let Some((id, exit)) = todo.pop() {
        if id == stop || done.contains(&id) {
            continue;
        }
        if exit {
            active.remove(&id);
            done.insert(id.clone());
            order.push(id);
            continue;
        }
        ensure!(active.insert(id.clone()), "Gogs 提交图有环");
        if !graph.contains_key(&id) {
            ensure!(graph.len() < MAX_COMMITS, "Gogs 提交图超限，未完整覆盖");
            graph.insert(id.clone(), load(id.clone()).await?);
        }
        let edges = graph.get(&id).context("Gogs 提交缺失")?;
        root |= edges.is_empty();
        todo.push((id, true));
        todo.extend(edges.iter().rev().map(|p| (p.clone(), false)));
    }
    Ok((order, root))
}

async fn range<F, Fut>(before: &str, after: &str, load: F) -> Result<Vec<String>>
where
    F: Fn(String) -> Fut,
    Fut: Future<Output = Result<Vec<String>>>,
{
    if before != ZERO {
        oid(before)?;
    }
    if after != ZERO {
        oid(after)?;
    }
    if after == ZERO || before == after {
        return Ok(vec![]);
    }
    let mut graph = Graph::new();
    let (mut order, root) = walk(&mut graph, after, before, &load).await?;
    // If every path terminated at before, nothing older can be in order.
    // Otherwise exclude *all* ancestors of before, including shared side branches.
    if before != ZERO && root {
        let (old, _) = walk(&mut graph, before, ZERO, &load).await?;
        let old: HashSet<_> = old.into_iter().collect();
        order.retain(|id| !old.contains(id));
        if order.is_empty() {
            // Rewind to a verified ancestor. Review the new tip again.
            order.push(after.to_owned());
        }
    }
    ensure!(
        order.last().is_some_and(|id| id == after),
        "Gogs 提交范围不完整"
    );
    Ok(order)
}

pub(crate) async fn commits(r: &Remote, before: &str, after: &str) -> Result<Vec<String>> {
    range(
        before,
        after,
        |id| async move { read_parents(r, &id).await },
    )
    .await
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct File {
    sha: String,
    size: u64,
    mode: u32,
}

type Files = BTreeMap<String, File>;
type Modes = HashMap<String, u32>;

fn safe_name(s: &str) -> bool {
    !matches!(s, "" | "." | "..")
        && !s.contains(['/', '\\', '"'])
        && !s.chars().any(char::is_control)
        && !s.contains('\u{fffd}')
}

// Gogs reports 120000 for *every* blob, including executables. Git archive
// retains real modes. Read only its directory, never extract or inflate files.
// The comment binds the archive to the commit. Cross-check paths with ls-tree
// so export-ignore and other omissions fail closed.
fn archive_modes(data: Vec<u8>, sha: &str) -> Result<Modes> {
    // Git appends the 40-byte commit ID as the ZIP comment. Check the classic
    // end record before opening it. ZipArchive otherwise coalesces duplicate
    // names, so its reported length alone cannot prove full coverage.
    const FOOTER: usize = 22 + 40;
    ensure!(data.len() >= FOOTER, "Gogs 归档截断");
    let end = &data[data.len() - FOOTER..];
    let count = usize::from(u16::from_le_bytes([end[10], end[11]]));
    ensure!(
        end.starts_with(b"PK\x05\x06")
            && end[4..8] == [0; 4]
            && end[8..10] == end[10..12]
            && end[20..22] == [40, 0]
            && &end[22..] == sha.as_bytes()
            && (1..=MAX_ENTRIES + 1).contains(&count),
        "Gogs 归档目录不匹配或超限"
    );
    let mut archive = ZipArchive::new(Cursor::new(data))?;
    ensure!(
        archive.comment() == sha.as_bytes() && archive.len() == count,
        "Gogs 归档不匹配或超限"
    );
    let mut modes = Modes::new();
    let mut root = None;
    for i in 0..archive.len() {
        let f = archive.by_index_raw(i)?;
        let full = std::str::from_utf8(f.name_raw())?;
        let (prefix, path) = full.split_once('/').context("Gogs 归档路径异常")?;
        ensure!(
            safe_name(prefix) && root.get_or_insert_with(|| prefix.to_owned()) == prefix,
            "Gogs 归档根目录异常"
        );
        if i == 0 {
            ensure!(path.is_empty(), "Gogs 归档缺少根目录");
            continue;
        }
        let name = path.strip_suffix('/').unwrap_or(path);
        ensure!(
            name.len() <= 4096 && name.split('/').all(safe_name),
            "Gogs 归档文件名异常"
        );
        let mode = if path.ends_with('/') {
            0o40000
        } else {
            match f.unix_mode() {
                None | Some(0o100644 | 0o100664) => 0o100644,
                Some(0o100755) => 0o100755,
                _ => bail!("Gogs 不支持符号链接或特殊文件"),
            }
        };
        ensure!(
            modes.insert(name.to_owned(), mode).is_none(),
            "Gogs 归档路径重复"
        );
    }
    Ok(modes)
}

fn git_hash(kind: &str, data: &[u8]) -> String {
    let mut h = Sha1::new();
    h.update(format!("{kind} {}\0", data.len()));
    h.update(data);
    hex::encode(h.finalize())
}

async fn files(r: &Remote, sha: &str) -> Result<Files> {
    let archive = r
        .raw(
            Method::GET,
            &format!("/archive/{}.zip", oid(sha)?),
            None,
            MAX_ARCHIVE,
        )
        .await?;
    let commit = sha.to_owned();
    let mut modes = tokio::task::spawn_blocking(move || archive_modes(archive, &commit)).await??;
    let mut files = Files::new();
    let mut queue = vec![(String::new(), sha.to_owned())];
    let mut dirs = 0;
    while let Some((prefix, id)) = queue.pop() {
        dirs += 1;
        ensure!(
            dirs <= MAX_TREES && prefix.matches('/').count() <= 64,
            "Gogs 文件树超限"
        );
        let tree = r.get(&format!("/git/trees/{id}")).await?;
        complete(&tree, &id)?;
        // Gogs emits an explicit null for an empty root tree. Confirm against
        // the pinned archive before accepting a deletion of the last file.
        if prefix.is_empty()
            && modes.is_empty()
            && tree.get("tree") == Some(&Value::Null)
            && tree.get("total_count").is_none_or(|n| n == 0)
        {
            continue;
        }
        let entries = tree["tree"].as_array().context("Gogs 文件树缺失")?;
        ensure!(
            !entries.is_empty()
                && entries.len() <= modes.len()
                && tree.get("total_count").is_none_or(|n| n == entries.len()),
            "Gogs 文件树不完整"
        );
        let mut raw = Vec::new();
        for e in entries {
            let name = field(e, "/path")?;
            ensure!(safe_name(name), "Gogs 文件名无效");
            let path = format!("{prefix}{name}");
            let mode = modes.remove(&path).context("Gogs 归档缺少条目")?;
            let child = oid(field(e, "/sha")?)?;
            match (field(e, "/type")?, field(e, "/mode")?, mode) {
                ("tree", "040000", 0o40000) => queue.push((format!("{path}/"), child.to_owned())),
                ("blob", "120000", 0o100644 | 0o100755) => {
                    let size = e["size"].as_u64().context("Gogs 文件大小缺失")?;
                    files.insert(
                        path,
                        File {
                            sha: child.to_owned(),
                            size,
                            mode,
                        },
                    );
                }
                _ => bail!("Gogs 文件类型或模式不符"),
            }
            write!(&mut raw, "{mode:o} {name}\0")?;
            raw.extend_from_slice(&hex::decode(child)?);
        }
        // Root /git/trees/{commit} echoes the *commit*, not its tree ID.
        ensure!(
            prefix.is_empty() || git_hash("tree", &raw) == id,
            "Gogs 子树不完整"
        );
    }
    ensure!(modes.is_empty(), "Gogs 文件树缺少条目");
    Ok(files)
}

fn decode(file: &File, v: &Value) -> Result<String> {
    complete(v, &file.sha)?;
    ensure!(
        v["encoding"] == "base64" && v["size"] == file.size,
        "Gogs 文件元数据不符"
    );
    let data = STANDARD.decode(v["content"].as_str().context("Gogs 文件内容缺失")?)?;
    ensure!(
        data.len() as u64 == file.size && git_hash("blob", &data) == file.sha,
        "Gogs 文件内容不完整"
    );
    let text = String::from_utf8(data)?;
    ensure!(
        !text.contains('\0') && !text.replace("\r\n", "").contains('\r'),
        "Gogs 非文本变更"
    );
    Ok(text)
}

async fn content(r: &Remote, file: Option<&File>, budget: &mut u64) -> Result<String> {
    let Some(f) = file else {
        return Ok(String::new());
    };
    *budget = budget.checked_sub(f.size).context("Gogs 变更文件超限")?;
    decode(f, &r.get(&format!("/git/blobs/{}", f.sha)).await?)
}

fn patch(path: &str, old: Option<&File>, new: Option<&File>, a: &str, b: &str) -> Result<String> {
    let mut out = format!("diff --git a/{path} b/{path}\n");
    match (old, new) {
        (None, Some(f)) => writeln!(out, "new file mode {:o}", f.mode)?,
        (Some(f), None) => writeln!(out, "deleted file mode {:o}", f.mode)?,
        (Some(x), Some(y)) if x.mode != y.mode => {
            writeln!(out, "old mode {:o}\nnew mode {:o}", x.mode, y.mode)?
        }
        (Some(_), Some(_)) => {}
        _ => bail!("Gogs 文件缺失"),
    }
    if a != b {
        let from = old.map_or_else(|| "/dev/null".into(), |_| format!("a/{path}"));
        let to = new.map_or_else(|| "/dev/null".into(), |_| format!("b/{path}"));
        let diff = TextDiff::configure()
            .timeout(Duration::from_millis(100))
            .diff_lines(a, b);
        let body = diff.unified_diff().header(&from, &to).to_string();
        ensure!(!body.is_empty(), "Gogs 文本变更缺失");
        out.push_str(&body);
    }
    ensure!(out.len() <= MAX_DIFF, "Gogs 变更超限");
    Ok(out)
}

pub(crate) async fn diff(r: &Remote, sha: &str) -> Result<String> {
    let parents = read_parents(r, sha).await?;
    let new = files(r, sha).await?;
    // Compare a merge against its first parent, a root against the empty tree.
    let old = match parents.first() {
        Some(parent) => files(r, parent).await?,
        None => Files::new(),
    };
    let paths: BTreeSet<_> = old
        .keys()
        .chain(new.keys())
        .filter(|p| old.get(*p) != new.get(*p))
        .collect();
    ensure!(
        !paths.is_empty() && paths.len() <= MAX_FILES,
        "Gogs 变更为空或文件过多"
    );
    let mut out = String::new();
    let mut budget = (2 * MAX_DIFF) as u64;
    for path in paths {
        let x = old.get(path);
        let y = new.get(path);
        let a = content(r, x, &mut budget).await?;
        let b = content(r, y, &mut budget).await?;
        let path = path.clone();
        let (x, y) = (x.cloned(), y.cloned());
        let part =
            tokio::task::spawn_blocking(move || patch(&path, x.as_ref(), y.as_ref(), &a, &b))
                .await??;
        ensure!(out.len() + part.len() <= MAX_DIFF, "Gogs 变更超限");
        out.push_str(&part);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn id(n: usize) -> String {
        format!("{n:040x}")
    }

    async fn history(before: usize, after: usize, edges: &[&[usize]]) -> Result<Vec<String>> {
        range(&id(before), &id(after), |s| async move {
            let n = usize::from_str_radix(&s, 16)?;
            Ok(edges
                .get(n)
                .context("missing")?
                .iter()
                .map(|i| id(*i))
                .collect())
        })
        .await
    }

    #[tokio::test]
    async fn merge_force_rewind_and_create() -> Result<()> {
        let edges: &[&[usize]] = &[&[], &[], &[1], &[1], &[2, 3], &[2], &[5, 3]];
        assert_eq!(history(0, 4, edges).await?, [1, 2, 3, 4].map(id));
        assert_eq!(history(1, 4, edges).await?, [2, 3, 4].map(id));
        assert_eq!(history(2, 4, edges).await?, [3, 4].map(id));
        assert_eq!(history(4, 6, edges).await?, [5, 6].map(id));
        assert_eq!(history(4, 2, edges).await?, [id(2)]);
        assert!(history(4, 0, edges).await?.is_empty());
        assert!(history(4, 4, edges).await?.is_empty());
        assert!(history(0, 2, &[&[], &[2], &[1]]).await.is_err());
        assert!(history(7, 2, edges).await.is_err());
        assert!(history(0, 4, &edges[0..4]).await.is_err());
        Ok(())
    }

    #[tokio::test]
    async fn linear_stop_and_limits() -> Result<()> {
        let linear = |s: String| async move {
            let n = usize::from_str_radix(&s, 16)?;
            Ok(if n == 1 { vec![] } else { vec![id(n - 1)] })
        };
        assert_eq!(
            range(&id(2000), &id(2025), linear).await?,
            (2001..=2025).map(id).collect::<Vec<_>>()
        );
        assert!(range(ZERO, &id(MAX_COMMITS + 1), linear).await.is_err());
        assert!(range(ZERO, "../x", linear).await.is_err());
        Ok(())
    }

    #[test]
    fn invalid_metadata_is_never_a_root() {
        let sha = id(3);
        for bad in [
            json!({"sha":sha}),
            json!({"sha":id(4),"parents":[]}),
            json!({"sha":sha,"parents":[],"truncated":true}),
            json!({"sha":sha,"parents":[{"sha":sha}]}),
            json!({"sha":sha,"parents":[{"sha":id(2)},{"sha":id(2)}]}),
            json!({"sha":sha,"parents":[{"sha":"bad"}]}),
        ] {
            assert!(parents(&bad, &sha).is_err());
        }
    }

    #[test]
    fn complete_blobs_only() {
        let f = File {
            sha: "04fea06420ca60892f73becee3614f6d023a4b7f".into(),
            size: 5,
            mode: 0o100644,
        };
        let mut v = json!({"sha":f.sha,"size":5,"encoding":"base64","content":"d29ybGQ="});
        assert_eq!(decode(&f, &v).unwrap(), "world");
        for bad in ["aGVsbG8=", "", "bad base64"] {
            v["content"] = json!(bad);
            assert!(decode(&f, &v).is_err());
        }
        for bad in [&b"\x00"[..], &b"\xff"[..], &b"\r"[..]] {
            let f = File {
                sha: git_hash("blob", bad),
                size: 1,
                mode: 0o100644,
            };
            let v =
                json!({"sha":f.sha,"size":1,"encoding":"base64","content":STANDARD.encode(bad)});
            assert!(decode(&f, &v).is_err());
        }
        for name in ["..", "bad/name", "bad\nname", "bad\\name"] {
            assert!(!safe_name(name));
        }
    }

    #[test]
    fn archive_identity_modes_and_paths() -> Result<()> {
        use zip::{ZipWriter, write::SimpleFileOptions};
        let archive = |name: &str| -> Result<Vec<u8>> {
            let mut z = ZipWriter::new(Cursor::new(Vec::new()));
            z.set_comment(id(1));
            z.add_directory("sample/", SimpleFileOptions::default())?;
            z.start_file(name, SimpleFileOptions::default().unix_permissions(0o755))?;
            Ok(z.finish()?.into_inner())
        };
        let bytes = archive("sample/tool")?;
        assert_eq!(archive_modes(bytes.clone(), &id(1))?["tool"], 0o100755);
        assert!(archive_modes(bytes.clone(), &id(2)).is_err());
        assert!(archive_modes(bytes[1..bytes.len() - 1].to_vec(), &id(1)).is_err());
        assert!(archive_modes(archive("sample/../bad")?, &id(1)).is_err());
        assert!(archive_modes(archive("other/file")?, &id(1)).is_err());
        Ok(())
    }

    #[test]
    fn unified_add_delete_mode_and_bounds() -> Result<()> {
        let f = File {
            sha: id(1),
            size: 5,
            mode: 0o100644,
        };
        let mut g = f.clone();
        g.mode = 0o100755;
        let add = patch("sub/a", None, Some(&f), "", "world")?;
        assert!(add.contains("new file mode 100644\n--- /dev/null\n+++ b/sub/a\n"));
        assert!(add.ends_with("+world\n\\ No newline at end of file\n"));
        assert!(
            patch("a", Some(&f), None, "abc\r\n", "")?
                .contains("+++ /dev/null\n@@ -1 +0,0 @@\n-abc\r\n")
        );
        assert!(
            patch("a", Some(&f), Some(&g), "x", "x")?
                .ends_with("old mode 100644\nnew mode 100755\n")
        );
        assert!(patch("a", None, Some(&g), "", &"x".repeat(MAX_DIFF)).is_err());
        assert!(archive_modes(vec![], &id(1)).is_err());
        Ok(())
    }
}
