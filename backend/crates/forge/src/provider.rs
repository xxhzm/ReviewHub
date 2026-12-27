use serde::Serialize;
use utoipa::ToSchema;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Provider {
    Gitea,
    Gitlab,
    Github,
    Forgejo,
    Gogs,
    Generic,
}

#[derive(Serialize, ToSchema)]
pub(crate) struct GitProviders {
    total: usize,
    items: Vec<GitProfile>,
}

#[derive(Serialize, ToSchema)]
pub(crate) struct GitProfile {
    provider: Provider,
    label: &'static str,
    /// 适配器已启用，具体实例仍需地址许可和权限预检。
    enabled: bool,
    api: &'static str,
    /// 能否保证原生合并候选受到强制保护。
    strict: bool,
    oauth: bool,
    personal: bool,
    pull_requests: bool,
    remote_status: bool,
    /// live 表示隔离实例实测，contract 表示 API 契约测试，bridge 表示通用镜像。
    verification: &'static str,
    description: &'static str,
    placeholder: &'static str,
}

impl Provider {
    const ALL: [Self; 6] = [
        Self::Gitea,
        Self::Gitlab,
        Self::Github,
        Self::Forgejo,
        Self::Gogs,
        Self::Generic,
    ];

    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|p| p.name() == name)
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Gitea => "gitea",
            Self::Gitlab => "gitlab",
            Self::Github => "github",
            Self::Forgejo => "forgejo",
            Self::Gogs => "gogs",
            Self::Generic => "generic",
        }
    }

    pub fn local_only(self) -> bool {
        matches!(self, Self::Generic | Self::Gogs)
    }

    pub fn api_version(self) -> &'static str {
        match self {
            Self::Gitlab => "v4",
            Self::Github => "v3",
            Self::Gitea | Self::Forgejo | Self::Gogs | Self::Generic => "v1",
        }
    }

    pub fn hook_type(self) -> &'static str {
        match self {
            Self::Gitea | Self::Generic => "gitea",
            Self::Gogs => "gogs",
            Self::Forgejo => "forgejo",
            Self::Github => "web",
            Self::Gitlab => "project",
        }
    }

    pub fn events(self) -> &'static [&'static str] {
        match self {
            Self::Generic | Self::Gogs => &["push"],
            Self::Github => &["push", "pull_request", "issue_comment"],
            Self::Gitea | Self::Forgejo => &[
                "push",
                "pull_request",
                "pull_request_sync",
                "pull_request_comment",
                "issue_comment",
            ],
            Self::Gitlab => &["push_events", "merge_requests_events", "note_events"],
        }
    }

    pub fn list() -> GitProviders {
        let items = Vec::from(Self::ALL.map(Self::profile));
        GitProviders {
            total: items.len(),
            items,
        }
    }
    fn profile(self) -> GitProfile {
        let (label, placeholder, verification, description) = match self {
            Self::Gitea => (
                "Gitea",
                "https://gitea.example.org",
                "live",
                "已在隔离 Gitea 实例验证 Push、PR 评论和提交状态。",
            ),
            Self::Gitlab => (
                "GitLab",
                "https://gitlab.example.org",
                "contract",
                "契约验证，待实例实测。支持 Push、MR、评论和提交状态。",
            ),
            Self::Github => (
                "GitHub / GitHub Enterprise Server",
                "https://github.com",
                "contract",
                "契约验证，待实例实测。GitHub.com 还需允许 https://api.github.com，企业版填写 Web 根地址。",
            ),
            Self::Forgejo => (
                "Forgejo",
                "https://forgejo.example.org",
                "live",
                "Forgejo 15.0.15 隔离实例实测。支持 Push、PR、评论和提交状态。",
            ),
            Self::Gogs => (
                "Gogs",
                "https://gogs.example.org",
                "live",
                "Gogs 0.13.3 隔离实例实测。限团队 Push 和本地报告，通过真实推送验证。",
            ),
            Self::Generic => (
                "通用 Git（只读镜像）",
                "https://bridge.example.org",
                "bridge",
                "仅填写管理员部署的网桥地址和网桥专属令牌。限团队 Push 和本地报告。",
            ),
        };
        let full = !self.local_only();
        GitProfile {
            provider: self,
            label,
            enabled: true,
            api: self.api_version(),
            strict: false,
            oauth: full,
            personal: full,
            pull_requests: full,
            remote_status: full,
            verification,
            description,
            placeholder,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn registry_is_closed_and_capabilities_match_contract() {
        let v = serde_json::to_value(Provider::list()).unwrap();
        let items = v["items"].as_array().unwrap();
        assert_eq!(v["total"], 6);
        assert_eq!(items.len(), 6);
        for (item, name) in items
            .iter()
            .zip(["gitea", "gitlab", "github", "forgejo", "gogs", "generic"])
        {
            assert_eq!(item["provider"], name);
            assert_eq!(item["enabled"], true);
            assert_eq!(item["strict"], false);
            assert_eq!(item.as_object().unwrap().len(), 12);
            for key in ["personal", "oauth", "pull_requests", "remote_status"] {
                assert_eq!(item[key], !matches!(name, "gogs" | "generic"));
            }
            let p = Provider::parse(name).unwrap();
            let caps = crate::install::capabilities(p, "1.25.3");
            assert_eq!(caps["strict"]["state"], "unsupported");
            if p.local_only() {
                assert_eq!(p.events(), ["push"]);
                for key in [
                    "pull_diff",
                    "status",
                    "pull_comment",
                    "comment_events",
                    "merge_candidate",
                ] {
                    assert_eq!(caps[key]["state"], "unsupported");
                }
            }
        }
        assert_eq!(Provider::parse("not-a-forge"), None);
        assert_eq!(Provider::parse("GitHub"), None);
    }
}
