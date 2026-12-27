# ReviewHub 运行与恢复

本页负责 M1 启动、M2 队列、M6 部署与恢复。账号、Git 和评审字段分别见 [foundation](foundation.md)、[forge](forge.md)、[reviews](reviews.md)。所有命令从仓库根目录运行。测试用本项目独立创建的 Linux/arm64 容器，宿主机 macOS。没有接入生产服务。

## 给前端和运维的接口

同源请求使用浏览器会话。接口默认 JSON，状态可轮询。网关与应用请求体上限 2 MiB，应用超时 90 秒。错误有 `code/message/trace_id`，响应头含 `x-trace-id`。Nginx 在转发前拒绝的超限请求可能为 HTML。

| 方法与路径 | 权限与示例 |
|---|---|
| GET /health/live | 无会话，200 `{"live":true}` |
| GET /health/ready | 无会话，200 `{"ready":true,"postgres":true,"migrations":true,"redis":true,"paused":false}`。PG、迁移校验、Redis 任一失败或恢复暂停时 503，仍返回各项状态。PG 不可达时按暂停处理。 |
| GET /api/v1/openapi.json | 合并三个模块与运行端点。也可运行 `reviewhub openapi` 导出，不需要数据库。 |
| GET /api/v1/system/overview | 仅平台管理员。返回有效账号、团队、入驻及待审企业、活跃仓库、近 24 小时评审、已启用的平台模型及套餐数量和 SaaS 开关状态。 |
| GET /api/v1/metrics | 系统管理员。示例 `{"queue":[{"kind":"events","status":"sent","count":1,"oldest_seconds":10}],"streams":{"events":1,"reviews":0,"writebacks":0,"dead":0},"postgres_bytes":12345678,"pool_size":5,"pool_idle":4}`。streams 不可用为 null。PG 大小和池状态是当前数据库和当前 API 进程的数据，卷可用空间需在宿主机另行监控。 |
| GET /api/v1/repos/{rid}/dead-letters?page=1&page_size=20 | 仓库 manage 权限，最多 100 行。响应 `{"total":1,"items":[{"id":"…","kind":"writebacks","attempt":4,"last_error":"processing_failed","trace_id":"…","updated_at":"2026-12-26T17:00:00Z"}]}`，省略载荷。 |
| POST /api/v1/repos/{rid}/dead-letters/{id}/retry | 活跃仓库管理者，需提交最近读取的 `{"attempt":4}`，成功 `{"id":"…","status":"pending"}`。过期状态 409。仅恢复现有任务，记录 queue.retry 审计，不接受外部 URL。 |

变更可使用 `Idempotency-Key`，每个独立操作生成新 UUID。PG 按会话 cookie 摘要和键摘要占位，认证前采用匿名作用域。以带密钥摘要校验方法、URI 和原始 body。并发、重复或更换内容都返回 409，已完成的同内容请求带 `idempotency-original-status`，客户端应查询最新状态。保护期约 24 小时，异常中断可能只有占位，须先查业务结果再决定是否换键。不会重放旧会话或缓存敏感响应。Webhook 另按平台投递标识去重。常见错误 401 重新登录、403 无权、409 状态变化、429 限流、503 服务暂停或依赖异常。

## 首次启动与环境隔离

需要 Docker Engine、Compose 插件及 BuildKit，Bash、OpenSSL、curl、jq、gzip、shasum。队列脚本另需 Python 3、Rust 1.101.0。Linux 应确认 Docker 服务、磁盘、DNS、Docker Hub、Rust 和 npm 注册表可达。首次构建下载依赖，已有镜像可离线启动。

演示命令为 `bash scripts/demo.sh`。首次创建权限 0600 的 `.env.demo`，再使用独立项目 reviewhub-demo、独立命名卷、两个 Worker、单独覆盖文件和 demo profile。端口冲突时先执行 `bash scripts/init-demo.sh`，编辑该文件的三个浏览器端口，PUBLIC_BASE_URL 与 WEB_PORT 同步修改。后续命令用 `docker compose --env-file .env.demo ps` 或 `docker compose --env-file .env.demo down`。演示参数默认如下。

| 使用方 | 地址与操作 |
|---|---|
| 浏览器 | http://127.0.0.1:18080 注册新邮箱，密码至少 12 字节。在 http://127.0.0.1:18025 查验证码，验证后登录。没有默认密码。 |
| 测试 Git 用户 | http://127.0.0.1:13000 只创建测试用户和授权测试仓库，勿输入真实令牌。 |
| API / Worker | Git 实例地址 `http://gitea:3000`，邮件 `mailpit:1025`，模型 `http://mock-model:8000/v1`。演示模型只对测试输入返回标记为演示的固定 PASS。 |
| Gitea 回调 | `http://web:8080/hooks/…` 经过 Nginx。浏览器端口不用于容器间通信。 |

演示的 API、Worker、PG、Redis、模型只接内部网络。Web、Gitea、Mailpit 另接 browser 网络并仅向回环发布端口。基础 compose.yaml 固定 prod，不含这三个演示服务，单独指定 --profile demo 也不会注入它们。不要在生产加载 deploy/demo.yaml。生产部署步骤如下。

~~~bash
umask 077
cp .env.example .env
# 用受保护的配置源填好 .env，勿将含机密的完整 config 或 inspect 输出写入日志
docker compose config --quiet
docker compose up -d --build
docker compose ps -a
docker compose logs --tail=100 api worker
docker compose up -d --scale worker=2
bash scripts/smoke.sh http://127.0.0.1:8080
# 由受保护的文件描述符注入一次性管理员密码，勿放在命令参数或仓库
docker compose exec -T api reviewhub init-admin owner@example.org < /run/secrets/reviewhub_initial_password
~~~

* 应用主密钥和会话密钥各为独立随机 32 字节的十六进制文本。由密钥管理系统生成和托管。设置独立 POSTGRES_PASSWORD、REDIS_PASSWORD。POSTGRES_DB/USER 是首次初始化值，修改环境不会轮换已有卷内的密码。默认 DB_HOST/PORT 与 REDIS_HOST/PORT 分别使用 postgres:5432、redis:6379，不映射宿主端口。REDIS_KEY_PREFIX 按环境隔离。
* 外层 TLS 代理指向 WEB_BIND:WEB_PORT，默认 127.0.0.1:8080。PUBLIC_BASE_URL 设为浏览器实际 HTTPS 源，无路径。HOOK_BASE_URL 是 Git 可达的 HTTPS 回调根，空值沿用前者。FORGE_ALLOWED_URLS 为逗号分隔的受信 HTTPS 实例根。Git 凭据由各空间配置。生产拒绝 HTTP 和演示模型主机。
* REGISTRATION_MODE 可为 invite 或 open。生产配置 SMTP_HOST、SMTP_PORT（默认 587）、SMTP_USER、SMTP_PASSWORD、SMTP_FROM。MODEL_BASE_URL（含 /v1）、MODEL_API_KEY、MODEL_NAME 可整组留空或配置为自托管默认模型。API、Worker 的 MODEL_ALLOWED_URLS 需一致。MODEL_ALLOW_PRIVATE 默认 false，私有内容对外发送还需模型授权。EXCEPTION_TTL_HOURS 为 1–24。详见[多模型与计费](model-billing.md)。
* 每个进程独立连接池，DB_POOL_SIZE 默认 16，至少为 WORKER_CONCURRENCY × 2 + 2。一个 API 加两个 Worker 最多 48 条常驻池连接，另给迁移、备份、运维和并行发布留余量。并发默认每副本 4，TASK_TIMEOUT_SECONDS 默认 120。MAX_RETRIES 为 0–3。启动时 PG 迁移必须成功，Redis 必须通过 Compose 健康检查。Webhook 转发不依赖 ready 状态，以便运行中 Redis 中断时继续入库。
* 升级前先备份和记录镜像 ID。停止入口和消费者，构建新镜像，运行 `docker compose run --rm --no-deps migrate`，再 `docker compose up -d --no-build` 并 smoke。旧应用仅在数据库版本和校验和兼容时可直接回退，否则对隔离的新卷恢复同版本备份，完成对账后切换入口。首次发布没有已交付的前一版可用于真实跨版本升级验证。
* 普通停止用 `docker compose down`，不要附加删除卷选项。API 收到 TERM/INT 后停止调度并排空请求，Worker 停止领取，最多等待 20 秒，剩余任务靠租约到期回收。Compose 停机宽限 100 秒。

## 队列与诊断

`build.rs` 跟踪共享迁移目录，SQLx 内嵌 0001–0012，之后在事务级 advisory lock 内执行幂等的 `src/runtime.sql`，安装恢复开关、请求占位和重试元数据。API/Worker 校验已应用版本和校验和。Redis 使用 AOF、noeviction。三条流为 `<prefix>:stream:events|reviews|writebacks`，每条一个 reviewhub-v1 消费组。仅传 id、kind、version、trace_id。死信通知放在 stream:dead，处理状态与脱敏错误以 PG 为准。

1. API 每 250 ms 批取至多 64 项。通过 [PostgreSQL 行锁](https://www.postgresql.org/docs/16/sql-select.html) 和 SKIP LOCKED 短租约竞争。PG 提交后再 XADD，发送中断 15 秒、已发未领 60 秒、执行租约过期后补发。单例记录控制每分钟 reviews::reconcile。
2. 每个并发槽用独立阻塞读、确认连接，PG 每 10 秒续租 30 秒。消费者以状态和递增 attempt 竞争，业务发布前由 foundation::fence 锁定有效代次。业务提交且 PG 已确认完成或重试状态才 XACK，只 XDEL 本消费组刚确认的具体条目，不按长度裁剪积压。每 3 秒轮询 [XAUTOCLAIM](https://redis.io/docs/latest/commands/xautoclaim/) 接管超时 pending。断线重连并补建消费组。
3. 暂时失败按指数退避加随机抖动，遇到适配层传来的 Retry-After 秒数时至少等待相应时间。永久错误、租约连续过期超限或超过重试预算进入 dead。手工重放保留递增 attempt，通过 retry_base 重置本轮预算。死信流属于通知记录，须监控容量。远端写入后进程崩溃的去重依赖 forge 的远端标记对账。
4. 每分钟每个回调端点上限 1200 次，认证入口每个对端 600 次，模型测试每个对端 120 次，每仓库评审任务 300 次。反代场景对端为网关，账号级计数由 foundation 另行执行。Redis 不可用时认证和模型准入保守失败，已签名钩子仍走 PG 验签与去重。查看结构化日志中的 trace_id、task_id、repo_id、stage、attempt、elapsed_ms 和脱敏分类。
5. 监控 queue 积压与 oldest_seconds、pool_idle、postgres_bytes、磁盘和 Redis AOF 容量。示例 `docker compose exec -T postgres df -h /var/lib/postgresql/data`。查看组时执行 `docker compose exec -T redis sh -c 'export REDISCLI_AUTH="$REDIS_PASSWORD"; redis-cli XINFO GROUPS reviewhub:prod:stream:events'`。演示需使用对应项目及前缀。

## 备份与受控恢复

知识文档、报告、审计、加密后的凭据引用都在 PostgreSQL 中。备份包含一致性逻辑转储、非敏感设置、镜像引用与 SHA-256 校验清单。转储可能含私有数据，须加密归档并限制访问。受保护的原始配置和匹配版本的主密钥、会话密钥、数据库、Redis、SMTP、模型凭据需另存密钥库。恢复前在目标环境注入，核对版本。Redis 可由 PG 重建，不复制其历史队列。独立 Git 平台和演示邮件箱不属于 ReviewHub 数据库备份。

~~~bash
bash scripts/backup.sh backups/release-01
# 目标应为隔离主机或项目，使用独立 PG 和 Redis，切勿配置为生产地址
export COMPOSE_PROJECT_NAME=restore-drill01
bash scripts/restore.sh backups/release-01
docker compose build migrate
docker compose run --rm --no-deps migrate
# 在下面的人工核对完成前保持暂停
docker compose run --rm --no-deps migrate resume --reconciled
docker compose up -d --build --scale worker=2
~~~

仅恢复可信备份。脚本拒绝非 restore-* 项目、运行中的应用和非空目标库。事务中同时导入转储和设置 paused，重复迁移不会清掉暂停标志。对照源备份核查计数、抽查报告、密钥解密和不可变审计。通过只读方式核实每个待办对应的远端 PR 状态、head/base、策略、机器人评论标记与远端 ID、必需检查及例外有效性。若已启用 SaaS，请按商户单号、交易号和实付金额核对备份时间点至停机间的[支付宝订单](alipay.md)、企业到期日与[余额流水](model-billing.md)，检查在途模型预留、已执行任务和退役的凭据配置。恢复旧备份可能遗漏后续支付或撤权。对缺失或冲突项保持暂停并逐条处理。确认旧实例已停止写入、目标 Redis 为空、地址和凭据已切换后才执行 resume。该参数表示人工确认，不自动代替 Git 对账。运行中紧急暂停可用 `docker compose exec -T api reviewhub pause`，仍应停止应用并等待在途外部请求结束。

## 实测记录

2026-12-27，Docker Engine 29.2.1、Compose v5.1.0。使用镜像 digest 锁定 PostgreSQL 16.16、Redis 7.2.17、Gitea 1.25.3 rootless、Mailpit 1.27.8、Python 3.13.18、Node 22.24.0、Nginx unprivileged 1.28.2。Rust 引导镜像自带 1.100.1，构建安装并实测 1.101.0 minimal。镜像摘要完整列于 compose.yaml、deploy/demo.yaml、backend/Dockerfile 和 deploy/web.Dockerfile。API 运行 UID 10001，Nginx UID 101。首次 Rust 下载曾因 TLS 不稳定失败，调整为带下载缓存的最小工具链后发布镜像构建通过。

| 编号 | 实际命令与证据 | 结论 |
|---|---|---|
| A01 | `docker compose config --quiet`、隔离演示项目 `up --build --wait -d --scale worker=2`、`bash scripts/smoke.sh <回环地址>`。迁移 1、2、3 全部 success，migrate 退出 0。Web、API、PG、Redis、Gitea、Mailpit、mock-model 健康，两 Worker 运行。通过邮件注册验证登录、创建空间、重复写返回 409、退出。down 后 --no-build 重启，smoke 再通过，账号计数为 1。 | 通过。前端在并行开发阶段构建，未据此认定页面全部完成。 |
| A20 | `bash scripts/test-queue.sh` 实际启动随机回环 PG 和 Redis，双迁移并发后重复迁移。仅删除本次随机前缀的一条流，模拟已发 65 秒，PG 补投。中止执行中的 Tokio Worker，等待真实租约过期，第二次尝试完成。暂停 Redis 时同一签名评论钩子两次 HTTP 202（417、410 ms），落库一条、重复计数 1，ready 503。重启 Redis 后 ready 恢复，events 一次完成，TERM 正常退出。 | 通过。两次降级样本不构成压力测试。 |
| A21 | 同脚本中两个调度器共发一条，两个消费者竞争仅一个获得租约。旧任务 fence 和终态更新失败，4.1 秒任务跨 3 秒测试租约只执行一次。正常、补发、中断恢复三项各产生一次测试表副作用。失败任务按测试预算两次后死信，手动重放和重复请求只有一次审计。单独检查实际 Compose 消费组 8 个消费者、pending 0、lag 0。 | 队列部分通过。副作用表替身只验证队列和事务围栏。真实评论、并发审批与撤销分别见 forge、reviews 验证。 |
| A23 | `bash scripts/test-restore.sh` 用随机源和目标 Compose 项目，带数据停机重启、复跑迁移、转储、校验、隔离导入、启动 API 与双 Worker、复跑迁移。账号、仓库、策略、FAIL 报告、审计、知识文档各一条，待回写一条且 attempt 0，paused=true、ready 非成功。 | 通过。没有连接生产 Git，解除暂停前对账由运维执行。 |

`cargo fmt -p reviewhub -- --check`、`cargo clippy --locked -p reviewhub --all-targets --no-deps -- -D warnings` 通过。`cargo test --locked -p reviewhub` 默认一项通过、一项忽略。后者由 test-queue.sh 明确以 --ignored 执行，一项通过，依赖失败会非零退出。Docker 真实执行 `cargo build --locked --release --bin reviewhub`、`npm ci`、`npm run build`；前端有大分块告警。Gitea 容器可通过 web:8080 访问就绪探针。生产 HTTP 公共地址和缺失 SMTP 配置均已验证启动失败。完整生产配置、原生 Git 合并和真实模型不在本次运行端验证范围内。
