pub(crate) use crate::provider::Provider;
use anyhow::{Context, Result, bail, ensure};
use foundation::{ApiError, App};
use reqwest::{Client, Method, header::HeaderValue};
use serde_json::{Value, json};
use std::{sync::OnceLock, time::Duration};
use uuid::Uuid;

pub(crate) const WARNING: &str = "仅报告，未强制保护";
const MAX_JSON: usize = 6 * 1024 * 1024;
pub(crate) const MAX_DIFF: usize = 256 * 1024;

pub(crate) fn field<'a>(v: &'a Value, key: &str) -> Result<&'a str> {
    v.pointer(key)
        .and_then(Value::as_str)
        .filter(|x| !x.is_empty())
        .context("平台字段缺失")
}
pub(crate) fn id(v: &Value) -> Result<String> {
    Ok(v.as_i64()
        .filter(|n| *n > 0)
        .context("无效平台编号")?
        .to_string())
}
pub(crate) fn valid_sha(s: &str) -> bool {
    matches!(s.len(), 40 | 64) && s.bytes().all(|b| b.is_ascii_hexdigit())
}
pub(crate) fn segment(s: &str) -> String {
    url::form_urlencoded::byte_serialize(s.as_bytes())
        .collect::<String>()
        .replace('+', "%20")
}
fn allowed(provider: Provider, profile: &str, allow_list: &str, base: &str) -> bool {
    let Ok(u) = url::Url::parse(base) else {
        return false;
    };
    if u.query().is_some()
        || u.fragment().is_some()
        || !u.username().is_empty()
        || u.password().is_some()
        || u.as_str().trim_end_matches('/') != base
        || u.host().is_none()
    {
        return false;
    }
    if profile == "demo"
        && u.scheme() == "http"
        && (matches!(u.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"))
            || matches!(provider, Provider::Gitea | Provider::Gitlab)
                && u.host_str() == Some(provider.name()))
    {
        return true;
    }
    u.scheme() == "https"
        && allow_list
            .split(',')
            .any(|s| s.trim().trim_end_matches('/') == base)
}
fn api_root(provider: Provider, profile: &str, allow_list: &str, base: &str) -> Result<String> {
    ensure!(allowed(provider, profile, allow_list, base), "未授权平台");
    if provider == Provider::Github {
        let u = url::Url::parse(base)?;
        let host = u.host_str().map(|h| h.trim_end_matches('.'));
        ensure!(
            u.path() == "/" && host != Some("api.github.com"),
            "请使用 GitHub Web 根地址"
        );
        if host == Some("github.com") {
            const CLOUD: &str = "https://api.github.com";
            ensure!(
                base == "https://github.com" && allowed(provider, profile, allow_list, CLOUD),
                "请允许 GitHub API 地址"
            );
            return Ok(CLOUD.into());
        }
    }
    Ok(format!("{base}/api/{}", provider.api_version()))
}

pub(crate) fn callback(app: &App, p: &str, e: Uuid) -> Result<String> {
    let root = std::env::var("HOOK_BASE_URL")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| app.public_url.clone());
    let u = url::Url::parse(&root)?;
    ensure!(
        u.has_host()
            && u.username().is_empty()
            && u.password().is_none()
            && u.query().is_none()
            && u.fragment().is_none()
            && (u.scheme() == "https" || app.profile == "demo" && u.scheme() == "http"),
        "无效回调地址"
    );
    Ok(format!("{}/hooks/{p}/{e}", root.trim_end_matches('/')))
}
pub(crate) struct Remote {
    pub provider: Provider,
    pub actor: String,
    pub root: String,
    pub meta: Value,
    client: Client,
    token: HeaderValue,
    api: String,
    scope: Option<(sqlx::PgPool, Uuid)>,
}
impl Remote {
    pub fn new(app: &App, provider: &str, base: &str, token: &str, actor: String) -> Result<Self> {
        let provider = Provider::parse(provider).context("未知 Git 平台")?;
        let api = api_root(
            provider,
            &app.profile,
            &std::env::var("FORGE_ALLOWED_URLS").unwrap_or_default(),
            base,
        )?;
        let mut token = HeaderValue::from_str(
            match provider {
                Provider::Gitlab => token.to_owned(),
                Provider::Github => format!("Bearer {token}"),
                _ => format!("token {token}"),
            }
            .as_str(),
        )?;
        token.set_sensitive(true);
        // Never send a PAT across a redirect, including custom PRIVATE-TOKEN headers.
        static CLIENT: OnceLock<Result<Client, reqwest::Error>> = OnceLock::new();
        let client = CLIENT
            .get_or_init(|| {
                Client::builder()
                    .user_agent("ReviewHub")
                    .no_proxy()
                    .redirect(reqwest::redirect::Policy::none())
                    .timeout(Duration::from_secs(12))
                    .connect_timeout(Duration::from_secs(4))
                    .build()
            })
            .as_ref()
            .map_err(|_| anyhow::anyhow!("Git HTTP 不可用"))?
            .clone();
        Ok(Self {
            provider,
            actor,
            client,
            token,
            api,
            scope: None,
            root: String::new(),
            meta: Value::Null,
        })
    }
    pub fn gitlab(&self) -> bool {
        self.provider == Provider::Gitlab
    }
    pub async fn version(&self) -> Result<String> {
        if self.provider == Provider::Github {
            return Ok("GitHub REST v3".into());
        }
        if self.provider == Provider::Gogs {
            return Ok("Gogs API v1".into());
        }
        let info = self.get("/version").await?;
        if self.provider == Provider::Generic && info["protocol"] != "reviewhub-git-bridge/1" {
            return Err(BridgeMismatch.into());
        }
        Ok(field(&info, "/version")?.into())
    }
    pub async fn instance(app: &App, iid: Uuid) -> Result<Self> {
        let (p, b, t, a): (String, String, String, String) = sqlx::query_as(
            "SELECT provider,base_url,token_cipher,actor_id FROM git_instances WHERE id=$1",
        )
        .bind(iid)
        .fetch_one(&app.db)
        .await?;
        // A Retry-After window must apply to other workers using this instance too.
        let limited: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM forge_leases l JOIN repositories r ON r.id=l.repo_id
            WHERE r.instance_id=$1 AND l.action='rate_limit' AND l.expires_at>now())",
        )
        .bind(iid)
        .fetch_one(&app.db)
        .await?;
        if limited {
            return Err(RemoteError(429).into());
        }
        let mut remote = Self::new(app, &p, &b, &app.open(&t)?, a)?;
        remote.scope = Some((app.db.clone(), iid));
        Ok(remote)
    }
    pub async fn repo_provider(app: &App, rid: Uuid) -> Result<Provider> {
        let provider:String=sqlx::query_scalar("SELECT i.provider FROM git_instances i JOIN repositories r ON i.id=r.instance_id WHERE r.id=$1 AND r.status='active'").bind(rid).fetch_one(&app.db).await?;
        Provider::parse(&provider).context("未知 Git 平台")
    }
    pub async fn repo(app: &App, rid: Uuid) -> Result<Self> {
        let (iid, e): (Uuid, String) = sqlx::query_as(
            "SELECT instance_id,external_id FROM repositories WHERE id=$1 AND status='active'",
        )
        .bind(rid)
        .fetch_one(&app.db)
        .await?;
        Self::instance(app, iid).await?.select(&e).await
    }
    pub async fn select(mut self, e: &str) -> Result<Self> {
        ensure!(e.parse::<i64>().is_ok_and(|v| v > 0), "无效仓库编号");
        let path = if self.gitlab() {
            format!("/projects/{e}")
        } else {
            format!("/repositories/{e}")
        };
        let meta = if self.provider == Provider::Gogs {
            self.all("/user/repos")
                .await?
                .into_iter()
                .find(|v| id(&v["id"]).is_ok_and(|n| n == e))
                .ok_or(RemoteError(404))?
        } else {
            self.get(&path).await?
        };
        ensure!(id(&meta["id"])? == e, "平台仓库不匹配");
        self.root = if self.gitlab() {
            path
        } else {
            let name = field(&meta, "/full_name")?;
            ensure!(
                name.split('/').count() == 2
                    && name.split('/').all(|v| !matches!(v, "" | "." | "..")),
                "无效仓库路径"
            );
            format!(
                "/repos/{}",
                name.split('/').map(segment).collect::<Vec<_>>().join("/")
            )
        };
        self.meta = if self.provider == Provider::Gogs {
            let current = self.get("").await?;
            ensure!(
                id(&current["id"])? == e && current["full_name"] == meta["full_name"],
                "仓库已变化"
            );
            current
        } else {
            meta
        };
        Ok(self)
    }
    pub async fn raw(
        &self,
        method: Method,
        path: &str,
        body: Option<&Value>,
        limit: usize,
    ) -> Result<Vec<u8>> {
        self.request(method, path, body, limit, "application/vnd.github+json")
            .await
    }
    pub async fn github_diff(&self, path: &str) -> Result<String> {
        ensure!(self.provider == Provider::Github, "错误的差异接口");
        let raw = self
            .request(
                Method::GET,
                path,
                None,
                MAX_DIFF,
                "application/vnd.github.diff",
            )
            .await?;
        String::from_utf8(raw).context("非 UTF-8 变更")
    }
    async fn request(
        &self,
        method: Method,
        path: &str,
        body: Option<&Value>,
        limit: usize,
        accept: &str,
    ) -> Result<Vec<u8>> {
        let mut req = self
            .client
            .request(method, format!("{}{}{path}", self.api, self.root))
            .header(
                if self.gitlab() {
                    "private-token"
                } else {
                    "authorization"
                },
                self.token.clone(),
            );
        if self.provider == Provider::Github {
            req = req.header("accept", accept);
        }
        if let Some(b) = body {
            req = req.json(b)
        }
        let mut res = req
            .send()
            .await
            .map_err(|_| anyhow::anyhow!("Git 请求超时或连接失败"))?;
        if !res.status().is_success() {
            if res.status().as_u16() == 429
                || (self.provider == Provider::Github
                    && res.status().as_u16() == 403
                    && res.headers().contains_key("retry-after"))
            {
                let seconds = res
                    .headers()
                    .get("retry-after")
                    .and_then(|s| s.to_str().ok()?.parse::<u64>().ok())
                    .unwrap_or(30);
                if let Some((db, iid)) = &self.scope {
                    sqlx::query("INSERT INTO forge_leases(space_id,repo_id,action,holder,expires_at)
                      SELECT space_id,id,'rate_limit',$1,now()+make_interval(secs=>$2) FROM repositories
                      WHERE instance_id=$1 ORDER BY created_at,id LIMIT 1 ON CONFLICT (repo_id,action)
                      DO UPDATE SET expires_at=greatest(forge_leases.expires_at,excluded.expires_at)")
                      .bind(iid).bind(seconds.min(u32::MAX as u64) as f64).execute(db).await?;
                }
                return Err(RemoteError(429).into());
            }
            return Err(RemoteError(res.status().as_u16()).into());
        }
        let mut out = Vec::new();
        while let Some(chunk) = res
            .chunk()
            .await
            .map_err(|_| anyhow::anyhow!("Git 响应中断"))?
        {
            ensure!(
                out.len() + chunk.len() <= limit,
                "Git 响应超限，无法确认覆盖范围"
            );
            out.extend_from_slice(&chunk);
        }
        Ok(out)
    }
    pub async fn send(&self, method: Method, path: &str, body: Option<&Value>) -> Result<Value> {
        let bytes = self.raw(method, path, body, MAX_JSON).await?;
        if bytes.is_empty() {
            return Ok(Value::Null);
        }
        serde_json::from_slice(&bytes).context("Git 响应格式无效")
    }
    pub async fn get(&self, path: &str) -> Result<Value> {
        self.send(Method::GET, path, None).await
    }
    pub async fn page(&self, path: &str, n: u32, size: u32) -> Result<Vec<Value>> {
        let delim = if path.contains('?') { '&' } else { '?' };
        if self.provider == Provider::Gogs {
            ensure!(
                n == 1 && matches!(path, "/hooks" | "/user/repos"),
                "Gogs 列表不支持分页"
            );
            return match self.get(path).await? {
                Value::Array(a) => Ok(a),
                _ => bail!("Gogs 列表无效"),
            };
        }
        let limit = if matches!(self.provider, Provider::Gitlab | Provider::Github) {
            "per_page"
        } else {
            "limit"
        };
        let v = self
            .get(&format!("{path}{delim}page={n}&{limit}={size}"))
            .await?;
        match v {
            Value::Array(a) => Ok(a),
            _ => bail!("平台列表无效"),
        }
    }
    pub async fn all(&self, path: &str) -> Result<Vec<Value>> {
        // Gitea 1.25 and Forgejo 15 ignore pagination on these two lists.
        if self.provider == Provider::Gogs
            || matches!(self.provider, Provider::Gitea | Provider::Forgejo)
                && (path == "/branch_protections"
                    || (path.starts_with("/issues/") && path.ends_with("/comments")))
        {
            return self.page(path, 1, 30).await;
        }
        let mut out = vec![];
        let mut budget = MAX_JSON * 2;
        for n in 1..=51 {
            let rows = self.page(path, n, 30).await?;
            if rows.is_empty() {
                return Ok(out);
            }

            ensure!(
                n <= 50 && out.len() + rows.len() <= 1500,
                "平台分页超限，未完整覆盖"
            );
            budget = budget
                .checked_sub(serde_json::to_vec(&rows)?.len())
                .context("平台列表数据超限，未完整覆盖")?;
            out.extend(rows);
        }
        bail!("无法确认分页结束")
    }
    pub fn brief(&self, v: &Value) -> Result<Value> {
        Ok(
            json!({"external_id":id(&v["id"])?,"path":field(v,if self.gitlab(){"/path_with_namespace"}else{"/full_name"})?,
            "default_branch":v["default_branch"].as_str().unwrap_or("")}),
        )
    }
}
#[derive(Debug, thiserror::Error)]
#[error("不支持的 Git 网桥协议")]
struct BridgeMismatch;

#[derive(Debug, thiserror::Error)]
#[error("Git HTTP {0}")]
pub(crate) struct RemoteError(pub u16);
pub(crate) fn unavailable(e: anyhow::Error) -> ApiError {
    if e.is::<BridgeMismatch>() {
        return ApiError::bad("需要 reviewhub-git-bridge/1 网桥协议");
    }
    match e.downcast_ref::<RemoteError>() {
        Some(RemoteError(401 | 403 | 404)) => {
            ApiError::forbidden("请检查平台令牌、仓库归属和授权范围")
        }
        Some(RemoteError(429)) => ApiError::unavailable("平台限流，请稍后重试"),
        _ => ApiError::unavailable("Git 平台访问失败，请检查版本、网络和授权"),
    }
}

pub(crate) async fn leased<T>(
    app: &App,
    rid: Uuid,
    key: &str,
    f: impl Future<Output = Result<T>>,
) -> Result<T> {
    let holder = Uuid::new_v4();
    let changed = sqlx::query(
        "INSERT INTO forge_leases(space_id,repo_id,action,holder,expires_at)
        SELECT space_id,id,$2,$3,now()+interval '70 seconds' FROM repositories WHERE id=$1
        ON CONFLICT(repo_id,action) DO UPDATE SET holder=$3, expires_at=excluded.expires_at
        WHERE forge_leases.expires_at<now()",
    )
    .bind(rid)
    .bind(key)
    .bind(holder)
    .execute(&app.db)
    .await?
    .rows_affected();
    ensure!(changed == 1, "远端动作进行中，请重试");
    let result = tokio::time::timeout(Duration::from_secs(60), f).await;
    sqlx::query("DELETE FROM forge_leases WHERE repo_id=$1 AND action=$2 AND holder=$3")
        .bind(rid)
        .bind(key)
        .bind(holder)
        .execute(&app.db)
        .await?;
    result?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn github_requires_both_cloud_hosts_and_keeps_enterprise_origin() {
        let (web, api) = ("https://github.com", "https://api.github.com");
        let root = |list: &str, base: &str| api_root(Provider::Github, "prod", list, base);
        assert!(root(web, web).is_err());
        assert!(root(api, web).is_err());
        assert!(root(api, api).is_err());
        assert_eq!(root(&format!("{web}, {api}/"), web).unwrap(), api);
        let server = "https://git.example.org:9443";
        assert_eq!(root(server, server).unwrap(), format!("{server}/api/v3"));
        for bad in [
            "https://github.com/api/v3",
            "https://github.com:8443",
            "https://github.com.",
            "https://api.github.com.",
            "https://x@github.com",
            "https://github.com?x",
            "https://github.com#x",
            "http://127.0.0.1:3000",
        ] {
            assert!(root(bad, bad).is_err());
        }
        for name in ["github", "generic", "gitlab", "gitea", "gogs", "forgejo"] {
            assert!(api_root(Provider::parse(name).unwrap(), "prod", "", server).is_err());
        }
    }
}
