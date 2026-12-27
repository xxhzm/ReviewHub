# 通用 Git 只读镜像网桥

适合可以授权读取完整 Git 仓库的团队。管理员把选定仓库同步到专用裸镜像，网桥观察本地分支，ReviewHub 验签后按提交读取差异。用户在 ReviewHub 查看本地报告。协议见 [generic v1](git-platforms.md)，回归记录见[独立验收](bridge-verification.md)。

**仅报告，未强制保护。** 所有环境均为 `strict=false`。此模式不提供 OAuth、个人归属验证、PR、例外审批、原生评论、提交状态或合并放行。`permissions.admin` 仅表示能在网桥内管理订阅，`push=false`。事件的 `sender.id=1` 代表网桥，不能用于确认推送人身份。`LOCAL_ONLY` 不代表已把结果写到托管平台。

## 1. 分开配置两个进程

| 身份 | 可访问范围 |
|---|---|
| 同步账户 `reviewmirror` | 指定上游的只读凭据、专用镜像目录写权限。仅这个进程执行 fetch |
| 网桥账户 `reviewbridge` | 镜像组 `reviewgit` 的只读权限、专属配置和状态目录、ReviewHub 回调源。无需托管商凭据 |
| ReviewHub | 通过授权的 HTTPS 根 URL 和独立网桥令牌访问 v1。钩子签名密钥由 ReviewHub 按仓库生成 |

同一实例的令牌能列出全部配置仓库，访问其中已知完整提交 ID 的历史与文本差异，包括镜像中仍保留的旧对象，并能管理全部订阅。不要把不同授权边界的代码放在同一实例。隔离时分别配置令牌、源地址、状态目录、进程和文件权限。镜像及其本地元数据、可执行文件路径和系统证书库应由管理员控制，禁止接收外部上传的裸目录。不要使用共享对象池、工作区、浅仓库或 partial clone。

网桥需要 Linux 或 macOS、Python 3.11+ 标准库（包含 sqlite3）和支持目标对象格式的较新 Git。同步示例另需 Bash、系统常用命令和 Git HTTPS 或 OpenSSH 客户端。下文为 Linux 示例，路径与域名按实际部署替换。首次安装时由管理员创建两个独立系统用户及共享只读组，把两个用户加入 `reviewgit`。示例服务指定该组为运行组。

```sh
install -d -m 0755 /opt/reviewhub/scripts
install -m 0755 scripts/git-bridge.py scripts/git-mirror-sync.sh scripts/git-mirror-askpass.sh /opt/reviewhub/scripts/
install -d -o reviewmirror -g reviewgit -m 2750 /srv/reviewhub-mirrors
install -d -o reviewmirror -g reviewgit -m 0700 /etc/reviewhub-mirror/example
install -d -o reviewbridge -g reviewgit -m 0700 /etc/reviewhub-bridge /var/lib/reviewhub-bridge
```

## 2. 保持镜像更新

如果已有管理员维护并持续刷新的完整裸镜像，直接进入第 3 步。否则使用 [git-mirror-sync.sh](../scripts/git-mirror-sync.sh) 管理**新的专用目录**。同步程序只接受管理员在命令行或定时服务中设置的四项参数。网桥没有配置上游或触发同步的 API。

选择一种认证方式。凭据目录仅同步用户可读，权限 0700，文件 0600。使用密钥管理工具写入，避免将值放入 URL、命令参数、日志或版本库。

- HTTPS 使用 `username` 和 `password` 两个单行文件。按托管商要求填写用户名和仅有目标仓库读取权的令牌。脚本用独立 [GIT_ASKPASS](https://git-scm.com/docs/gitcredentials) 取值，禁用其他凭据助手和 HTTP 重定向，保留证书校验。内部 CA 可放在同目录 `ca.pem`。使用最终克隆地址，去除 URL 中的用户信息。
- SSH 使用专用无交互身份文件 `identity` 和经管理员独立核验的 `known_hosts`。非标准端口用 `[host]:port` 记录。采用 [OpenSSH](https://man.openbsd.org/ssh_config) 严格主机密钥检查、批处理和指定身份，不读取用户 SSH 配置或代理。只授权读取该仓库。按实例提供的地址填写 `ssh://user@host[:port]/path`，自建服务器要确认绝对路径语义。

以下命令二选一，使用同步账户执行。最后两个参数分别是上游对象格式（`sha1` 或 `sha256`）和绝对认证目录。示例同步工具的认证目录只接受英文字母、数字、点、下划线、斜线和连字符。

```sh
/opt/reviewhub/scripts/git-mirror-sync.sh https://git.example.org/team/example.git /srv/reviewhub-mirrors/example.git sha1 /etc/reviewhub-mirror/example
```

```sh
/opt/reviewhub/scripts/git-mirror-sync.sh ssh://git@git.example.org/team/example.git /srv/reviewhub-mirrors/example.git sha1 /etc/reviewhub-mirror/example
```

初次成功拉取后才建立正式目录。重复执行同一命令即可更新。程序核对本地裸仓配置和固定源标记，拒绝接管其他仓库或切换来源。按 [git fetch](https://git-scm.com/docs/git-fetch) 的 `--atomic --prune` 和 `+refs/heads/*:refs/heads/*` 更新所有可见分支，含强推、删除。没有 checkout、子模块拉取、自动维护、标签同步或远端写操作。临时失败时保留旧镜像，必须对同步失败、时延和磁盘用量告警。另行规划对象保留与维护，避免清理尚在投递及评审中的旧提交。

可使用 [systemd 定时器](../deploy/bridge/reviewhub-mirror.timer)。编辑配套[服务](../deploy/bridge/reviewhub-mirror.service)中的固定地址、路径、格式；URL 中的百分号在 systemd 单元中写为 `%%`。服务运行组需能将新对象共享给网桥。先单次成功，再按[定时器](https://www.freedesktop.org/software/systemd/man/latest/systemd.timer.html)每次结束约一分钟后重跑。多仓库可为每个源建立独立的 service 和 timer。

```sh
install -m 0644 deploy/bridge/reviewhub-mirror.{service,timer} /etc/systemd/system/
systemctl daemon-reload
systemctl start reviewhub-mirror.service
systemctl enable --now reviewhub-mirror.timer
systemctl list-timers reviewhub-mirror.timer
```

### 各类平台如何选择上游

下表仅用于定位管理员应取得的只读 Git 权限。没有对这些托管商进行外部授权实测。实际协议、地址、授权范围、网络和对象格式需在目标实例核对。平台只允许网页下载、缺少完整历史或不能向服务账户提供 Git 读取权限时，网桥不能补足这些条件。

| 来源 | 建议 |
|---|---|
| [GitHub / GHES](https://docs.github.com/en/authentication/connecting-to-github-with-ssh/managing-deploy-keys) | 可选仓库只读部署密钥。需要原生 PR 或状态时检查原生适配器的实测范围 |
| [Gitee](https://help.gitee.com/enterprise/code-manage/代码托管/代码仓库/git%20clone或下载代码) | 使用目标仓库公布的 Git 克隆地址和独立只读身份 |
| [Gogs](https://gogs.io/getting-started/introduction) | 可优先选择原生接入。无法安装原生钩子时，以该实例的 SSH 或 HTTPS Git 服务作为镜像上游 |
| [Azure DevOps / Azure Repos](https://learn.microsoft.com/en-us/azure/devops/repos/git/use-ssh-keys-to-authenticate) | 保留组织、项目、仓库完整路径，授予专用账号仓库读取权。仅在网桥中映射成两段本地别名 |
| [Bitbucket](https://support.atlassian.com/bitbucket-cloud/docs/set-up-repository-access-keys-on-linux/) | Cloud 可使用仓库访问密钥。自建版核对实例端口和路径 |
| [Codeup](https://help.aliyun.com/zh/yunxiao/user-guide/deployment-key-settings) 和 [CODING](https://coding.net/help/docs/repo/config/public-key.html) | 选只读部署密钥，保留上游多层路径，按仓库分配认证目录 |
| 自建裸 Git、GitLab、Forgejo、其他服务 | 任何管理员可持续同步的本地完整裸镜像都可作为数据源。示例同步脚本支持规范的 SSH 或 HTTPS Git 地址，其他传输方式由管理员单独维护 |

## 3. 启动网桥并接入

复制[配置模板](../deploy/bridge/config.example.json)。`token` 留空时程序拒绝启动。以网桥账户运行以下命令可生成新配置和 32 随机字节的十六进制令牌。使用独占创建避免意外轮换，随后在受保护的文件中调整域名、分支和镜像路径。

```sh
umask 077
python3 -c 'import json,secrets,sys
cfg=json.load(sys.stdin)
cfg["token"]=secrets.token_hex(32)
with open("/etc/reviewhub-bridge/config.json","x") as f:
    json.dump(cfg,f,indent=2)' < deploy/bridge/config.example.json
python3 scripts/git-bridge.py --config /etc/reviewhub-bridge/config.json
```

- `listen` 为 IPv4 地址，建议保持 `127.0.0.1`。配置文件归运行账户所有，权限 0600，状态目录独占，权限 0700。`repositories` 每个 `id` 固定且为正整数。`path` 是固定的 `owner/repo` 别名，不对应请求提供的磁盘路径。`git_dir` 必须是已有完整裸仓库的绝对路径。`default_branch` 不带 `refs/heads/` 前缀。
- `callback_base` 是网桥能访问的 ReviewHub HTTPS 源，与 ReviewHub 的 `HOOK_BASE_URL`（未设时为 `PUBLIC_BASE_URL`）完全一致。仅本机测试允许 `http://127.0.0.1:端口`。只投递至该源的 `/hooks/generic/{UUID}`，不跟随重定向。网桥与 ReviewHub 的容器回环地址不互通。
- 生产通过受信内网 HTTPS 反代暴露固定网桥源，如 `https://bridge.example.org`，只允许 ReviewHub 的 API 和 Worker 访问 `/api/v1/`。前置代理限制请求头、请求体、连接时长、速率和来源，透传 Authorization，不缓存、不记录凭据或 URL 查询。禁止直接将 Python [http.server](https://docs.python.org/3/library/http.server.html) 暴露给公网。
- 也可将[网桥服务](../deploy/bridge/reviewhub-bridge.service)安装到 `/etc/systemd/system/`，执行 `systemctl daemon-reload` 和 `systemctl enable --now reviewhub-bridge.service`。服务以只读方式挂载镜像，使用[独立状态目录](https://www.freedesktop.org/software/systemd/man/latest/systemd.exec.html)。不要同时运行手动进程和服务。
- 把网桥 HTTPS 根地址加入 ReviewHub 的 `FORGE_ALLOWED_URLS`，在“Git 实例”选择“通用 Git（只读镜像）”，填写网桥根地址与网桥令牌。选择团队仓库、预检、安装订阅，执行钩子测试后核对验签时间。配置 Commit 策略并在获授权测试仓库推送文本变更，按 SHA 查看评审和本地回写记录。不要向 ReviewHub 的 generic 入口提供托管商令牌。

## 4. 投递、恢复和边界

- 首次订阅记录现有分支基线。`poll_seconds` 范围 1–3600，每轮扫描结束后等待，另有上游同步延迟。仅读取 `refs/heads/`。两次观测之间的多次推送会合并为可见的首尾变化，短暂创建后删除或强推后恢复原值可能完全不可见。新分支按全可达历史计算，删除时 `after` 全零。测试事件 `before=after`，没有实际推送人或评审。
- 分支变化、随机投递 UUID、原始正文及新基线在一个 SQLite 事务落盘。按订阅顺序逐条投递，采用 [Gitea 头与 HMAC-SHA256](https://docs.gitea.com/usage/repository/webhooks/)。收到 2xx 后清除任务。失败从 2 秒指数退避至 300 秒，重启保留队列。确认落盘前退出可能重复投递，重试沿用 UUID 和正文。扫描失败或队列已满时保留旧基线并记录错误。监控 `journalctl -u reviewhub-bridge`，尤其是持续失败的队首。
- ReviewHub 的暂停会阻止新任务。网桥的 `PATCH active=false` 也可独立暂停扫描和投递，恢复时重建基线，保留暂停前的待发送事件。删除钩子同时清除未投递队列，已经发出的 HTTP 请求不能撤回。解除绑定时选择删除受管钩子，避免无接收端的重试。变更源、别名、仓库 ID 或回调源之前先清理相关订阅，防止旧订阅绑定新仓库。
- `bridge.sqlite` 包含订阅签名密钥，按凭据保护。单机单进程运行，停服后一并加密备份配置、状态和必要的历史对象。恢复时核对同一组仓库 ID、路径、对象格式及回调源。换网桥访问令牌需更新 ReviewHub 实例授权。不要把应用主密钥或上游密钥交给网桥。
- 每实例最多 128 个仓库、64 个钩子和 16384 条待投递事件，每仓库最多 4096 个分支且分支列表最多 1 MiB。HTTP 同时最多 8 个处理线程，正文上限 16 KiB，每次 Git 子进程限时 6 秒。列表默认 30 条，每页最多 100 条。[提交集合](https://git-scm.com/docs/git-rev-list)按拓扑顺序从新到旧，一次范围最多 1500 个提交，超限整次拒绝。
- [文本差异](https://git-scm.com/docs/git-diff-tree)根提交相对空树，合并相对第一父提交。禁用外部 diff、textconv、重命名检测、替换对象、Git 钩子及网络协议。全量校验[发生变化的新旧 blob](https://git-scm.com/docs/git-cat-file)，批次含元数据最多 8 MiB，最多 256 个变更条目，补丁最多 256 KiB。拒绝无差异、对象缺失、gitlink、类型切换、LFS 标准指针、非 UTF-8、包含 NUL 或 Git 标识的二进制差异。失败时不会把截断结果标记为完整。
