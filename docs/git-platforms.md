# Git 平台接入与互操作契约

Git 提供仓库历史与对象读取。PR、评论、OAuth、钩子管理和检查属于托管平台扩展。选择已有原生适配器可使用该适配器实际支持的扩展。其他托管平台或自建 Git 服务器可通过管理员控制的只读裸仓库镜像接入，评审在 ReviewHub 中查看。

## 快速选择

| 平台 | 触发方式 | 提交报告 | PR 或 MR 评审、汇总评论、检查 | 个人模式 | 实测范围 |
|---|---|---|---|---|---|
| Gogs | 直接安装 Gogs Push 钩子 | 本地 | 无 | 无 | [0.13.3 私有仓库](gogs.md) |
| Gitea | 平台钩子 | 支持 | 支持 | 需绑定身份 | [1.25.3 隔离环境](demo-flow.md) |
| GitLab | 项目钩子 | 支持 | 支持 | 需绑定身份 | [API v4 契约](forge.md) |
| GitHub.com、GitHub Enterprise Server | 仓库钩子 | 支持 | 支持 | 需绑定身份 | [REST 契约](forge.md)，未接入真实账号 |
| Forgejo | 平台钩子 | 支持 | 支持 | 需绑定身份 | [适配器验证](forge.md)，真实 OAuth 待验证 |
| 其他允许镜像的 Git 服务 | 定时同步分支，网桥发送签名事件 | 本地 | 无 | 无 | [临时裸仓与网桥](bridge-verification.md) |

所有平台均为仅报告模式。表中“支持”表示适配器已提供对应操作，实际可用性取决于实例版本和令牌权限。OAuth 验证范围见[身份说明](foundation.md)。模型结果来自隔离测试的演示服务。

1. 在已有部署升级前备份 PostgreSQL。先运行新版本迁移，再启动匹配版本的 API 和 Worker。0005 扩展平台注册清单并记录 Gogs 钩子重建状态，0006 增加仅本地报告状态。
2. 将受信任的实例或网桥 HTTPS 根地址加入 API 和 Worker 的 `FORGE_ALLOWED_URLS`。将 `HOOK_BASE_URL` 设为该服务可访问的 ReviewHub 回调根地址，留空时使用 `PUBLIC_BASE_URL`。
3. 在“Git 实例”选择平台，输入地址与该实例的专用令牌。选取仓库并预检、安装钩子。Gogs 和网桥选择团队模式，开启至少一项 Commit 策略。
4. 在授权测试仓库推送文本变更。在“钩子与事件”核对验签结果，再按完整 SHA 查找评审报告。Gogs 不提供测试投递接口，必须真实推送。仅本地报告应为 `LOCAL_ONLY`，远端编号为空。

Gitee、Gogs、Gerrit、Bitbucket、Azure DevOps、Codeup、CODING 以及自建裸仓等，只要能向专用镜像账户提供完整的 Git 分支和对象，即可按[网桥部署说明](git-bridge.md)接入。网桥观察 `refs/heads/*` 的变化，无法代替 Gerrit 的评审引用、托管商的 PR 事件或连续两次同步之间已消失的短期分支。镜像抓取权限、同步时延、文件和历史上限均会影响覆盖范围。

## 客户端与服务端约定

会话接口 GET /api/v1/git-providers 返回 {total,items}，每项为 {provider,label,enabled,api,strict:false,oauth,personal,pull_requests,remote_status,verification,description,placeholder}。字段 verification 使用 live、contract 或 bridge，均只说明适配器的测试范围，实例实际权限以预检与投递为准。客户端展示返回的能力，不凭平台名推断。列表无需分页。

| provider | 名称 | 输入地址 | 范围 |
|---|---|---|---|
| gitea | Gitea | Git 实例根 URL | 保留现有流程 |
| gitlab | GitLab | Git 实例根 URL | 保留现有流程，契约验证 |
| github | GitHub / GitHub Enterprise Server | https://github.com 或自托管 Web 根 URL | Cloud 后端 API 固定 https://api.github.com，企业版同源 /api/v3。正式部署仅在管理员明确允许实例时可用 |
| forgejo | Forgejo | Git 实例根 URL | 按 Forgejo 兼容接口和签名处理 |
| gogs | Gogs | Gogs 实例根 URL | 使用 Gogs 令牌直连，团队仓库原生 Push 钩子与提交报告。oauth、personal、pull_requests、remote_status 均为 false。通过真实推送验证投递 |
| generic | 通用 Git（只读镜像） | 部署的网桥根 URL | 团队仓库，自动 Push 与提交报告。oauth、personal、pull_requests、remote_status 均为 false。无原生 PR、评论、审批、检查或合并放行 |

新原生接口缺少对应真实平台授权时明确标注“契约验证，待实例实测”。生产沿用 FORGE_ALLOWED_URLS，未列出的实例禁止接入，GitHub Cloud 另需显式允许 https://api.github.com。任何 Git 凭据禁止发送到任意重定向目标。所有 provider 的 strict 均为 false。不能拿合成的评论或状态当作远端成功。对未列出平台，用户选择 generic 并填写管理员部署的网桥地址和网桥令牌，不能将远端托管商的令牌给网桥。

## 通用 Git 网桥 v1

独立可选程序使用本机 Git 读取管理员指定的裸镜像，仅暴露如下受限的 Gitea 风格 REST 子集。API 无重定向，路径前缀 /api/v1，所有业务请求要求 Authorization: token <网桥专属随机令牌>。ID 为正整数，固定仓库路径 owner/repo，每实例一个授权边界。生产在受信内网 HTTPS 反代后运行。不得开放远程命令、任意仓库路径、下载或合并操作。

- GET /user → {id:1,login:"reviewhub-bridge"}，GET /version → {version:"reviewhub-git-bridge/1",protocol:"reviewhub-git-bridge/1"}，接入必须验证 protocol。
- GET /user/repos、GET /repositories/{numeric_id} 返回列表或单个仓库对象，至少含 id、full_name、default_branch、has_pull_requests:false、permissions:{admin:true,push:false}。admin 指网桥内订阅管理，不能推断 Git 写权限。其余业务路径均从 /repos/{owner}/{repo} 起算。所有列表按 page（从 1 起）及 limit 分页，超出范围返回空数组。
- GET /hooks、POST /hooks、PATCH /hooks/{id}、DELETE /hooks/{id}、POST /hooks/{id}/tests 使用现有 Gitea 钩子配置语义，type=gitea，events 仅 push。回读返回 id、type、config.url、active，不返回 secret。只向管理员指定的单一回调根地址下 /hooks/generic/{UUID} 投递，禁重定向。验签使用原始请求体 HMAC-SHA256 十六进制 X-Gitea-Signature、X-Gitea-Event: push、唯一且重试稳定的 X-Gitea-Delivery。正文为 {repository:{id},sender:{id:1},ref:"refs/heads/分支",before,after}。测试投递 before=after，不创建评审；订阅首次创建记录现有分支基线，新增、更新、强推和删除分支产生真实差异事件。失败重试及重启保留进度。
- GET /commits?sha={after}&not={before} 以新到旧顺序返回 [{sha}]，not 对于新分支省略，支持分页，忽略 Gitea 附加参数。GET /git/commits/{sha} 返回 {sha}。GET /git/commits/{sha}.diff 返回 UTF-8 unified diff，首行 diff --git，支持根提交。拒绝无效、缺失、超限、二进制和无法保证完整覆盖的内容。底层对象来自显式只读镜像，禁止在工作区执行源仓库代码。
- generic 的开放 PR 集合为空，不调用 PR 或远端状态 API。网桥不伪造原生回写。ReviewHub 的 PG 回写记录区分仅本地报告和实际平台投递。既有 API 不接受其他 provider 的签名冒充 generic。

## 网桥进程接口

从根目录执行 `python3 scripts/git-bridge.py --config <受保护的 JSON 文件>`，只需要 Python 3.11+ 和 Git。测试用配置结构如下，示例没有可用密钥。

```json
{
  "listen": "127.0.0.1",
  "port": 19090,
  "token": "<由部署者生成的至少32字节随机令牌>",
  "state_dir": "/private/reviewhub-bridge/state",
  "callback_base": "https://review.example.org",
  "poll_seconds": 5,
  "repositories": [
    {"id": 1, "path": "team/example", "git_dir": "/srv/mirrors/example.git", "default_branch": "main"}
  ]
}
```

回环测试允许 callback_base 为 http://127.0.0.1:端口。配置文件权限 0600，poll_seconds 允许 1 秒。网桥只读镜像；远端同步由管理员控制的独立镜像任务完成。严禁读取 ReviewHub 生产主密钥或仓库令牌。

协议参考 [Git 镜像](https://git-scm.com/docs/git-clone)、[提交集合](https://git-scm.com/docs/git-rev-list)、[差异](https://git-scm.com/docs/git-diff-tree)、[GitHub 钩子](https://docs.github.com/en/rest/repos/webhooks)、[GitHub 检查](https://docs.github.com/en/rest/commits/statuses) 和 [Forgejo 钩子](https://forgejo.org/docs/latest/user/repository/webhooks/)。
