# ReviewHub

ReviewHub 按仓库策略自动评审 Git 提交。在支持 PR 和回写的平台上，还可评审 PR 更新及合并前的变更、更新检查和汇总评论、申请一次性例外。实际合并由有权限的人在 Git 平台完成。

**当前保护级别为“仅报告，未强制保护”。** Gitea 1.25.3 的实验中，两个目标分支不同的 PR 可以看到同一源 SHA 上的成功状态。ReviewHub 将审批绑定到各自快照，并在无法证明原生候选隔离时拒绝发出成功检查。不要把本地 ALLOWED 当成平台强制放行，也不要直接把仅报告的上下文设为必需检查。见[原生合并实验](docs/forge.md#保护分支原生证据)。

## 开源协议

ReviewHub 采用 [MIT 许可证](LICENSE)。版权所有 © 2026 山东省云鹊网络科技有限公司。第三方依赖遵循各自的许可证。

## 本机演示

需要 Docker Engine、带 BuildKit 的 Compose 插件、Bash、OpenSSL、curl 和 jq。首次构建将下载镜像和 Rust、npm 依赖。所有命令从本目录执行。无需预装 Rust 或 Node 即可用容器启动。

```bash
bash scripts/demo.sh
```

脚本创建权限为 0600 的独立 `.env.demo`，启动包含两个 Worker 的 `reviewhub-demo` 项目，并运行冒烟检查。如果端口被占用，先用 `bash scripts/init-demo.sh` 生成配置，修改 WEB_PORT、PUBLIC_BASE_URL、GITEA_PORT、MAILPIT_PORT 后再启动。已有配置会复用。

1. 打开 [ReviewHub](http://127.0.0.1:18080)，使用测试邮箱注册，密码至少 12 字节。在 [Mailpit](http://127.0.0.1:18025) 收取 8 位验证码，验证后登录。没有默认密码。注册后可直接使用个人空间，协作时再创建或加入团队。
2. 在 [演示 Gitea](http://127.0.0.1:13000) 新建测试账号和带初始提交的仓库。准备单独的机器人账号，给它测试仓库管理权。创建可读用户信息、读写仓库、钩子、评论及检查的测试令牌。演示环境不要使用真实项目凭据。
3. 在“Git 实例”使用容器内部地址 `http://gitea:3000` 接入 Gitea。在“接入仓库”选择测试仓库，核对权限并安装钩子。“钩子与事件”中测试投递并核对最新验签时间。回调经 `http://web:8080` 进入，不能填浏览器的回环地址。
4. 为观察最小流程，在“三阶段策略”中选择仅最新提交，只开启代码质量智能体的 Commit 提示和 PR 必须通过。保存后用开发者账号在本地新分支提交文本变更，推送该分支并创建 PR。按新提交的 SHA 查看事件、评审记录、回写日志及 Gitea 原生 PR 评论。演示模型固定返回带演示标记的 PASS。默认矩阵包含需要既有报告的项目，缺少报告时会提示缺失或待复核。
5. 要测试例外，先配置 [Git OAuth 绑定](docs/foundation.md#oauth)，让申请人和审批人分别完成身份绑定和仓库授权。在策略中指定审批人。对存在明确必选失败的当前 PR，在单条新评论内提交以下三行。按机器人返回的申请编号和 SHA 由另一位指定审批人操作。只有上游确认实际合并后才会核销。完整规则见[评审与审批](docs/reviews.md)。

```text
/reviewhub request
原因：修复订单显示异常
补救计划：下一工作日补齐材料并关联工单 DEV-18
```

如果建库后立即安装钩子，Gitea 可能还会投递初始化时的 Push。建议在第 3 步之前等初始化完成。出现额外报告时，按 SHA 区分初始提交和实际变更，保留各自的结果。

演示环境的 Git 实例地址应精确填写 `http://gitea:3000`。Compose 通过 GITEA_PORT 设置浏览器的 OAuth 授权端口，默认跳转到 `http://127.0.0.1:13000`，服务端在内部网络完成换令牌和身份查询。生产实例需配置浏览器和服务端均可访问的 HTTPS 地址。

查看状态和停止演示时使用独立配置。普通 down 保留命名卷。

```bash
docker compose -p reviewhub-demo --env-file .env.demo -f compose.yaml -f deploy/demo.yaml --profile demo ps -a
docker compose -p reviewhub-demo --env-file .env.demo -f compose.yaml -f deploy/demo.yaml --profile demo down
```

## 开通企业 SaaS 和快捷登录

新安装和升级都默认关闭短信、GitHub 快捷登录与注册、SaaS 和支付宝收款。可以只开启需要的功能。正式部署的管理员初始化见下节「Linux 私有部署」。在本机演示中，用未注册的邮箱和仅自己可读的密码文件初始化首位管理员，密码至少 12 字节。命令只能成功一次。

```bash
docker compose -p reviewhub-demo --env-file .env.demo -f compose.yaml -f deploy/demo.yaml --profile demo exec -T api reviewhub init-admin owner@example.org < /secure/path/initial_password
```

演示项目的 API 和 Worker 位于隔离网络中。可以用 `http://mock-model:8000/v1`、模型标识 `demo`、空密钥和人工授予套餐来体验企业流程。不要录入真实云凭据或发起真实付款。

### 配置登录

系统管理员进入「系统运维 → 快捷登录与注册」(`/system`)。为阿里云短信填写专用 AccessKey、签名、模板编号和验证码变量。为 GitHub.com OAuth App 填写 Client ID 和 Client Secret，回调地址为 `PUBLIC_BASE_URL/api/v1/auth/github/callback`。快捷登录和仓库的 Git 实例授权相互独立。

两个渠道可以分别允许已绑定用户登录、允许新用户注册。首次建号还需全站开放注册。关闭渠道前请先让仅依赖该渠道的用户补绑邮箱并设置密码。详见[界面操作](docs/quick-ui.md)、[登录与绑定接口](docs/quick-login.md)、[阿里云短信](docs/sms.md)和 [GitHub 登录](docs/github-login.md)。

### 个人开发者

在左侧切换到「个人空间」，无需申请企业入驻。SaaS 开启时，「个人用量」显示独立的订单、充值和流水。自带密钥无需平台余额，按模型服务商的规则结算。在「个人用量 → 购买与续费」选购个人套餐，有效期内平台模型费用包含在套餐内，不自动续费。未购买或到期后按成功评审项从个人余额扣费。

本机演示使用模拟网关。在「资源管理」添加地址 `http://mock-model:8000/v1`，模型标识用 `demo`，自带密钥填随机测试值。仅对可信的本机模拟网关勾选「允许发送私有上下文」以评审测试仓库。在「智能体库」新建智能体，选择该模型并发布。接入仓库时在策略表下方添加此智能体，启用提交评审。无有效个人套餐且个人余额为零时默认只选取读取报告的规则。

### 管理套餐与收款

1. 部署者为 API 与 Worker 配置相同的受信模型地址。管理员进入「SaaS 管理」(`/system/saas`)，添加多个平台模型，设置默认模型和单价。在「套餐管理」(`/system/plans`) 切换「个人套餐」与「企业套餐」，分别设置名称、说明、价格、天数和上下架状态。企业套餐还可设置仓库上限、成员席位、自带模型权限和计费方式。
2. 如需自助购买，在「支付宝设置」配置直连商户应用 ID、商户 PID、应用私钥和支付宝公钥。核对公网通知地址 `PUBLIC_BASE_URL/api/v1/payments/alipay/notify`。浏览器回跳只刷新订单，权益由服务端核验通知或查单结果后发放。当前支持电脑网站一次性支付，不自动续费或退款。
3. **先评估现有空间，再开启 SaaS。** 开启后个人空间可直接接入仓库，购买个人套餐、按量使用平台模型或自带模型。未获权益的团队无法新增仓库或调用模型。团队所有者进入「企业中心」(`/company`) 申请入驻，一个团队对应一家企业。平台审核通过后，所有者可以购买套餐、续费和按量预充值。管理员也可直接授予套餐或单独调整某家的权益。关闭 SaaS 后已入驻企业仍受原权益约束。
4. 在智能体中分别选择平台模型或获准使用的企业自带模型。固定收费包含在套餐价格内。按量收费从余额按每个有效智能体结果扣费，通过、发现问题和需复核均计费。自动重试不重复扣款，超时和错误不扣款，独立试跑或手动重评会重新计费。企业自带模型由企业自行与上游结算。

详见[企业中心与管理操作](docs/saas-ui.md)、[企业权益](docs/companies.md)、[支付宝收款与对账](docs/alipay.md)、[多模型与计费](docs/model-billing.md)和 [SaaS 接口](docs/saas.md)。 也可直接查看[手机端套餐页](docs/screens/company-mobile.png)与[桌面账单页](docs/screens/ledger.png)。

## 选择 Git 平台

| 接入方式 | 在“Git 实例”填写 | 评审结果 |
|---|---|---|
| [Gogs 直连](docs/gogs.md) | Gogs 实例根地址与专用令牌 | 真实 Push 触发提交评审，在 ReviewHub 查看报告 |
| Gitea、GitLab、Forgejo | 对应实例根地址与专用令牌 | 提交和 PR 评审。评论与检查取决于版本及授权 |
| GitHub、GitHub Enterprise Server | `https://github.com` 或企业版 Web 根地址及专用令牌 | 提交和 PR 评审。云版和企业版使用不同的 API 地址 |
| 通用 Git | 管理员部署的只读[网桥](docs/git-bridge.md)根地址及网桥令牌 | 同步裸镜像，扫描分支变化，提交评审结果保存在 ReviewHub |

**接入 Gogs** 时，在生产配置中将实例 HTTPS 根地址加入 `FORGE_ALLOWED_URLS`，确保 Gogs 能访问 `HOOK_BASE_URL`。选择 Gogs，连接后选取有管理权限的团队仓库，安装推送钩子，配置 Commit 策略。推送一条文本变更，按提交 SHA 核对验签事件和报告。Gogs 无需额外网桥，暂不支持 OAuth、个人模式、PR 审批与远端检查。

Gitee、Bitbucket、Azure DevOps、Codeup、CODING、Gerrit 或自建 Git 服务可在允许只读镜像时使用通用 Git。同步间隔内多次推送可能合并为一次分支变化。原生 PR、评论和状态取决于各托管服务的接口，网桥只处理提交。各接入方式的验证范围见[平台清单](docs/git-platforms.md)。

## Linux 私有部署

准备 Docker 服务、Compose 插件、可用磁盘、镜像仓库和依赖源。配置对外 DNS、TLS 反向代理和 Git 到回调地址的网络。只将 Web 端口转发给外层网关。PostgreSQL 和 Redis 默认仅在 Compose 网络中可用。勿在生产环境加载演示覆盖文件或其凭据。

```bash
umask 077
cp .env.example .env
```

使用受保护的文件或密钥管理服务注入配置，勿将展开后的 Compose 配置写入日志。

| 配置 | 说明 |
|---|---|
| PUBLIC_BASE_URL、HOOK_BASE_URL | 浏览器实际 HTTPS 源；Git 可达的回调根地址可单独指定，留空沿用前者 |
| FORGE_ALLOWED_URLS | 受信任实例或网桥的 HTTPS 根地址，逗号分隔，留空拒绝接入。GitHub 云版需同时列出 `https://github.com,https://api.github.com` |
| APP_MASTER_KEY、SESSION_SECRET | 分别生成独立的 32 字节随机值，均写成 64 位十六进制文本，可分别使用 `openssl rand -hex 32`。保留与备份配套的密钥版本 |
| POSTGRES_PASSWORD、REDIS_PASSWORD | 为两个服务设置不同的随机密码。更改 .env 不会自动轮换已有数据库卷的密码 |
| SMTP_HOST、SMTP_PORT、SMTP_USER、SMTP_PASSWORD、SMTP_FROM | 配置真实邮件服务和发件人。生产要求 TLS，注册默认为 invite |
| MODEL_ALLOWED_URLS | API 与 Worker 使用相同的受信 OpenAI 兼容 HTTPS 网关列表，逗号分隔，按完整地址精确匹配，含 /v1。私有上下文默认关闭，授权后需同时开启 MODEL_ALLOW_PRIVATE 和所选模型的 allow_private |
| MODEL_BASE_URL、MODEL_API_KEY、MODEL_NAME | 自托管默认模型的三个配置，生产环境一起填写或全部留空。MODEL_BASE_URL 也属于受信地址。只用 SaaS 平台模型时可留空 |
| DB_POOL_SIZE、WORKER_CONCURRENCY | 默认每进程 16 条连接、每 Worker 4 个并发槽。1 API + 2 Worker 的连接池上限共 48 条，给维护和发布额外预留连接 |

```bash
docker compose config --quiet
docker compose up -d --build
docker compose ps -a
docker compose logs --tail=100 api worker
docker compose up -d --scale worker=2
bash scripts/smoke.sh http://127.0.0.1:8080
```

将初始密码放入宿主机受保护的文件，替换下方邮箱与文件路径。该命令只能成功一次。随后从配置的 HTTPS 地址登录。平台管理员登录后进入「平台概览」，负责全站运维、企业审核、套餐、模型和支付管理。请另用个人或企业账号接入仓库、配置智能体和评审策略。平台管理员无法访问仓库和评审详情。

```bash
docker compose exec -T api reviewhub init-admin owner@example.org < /run/secrets/reviewhub_initial_password
```

生产不提供合并机器人。Gitea 管理员应在授权测试仓库核验必需检查、分支过期限制、管理员绕过和同 SHA 多目标的行为。GitLab 管理员需单独核验流水线必须成功、外部状态关联的流水线、合并结果流水线或合并列车及版本授权。GitLab 目前只有本地 API 契约证据。

## 运行、恢复与升级

- `/health/live` 表示进程存活。`/health/ready` 校验 PG、迁移、Redis 和恢复暂停状态。Redis 运行中断时就绪探针返回 503，已验签且可落库的回调仍会进入 PG。不要用就绪探针直接切断所有钩子流量。
- 数据库迁移为 0001–0012。从 0006 升级时先停止写入和消费并备份，使用新版镜像执行 `docker compose run --rm migrate`，再启动配套的 API、Worker 和前端。0007–0009 增加快捷登录，0010–0012 增加企业、支付和模型结算。Redis 的 events、reviews、writebacks 流各使用 reviewhub-v1 消费组。PG 保存任务和审批，租约到期可接管。死信、积压、回写失败和原始评审结论分别查看。
- 在“系统运维”调整过期验证码、会话与 OAuth 临时状态的保留期，默认 7 天，可选 1–365 天。每分钟分批清理。缩短保留期不会延长凭据有效性，也不会清理报告、审批或审计。详见[保留期说明](docs/foundation.md#临时身份数据保留期)。
- 备份使用 `bash scripts/backup.sh backups/release-01`，需 gzip 和 shasum。加密保存转储，并在独立密钥库保留原配置和密钥。升级前记录镜像 ID、备份，停止写入和消费，构建新镜像，执行迁移后再启动和冒烟。
- 回退时仅在迁移及校验和兼容时切回旧镜像。否则在全新、独立的 `restore-*` 项目执行 `bash scripts/restore.sh backups/release-01`，保持暂停，先核对仓库、PR、快照、已发评论和审批，以及支付宝订单、企业权益、账本和未结算预留，再切换流量。详见[备份与受控恢复](docs/reviewhub.md#备份与受控恢复)。已验证带历史样本的 0004 → 0006 → 0012 迁移，未在生产库升级。
- 停止正式环境用 `docker compose down`。请保留数据库和 Redis 数据卷。

## 开发与验收

代码位于 [Rust 工作区](backend/Cargo.toml)、[Vue 前端](frontend/)、[迁移](backend/migrations/) 和 [部署文件](deploy/)。编译使用 Rust 1.101.0、Node 22.24 或本机验证使用的 Node 24.14。界面使用方法见[中文前端](docs/frontend.md)。[OpenAPI 文件](docs/openapi.json) 可供离线查看。API 可从运行中网关的 `/api/v1/openapi.json` 获取，也可以执行 `docker compose exec -T api reviewhub openapi`。生产运行时不依赖测试夹具。

```bash
bash scripts/test-all.sh
```

要在一次性 Compose 项目内复现两个真实 Gitea 仓库、OAuth 绑定、双 Worker、评论去重和远端检查，另运行 `python3 scripts/verify-demo.py`。该命令使用本地演示模型，结束后清理本轮资源。浏览器手动步骤见[演示与端到端验收](docs/demo-flow.md)。

完整测试还需 Git、Python 3.11 或更新版本、Docker、浏览器与 Rust 工具链。准备步骤和计数方式见[全量测试说明](docs/testing.md)。各模块的单独复现命令、通过范围和限制见[验收总表](docs/progress.md)、[身份与权限](docs/foundation.md)、[Git 平台](docs/forge.md)、[评审与审批](docs/reviews.md)、[运行与故障恢复](docs/reviewhub.md)及[技术决策](docs/decisions.md)。
