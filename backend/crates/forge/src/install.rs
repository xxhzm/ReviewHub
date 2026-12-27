use crate::{remote::*, snapshot::personal_owner};
use anyhow::{Context, Result, bail, ensure};
use foundation::{ApiError, App, audit, require_repo};
use reqwest::Method;
use serde_json::{Value, json};
use uuid::Uuid;

pub(crate) fn capabilities(provider: Provider, version: &str) -> Value {
    let now = chrono::Utc::now();
    let mut out = json!({});
    let gl = provider == Provider::Gitlab;
    let known = if gl {
        version
            .split('.')
            .next()
            .and_then(|s| s.parse::<u32>().ok())
            .is_some_and(|x| x >= 17)
    } else {
        match provider {
            Provider::Gitea => version.starts_with("1.25."),
            Provider::Forgejo => version.starts_with("15."),
            Provider::Generic | Provider::Github | Provider::Gogs => true,
            Provider::Gitlab => false,
        }
    };
    for key in [
        "api_version",
        "repository_read",
        "commits",
        "pull_diff",
        "hook_create",
        "hook_update",
        "hook_test",
        "comment_events",
        "commit_comment",
        "pull_comment",
        "edit_comment",
        "status",
        "protection",
        "merge_candidate",
        "permissions",
        "strict",
    ] {
        let state = match key {
            "api_version" => "supported",
            "strict" => "unsupported",
            "hook_test" if provider == Provider::Gogs => "unsupported",
            "pull_diff" | "comment_events" | "pull_comment" | "edit_comment" | "status"
            | "protection" | "merge_candidate"
                if provider.local_only() =>
            {
                "unsupported"
            }
            "protection" if matches!(provider, Provider::Github | Provider::Forgejo) => "unknown",
            "commit_comment" if !gl => "unsupported",
            "merge_candidate" => "unknown",
            _ if known => "supported",
            _ => "unknown",
        };
        out[key] = json!({"state":state,"checked_at":now,"evidence":if key=="api_version" && !matches!(provider,Provider::Github|Provider::Gogs){"live"}else{"api_contract"}});
    }
    out
}
pub(crate) async fn owner(app: &App, r: &Remote, iid: Uuid, uid: Uuid) -> Result<(), ApiError> {
    if r.provider.local_only() {
        return Err(ApiError::bad("该平台仅支持团队模式"));
    }
    let external: Option<String> = sqlx::query_scalar(
        "SELECT external_id FROM auth_identities WHERE instance_id=$1 AND user_id=$2",
    )
    .bind(iid)
    .bind(uid)
    .fetch_optional(&app.db)
    .await?;
    if external.is_some_and(|a| personal_owner(r, &a)) {
        Ok(())
    } else {
        Err(ApiError::forbidden(
            "个人模式需通过 OAuth 验证该仓库的唯一 Git 所有者",
        ))
    }
}
pub(crate) async fn precheck(r: &Remote) -> Result<Value> {
    let mut output = r.brief(&r.meta)?;
    let meta = &r.meta;
    let level = if r.gitlab() {
        ["project_access", "group_access"]
            .iter()
            .filter_map(|s| meta["permissions"][s]["access_level"].as_i64())
            .max()
            .unwrap_or(0)
    } else if meta["permissions"]["admin"] == true {
        40
    } else if meta["permissions"]["push"] == true {
        30
    } else {
        10
    };
    let hooks = level >= 40 && r.page("/hooks", 1, 1).await.is_ok();
    let branch = output["default_branch"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    if r.provider.local_only() {
        output["ready"] = json!(hooks);
        output["permissions"] = json!({"read":true,"hooks":hooks,"pull_comment":false,"status":false,"write_evidence":"unsupported","pull_requests":false});
        output["protection"] =
            json!({"available":false,"branch":branch,"strict":false,"warning":WARNING});
        output["warning"] = json!(WARNING);
        return Ok(output);
    }
    let write = level >= 30 && meta["archived"] != true && meta["mirror"] != true;
    let pr = if r.gitlab() {
        meta["merge_requests_access_level"] != "disabled"
    } else {
        meta["has_pull_requests"] != false
    };
    let rules = if r.provider == Provider::Github {
        // A missing rule and insufficient access may both give HTTP 404.
        if matches!(branch.as_str(), "" | "." | "..") {
            Err(anyhow::anyhow!("分支未知"))
        } else {
            r.get(&format!("/branches/{}/protection", segment(&branch)))
                .await
                .map(|rule| vec![rule])
        }
    } else {
        r.all(if r.gitlab() {
            "/protected_branches"
        } else {
            "/branch_protections"
        })
        .await
    };
    let mut protection =
        json!({"available":rules.is_ok(),"branch":branch,"strict":false,"warning":WARNING});
    if let Ok(rules) = rules {
        protection["rule_count"] = json!(rules.len());
        if r.provider == Provider::Github
            && let Some(rule) = rules.first()
        {
            protection["status_check_contexts"] =
                rule["required_status_checks"]["contexts"].clone();
            protection["block_on_outdated_branch"] =
                rule["required_status_checks"]["strict"].clone();
            protection["enforce_admins"] = rule["enforce_admins"]["enabled"].clone();
        }
        let exact = rules.iter().find(|x| {
            x["name"] == branch || x["rule_name"] == branch || x["branch_name"] == branch
        });
        if let Some(rule) = exact {
            for key in [
                "name",
                "enable_status_check",
                "status_check_contexts",
                "block_on_outdated_branch",
                "block_admin_merge_override",
            ] {
                protection[key] = rule[key].clone();
            }
        }
    }
    if r.gitlab() {
        protection["pipelines_must_succeed"] = meta["only_allow_merge_if_pipeline_succeeds"].clone()
    }
    output["ready"] = json!(hooks && write && pr);
    output["permissions"] = json!({"read":true,"hooks":hooks,"pull_comment":write&&pr,"status":write,"write_evidence":"role_only","pull_requests":pr});
    output["protection"] = protection;
    output["warning"] = json!(WARNING);
    Ok(output)
}

#[derive(sqlx::FromRow)]
pub(crate) struct Binding {
    pub instance_id: Uuid,
    pub external_id: String,
    pub provider: String,
    pub status: String,
    pub id: Uuid,
    pub remote_id: Option<i64>,
    pub secret_cipher: String,
    pub version: i64,
    pub recreate_on_rebind: bool,
}
impl Binding {
    pub async fn get(app: &App, rid: Uuid) -> Result<Self> {
        Ok(sqlx::query_as("SELECT r.instance_id,r.external_id,i.provider,r.status,w.id,w.remote_id,w.secret_cipher,r.version,w.recreate_on_rebind
            FROM repositories r JOIN webhooks w ON w.repo_id=r.id JOIN git_instances i ON i.id=r.instance_id WHERE r.id=$1")
            .bind(rid).fetch_one(&app.db).await?)
    }
    pub async fn client(&self, app: &App) -> Result<Remote> {
        Remote::instance(app, self.instance_id)
            .await?
            .select(&self.external_id)
            .await
    }
    async fn lookup(&self, r: &Remote, url: &str) -> Result<Option<i64>> {
        let mut matched = None;
        for h in r.all("/hooks").await? {
            let n = h["id"].as_i64().context("无效钩子编号")?;
            ensure!(n > 0, "无效钩子编号");
            let same = match r.provider {
                Provider::Gitlab => h["url"] == url,
                Provider::Github => {
                    h["config"]["url"] == url && h["name"] == r.provider.hook_type()
                }
                _ => h["config"]["url"] == url && h["type"] == r.provider.hook_type(),
            };
            if same {
                ensure!(
                    matched.is_none() && self.remote_id.is_none_or(|x| x == n),
                    "回调归属冲突"
                );
                matched = Some(n);
            } else if self.remote_id == Some(n) {
                bail!("钩子已被替换，停止远端操作")
            }
        }
        Ok(matched)
    }
    pub async fn delete(&self, app: &App) -> Result<()> {
        let r = self.client(app).await?;
        let url = callback(app, &self.provider, self.id)?;
        if let Some(n) = self.lookup(&r, &url).await? {
            ensure!(self.remote_id == Some(n), "未确认钩子归属");
            r.raw(Method::DELETE, &format!("/hooks/{n}"), None, 65536)
                .await?;
        }
        Ok(())
    }
    async fn ensure(&mut self, app: &App, r: &Remote) -> Result<i64> {
        let url = callback(app, &self.provider, self.id)?;
        let secret = app.open(&self.secret_cipher)?;
        if self.recreate_on_rebind {
            ensure!(r.provider == Provider::Gogs, "不适用的密钥轮换");
            self.delete(app).await?;
            ensure!(self.lookup(r, &url).await?.is_none(), "旧钩子删除未确认");
            // Never create before the old ID is durably cleared. After a lost POST
            // response a retry can adopt the new hook by the unique callback URL.
            let changed=sqlx::query("UPDATE webhooks SET recreate_on_rebind=false,remote_id=NULL,updated_at=now() WHERE id=$1 AND recreate_on_rebind AND remote_id IS NOT DISTINCT FROM $2")
                .bind(self.id).bind(self.remote_id).execute(&app.db).await?.rows_affected();
            ensure!(changed == 1, "旧钩子记录已变化");
            self.remote_id = None;
            self.recreate_on_rebind = false;
        }
        let existing = self.lookup(r, &url).await?;
        let config = hook_config(r.provider, &url, &secret, existing.is_none());
        if let Some(n) = existing {
            r.send(
                if r.gitlab() {
                    Method::PUT
                } else {
                    Method::PATCH
                },
                &format!("/hooks/{n}"),
                Some(&config),
            )
            .await?;
            if r.provider == Provider::Gogs {
                confirm_gogs(r, &url, n).await?;
            }
            return Ok(n);
        }
        let n = match r.send(Method::POST, "/hooks", Some(&config)).await {
            Ok(v) => v["id"]
                .as_i64()
                .filter(|n| *n > 0)
                .context("缺少远端钩子编号")?,
            Err(e) => self.lookup(r, &url).await?.ok_or(e)?,
        };
        if r.provider == Provider::Gogs {
            confirm_gogs(r, &url, n).await?;
        }
        Ok(n)
    }
    pub async fn test(&self, app: &App) -> Result<()> {
        let r = self.client(app).await?;
        let url = callback(app, &self.provider, self.id)?;
        let n = self.remote_id.context("未安装钩子")?;
        ensure!(self.lookup(&r, &url).await? == Some(n), "钩子归属不符");
        let path = match r.provider {
            Provider::Gitlab => format!("/hooks/{n}/test/push_events"),
            Provider::Gogs => bail!("Gogs 需真实推送验证"),
            Provider::Github => format!("/hooks/{n}/pings"),
            _ => format!("/hooks/{n}/tests"),
        };
        r.raw(Method::POST, &path, None, 1024 * 1024).await?;
        Ok(())
    }
}

pub(crate) async fn install(app: &App, rid: Uuid, uid: Uuid, resume: bool) -> Result<()> {
    let mut b = Binding::get(app, rid).await?;
    ensure!(
        b.status != "detached" && (b.status != "paused" || resume),
        "需明确修复或重新接入"
    );
    let r = b.client(app).await?;
    let check = precheck(&r).await?;
    let (n, err) = if check["ready"] == true {
        match b.ensure(app, &r).await {
            Ok(n) => (Some(n), None),
            Err(_) => (
                None,
                Some("无法安装或确认钩子，请核对回调归属及钩子写权限后修复"),
            ),
        }
    } else {
        (
            None,
            Some(if r.provider.local_only() {
                "请确认授权可管理仓库钩子"
            } else {
                "请确认仓库未归档、已启用 PR，令牌可管理钩子、写评论和检查"
            }),
        )
    };
    let sid = require_repo(app, uid, rid, "connect").await?;
    let mut tx = app.db.begin().await?;
    let changed=sqlx::query("UPDATE repositories SET path=$2,default_branch=$3,status=$4,version=version+1,updated_at=now() WHERE id=$1 AND version=$5")
        .bind(rid).bind(field(&check,"/path")?).bind(check["default_branch"].as_str().unwrap_or(""))
        .bind(if n.is_some(){"active"}else{"pending"}).bind(b.version).execute(&mut *tx).await?.rows_affected();
    ensure!(changed == 1, "仓库版本冲突");
    sqlx::query("UPDATE webhooks SET remote_id=coalesce($2,remote_id),checked_at=now(),updated_at=now(),permissions=$3,protection=$4,last_error=$5 WHERE repo_id=$1")
        .bind(rid).bind(n).bind(&check["permissions"]).bind(&check["protection"]).bind(err).execute(&mut *tx).await?;
    audit(
        &mut tx,
        sid,
        Some(rid),
        Some(uid),
        "forge.hook.ensure",
        json!({"remote_id":n,"error":err}),
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

fn hook_config(p: Provider, url: &str, secret: &str, create: bool) -> Value {
    if p == Provider::Gitlab {
        let mut data = json!({"url":url,"token":secret,"enable_ssl_verification":true,"push_events_branch_filter":""});
        for event in p.events() {
            data[*event] = json!(true);
        }
        return data;
    }
    let mut data = json!({"active":true,"config":{"url":url,"content_type":"json","secret":secret},"events":p.events()});
    if p == Provider::Github {
        data["config"]["insecure_ssl"] = json!("0");
    } else if p != Provider::Gogs {
        data["branch_filter"] = json!("*");
        data["config"]["http_method"] = json!("post");
    }
    if create {
        data[if p == Provider::Github {
            "name"
        } else {
            "type"
        }] = json!(p.hook_type());
    }
    data
}
async fn confirm_gogs(r: &Remote, url: &str, n: i64) -> Result<()> {
    let hooks = r.all("/hooks").await?;
    let mut matched = hooks.iter().filter(|h| h["config"]["url"] == url);
    let h = matched.next().context("未找到新钩子")?;
    ensure!(
        matched.next().is_none()
            && h["id"] == n
            && h["type"] == "gogs"
            && h["active"] == true
            && h["events"] == json!(["push"]),
        "Gogs 钩子未确认"
    );
    Ok(())
}
