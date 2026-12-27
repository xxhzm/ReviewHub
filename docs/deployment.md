# ReviewHub 部署与平台管理

[返回项目首页](../README.md) · [Linux 私有化部署](#linux-私有化部署) · [接入真实模型](#接入真实模型) · [可选服务](#可选服务) · [运行与恢复](#运行与恢复) · [演示环境管理](#演示环境管理)

所有命令均在项目根目录执行。生产环境使用 `compose.yaml` 和独立的 `.env`。本机演示使用不同的 Compose 项目名、网络、数据卷和凭据。

## Linux 私有化部署

准备 Docker Engine、Compose 插件和足够的磁盘空间，确认构建环境能访问镜像仓库及依赖源。配置对外 DNS、TLS 反向代理和 Git 到回调地址的网络。只将 Web 端口转发给外层网关。PostgreSQL 和 Redis 默认仅在 Compose 网络中可用。勿在生产环境加载演示覆盖文件或其凭据。

```bash
umask 077
test -e .env || cp .env.example .env
```

参考 [配置模板](../.env.example) 填写 `.env`，或通过密钥管理服务注入配置。不要将密钥、展开的 Compose 配置或含凭据的日志提交到仓库。

| 配置 | 说明 |
|---|---|
| PUBLIC_BASE_URL、HOOK_BASE_URL | 浏览器实际 HTTPS 源。Git 可达的回调根地址可单独指定，留空沿用前者 |
| FORGE_ALLOWED_URLS | 受信任实例或网桥的 HTTPS 根地址，逗号分隔，留空拒绝接入。GitHub 云版需同时列出 `https://github.com,https://api.github.com` |
| APP_MASTER_KEY、SESSION_SECRET | 分别生成独立的 32 字节随机值，均写成 64 位十六进制文本，可分别使用 `openssl rand -hex 32`。保留与备份配套的密钥版本 |
| POSTGRES_PASSWORD、REDIS_PASSWORD | 为两个服务设置不同的随机密码。更改 .env 不会自动轮换已有数据库卷的密码 |
| SMTP_HOST、SMTP_PORT、SMTP_USER、SMTP_PASSWORD、SMTP_FROM | 配置真实邮件服务和发件人。生产要求 TLS，注册默认为 invite |
| MODEL_ALLOWED_URLS | API 与 Worker 使用相同的受信 OpenAI 兼容 HTTPS 网关列表，逗号分隔，按完整地址精确匹配，含 /v1。私有上下文默认关闭，授权后需同时开启 MODEL_ALLOW_PRIVATE 和所选模型的 allow_private |
| MODEL_BASE_URL、MODEL_API_KEY、MODEL_NAME | 自托管默认模型的三个配置，生产环境一起填写或全部留空。MODEL_BASE_URL 也属于受信地址。只用 SaaS 平台模型时可留空 |
| DB_POOL_SIZE、WORKER_CONCURRENCY | 默认每进程 16 条连接、每 Worker 4 个并发槽。1 API + 2 Worker 的连接池上限共 48 条，给维护和发布额外预留连接 |

### 启动与检查

完成配置后运行以下命令。若修改了 Web 监听端口，需同步替换检查地址中的 `8080`。

```bash
docker compose config --quiet
docker compose up -d --build
docker compose ps -a
docker compose logs --tail=100 api worker
docker compose up -d --scale worker=2
bash scripts/smoke.sh http://127.0.0.1:8080
```

### 初始化平台管理员

首次部署时，使用尚未注册的邮箱，密码至少 12 字节。将初始密码放入宿主机受保护的文件，替换下方邮箱与文件路径。该命令只能成功一次。随后从配置的 HTTPS 地址登录。平台管理员登录后进入「平台概览」，负责全站运维、企业审核、套餐、模型和支付管理。请另用个人或企业账号接入仓库、配置智能体和评审策略。平台管理员无法访问仓库和评审详情。

```bash
docker compose exec -T api reviewhub init-admin owner@example.org < /run/secrets/reviewhub_initial_password
```

### 核对仓库保护规则

ReviewHub 不执行合并。Gitea 管理员应在授权测试仓库核验必需检查、分支过期限制、管理员绕过和同 SHA 多目标的行为。GitLab 管理员需单独核验流水线必须成功、外部状态关联的流水线、合并结果流水线或合并列车及版本授权。GitLab 目前只有本地 API 契约证据。

## 接入真实模型

1. 确认网关支持 OpenAI 兼容的 `/chat/completions` 接口和 JSON 对象输出。将网关根地址（例如 `https://gateway.example.org/v1`）添加到 `MODEL_ALLOWED_URLS`。API 和所有 Worker 必须使用相同的配置。更新环境变量后，运行 `docker compose up -d` 使配置生效。
2. 选择模型来源。自托管默认模型由部署者配置 `MODEL_BASE_URL`、`MODEL_API_KEY` 和 `MODEL_NAME`。SaaS 平台模型由平台管理员在「平台模型」登记。自带模型由个人或获授权的团队在工作区的「资源管理」添加。
3. 先用不含敏感信息的样本试运行。发送私有上下文需要部署者设置 `MODEL_ALLOW_PRIVATE=true`，并在对应模型上启用「允许发送私有上下文」。只向已获授权的网关发送代码。
4. 在「智能体库」检查模型、指令和文件范围，试运行后发布版本。在「三阶段策略」绑定已发布的版本，向测试分支推送更新，按 SHA 核对结果、证据和模型用量。

演示环境只允许本地回环地址或模拟网关。真实网关的授权规则与费用计算详见[模型配置与计费](model-billing.md)。

## 可选服务

新安装默认关闭短信登录、GitHub 快捷登录、SaaS 和支付宝收款。平台管理员可以分别启用这些服务。

### 配置登录

平台管理员进入「系统运维 → 快捷登录与注册」(`/system`)。为阿里云短信填写专用 AccessKey、签名、模板编号和验证码变量。为 GitHub.com OAuth App 填写 Client ID 和 Client Secret，回调地址为 `PUBLIC_BASE_URL/api/v1/auth/github/callback`。快捷登录和仓库的 Git 实例授权相互独立。

两个渠道可以分别允许已绑定用户登录、允许新用户注册。首次建号还需全站开放注册。关闭渠道前请先让仅依赖该渠道的用户补绑邮箱并设置密码。详见[界面操作](quick-ui.md)、[登录与绑定接口](quick-login.md)、[阿里云短信](sms.md)和 [GitHub 登录](github-login.md)。

### 个人开发者

在左侧切换到「个人空间」，无需申请企业入驻。SaaS 开启时，「个人用量」显示独立的订单、充值和流水。自带密钥无需平台余额，按模型服务商的规则结算。在「个人用量 → 购买与续费」选购个人套餐，有效期内平台模型费用包含在套餐内，不自动续费。未购买或到期后按成功评审项从个人余额扣费。

**仅限本机演示。** 在个人空间的「资源管理」中添加地址 `http://mock-model:8000/v1`，模型标识用 `demo`，自带密钥填随机测试值。仅对可信的本机模拟网关勾选「允许发送私有上下文」以评审测试仓库。在「智能体库」新建智能体，选择该模型并发布。接入仓库时在策略表下方添加此智能体，启用提交评审。无有效个人套餐且个人余额为零时默认只选取读取报告的规则。

### 管理套餐与收款

1. 部署者为 API 与 Worker 配置相同的受信模型地址。管理员进入「平台模型」(`/system/models`)，添加模型，设置默认模型和单价。在「套餐管理」(`/system/plans`) 切换「个人套餐」与「企业套餐」，分别设置名称、说明、价格、天数和上下架状态。企业套餐还可设置仓库上限、成员席位、自带模型权限和计费方式。
2. 如需自助购买，在「支付宝设置」配置直连商户应用 ID、商户 PID、应用私钥和支付宝公钥。核对公网通知地址 `PUBLIC_BASE_URL/api/v1/payments/alipay/notify`。浏览器回跳只刷新订单，权益由服务端核验通知或查单结果后发放。当前支持电脑网站一次性支付，不自动续费或退款。
3. **先评估现有空间，再进入「SaaS 管理」(`/system/saas`) 开启服务。** 开启后个人空间可直接接入仓库，购买个人套餐、按量使用平台模型或自带模型。未获权益的团队无法新增仓库或调用模型。团队所有者进入「企业中心」(`/company`) 申请入驻，一个团队对应一家企业。平台审核通过后，所有者可以购买套餐、续费和按量预充值。管理员也可直接授予套餐或单独调整某家的权益。关闭 SaaS 后已入驻企业仍受原权益约束。
4. 在智能体中分别选择平台模型或获准使用的企业自带模型。固定收费包含在套餐价格内。按量收费从余额按每个有效智能体结果扣费，通过、发现问题和需复核均计费。自动重试不重复扣款，超时和错误不扣款，独立试跑或手动重评会重新计费。企业自带模型由企业自行与上游结算。

详见[企业中心与管理操作](saas-ui.md)、[企业权益](companies.md)、[支付宝收款与对账](alipay.md)、[多模型与计费](model-billing.md)和 [SaaS 接口](saas.md)。也可直接查看[手机端套餐页](screens/company-mobile.png)与[桌面账单页](screens/ledger.png)。

## 运行与恢复

- `/health/live` 表示进程存活。`/health/ready` 校验 PostgreSQL、迁移、Redis 和恢复暂停状态。Redis 运行中断时就绪探针返回 503，已验签且可落库的回调仍会进入 PostgreSQL。不要用就绪探针直接切断所有钩子流量。
- 当前[数据库迁移](../backend/migrations/)为 0001–0014。从 0006 升级时先停止写入和消费并备份，使用新版镜像执行 `docker compose run --rm migrate`，再启动配套的 API、Worker 和前端。0007–0009 增加快捷登录，0010–0012 增加企业、支付和模型结算，0013–0014 增加个人空间并区分个人套餐与企业套餐。
- Redis 的 `events`、`reviews`、`writebacks` 流各使用 reviewhub-v1 消费组。PostgreSQL 保存任务和审批，租约到期可接管。死信、积压、回写失败和原始评审结论分别查看。
- 在「系统运维」调整过期验证码、会话与 OAuth 临时状态的保留期，默认 7 天，可选 1–365 天。每分钟分批清理。缩短保留期不会延长凭据有效性，也不会清理报告、审批或审计。详见[保留期说明](foundation.md#临时身份数据保留期)。
- 备份使用 `bash scripts/backup.sh backups/release-01`，需 gzip 和 shasum。加密保存转储，并在独立密钥库保留原配置和密钥。升级前记录镜像 ID、备份，停止写入和消费，构建新镜像，执行迁移后再启动和冒烟。
- 回退时仅在迁移及校验和兼容时切回旧镜像。否则在全新、独立的 `restore-*` 项目执行 `bash scripts/restore.sh backups/release-01`，保持暂停，先核对仓库、PR、快照、已发评论和审批，以及支付宝订单、企业权益、账本和未结算预留，再切换流量。详见[备份与受控恢复](reviewhub.md#备份与受控恢复)。已验证带历史样本的 0004 → 0006 → 0012 迁移，未在生产库升级。
- 停止正式环境用 `docker compose down`。请保留数据库和 Redis 数据卷。

## 演示环境管理

按照[快速开始](../README.md#快速开始)启动演示。使用未注册的邮箱和仅自己可读的密码文件初始化首位管理员，密码至少 12 字节。命令只能成功一次。

```bash
docker compose -p reviewhub-demo --env-file .env.demo -f compose.yaml -f deploy/demo.yaml --profile demo exec -T api reviewhub init-admin owner@example.org < /secure/path/initial_password
```

演示项目的 API 和 Worker 位于隔离网络中。可以用 `http://mock-model:8000/v1`、模型标识 `demo`、空密钥和人工授予套餐来体验企业流程。不要录入真实云凭据或发起真实付款。

### 验证例外审批

要测试例外，先配置 [Git OAuth 绑定](foundation.md#oauth)，让申请人和审批人分别完成身份绑定和仓库授权。在策略中指定审批人。对存在明确必选失败的当前 PR，在单条新评论内提交以下三行。按机器人返回的申请编号和 SHA 由另一位指定审批人操作。只有上游确认实际合并后才会核销。完整规则见[评审与审批](reviews.md)。

```text
/reviewhub request
原因：修复订单显示异常
补救计划：下一工作日补齐材料并关联工单 DEV-18
```
