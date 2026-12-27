# ReviewHub 全量验收

从仓库根目录运行。无需预先创建数据库、填写 .env、启动演示项目或提供 Git 令牌。

```bash
bash scripts/test-all.sh
```

## 环境

- Linux 使用本机 Docker Engine 和 Compose 插件，macOS 使用 Docker Desktop。需要本地 Unix socket、BuildKit、可用的容器暂停功能、可执行的临时目录，以及足够容纳两套 Rust 构建产物和容器构建缓存的磁盘空间。不要指向远程 Docker。
- 安装 Bash、Git、Python 3.11 或更新版本、curl、jq、openssl、shasum、gzip、Node.js 和 npm。CI 采用 Ubuntu 24.04 和 Node.js 22.24.0。本机用 Node.js 24.14.0、npm 11.20.0。
- 安装 rustup 和宿主机编译工具。工具链由 [rust-toolchain.toml](../backend/rust-toolchain.toml) 锁定到 1.101.0，含 rustfmt 和 Clippy。脚本优先使用仓库已有的 `.local/cargo` 和 `.local/rustup`，也支持标准用户安装。首次执行需要能访问 Rust、npm、Docker 和浏览器依赖源。
- 浏览器配置优先使用 macOS 默认路径的 Chrome。其他环境调用锁定版本 Playwright 的 `install chromium`。GitHub Actions 另装 Linux 系统库。本地 Linux 需先备齐 Chromium 运行库。

## 覆盖范围与统计

[验收工作流](../.github/workflows/acceptance.yml) 执行同一入口。终端和 GitHub Step Summary 均输出逐阶段结果。读取 Rust libtest 每个实际结果行及 Playwright JSON 的统计，列出默认忽略用例及补跑结果、浏览器跳过和重试后成功项。把实际执行的 Rust、网桥 unittest 和 Playwright 用例计入通过或失败数。构建、恢复、性能门槛和外层脚本按阶段单列，压测样本不计为测试用例。

| 阶段 | 条件和证据 |
| --- | --- |
| 历史数据库升级 | [test-git-upgrade.sh](../scripts/test-git-upgrade.sh) 在无网络的临时 PostgreSQL 中从带数据的 0004 依次升级至 0006、0012。检查原团队、钩子、失败结论、远端编号、本地报告、默认关闭的渠道及空账本。 |
| Gogs | [gogs-verify.py](../scripts/gogs-verify.py) 下载并校验固定版本 Gogs 0.13.3 的官方发布包，支持 macOS arm64、amd64 和 Linux amd64。临时 Gogs、PostgreSQL、Redis 和 ReviewHub 检查私有仓库推送、重绑和仅本地报告。独立运行时可以用 `--archive` 指定已下载的官方 ZIP。 |
| 通用 Git | [网桥单测](../tests/fixtures/bridge/test_bridge.py) 使用临时裸仓。[网桥联调](../scripts/verify-bridge.py) 使用本地已缓存的 PostgreSQL、Redis 固定镜像、临时网桥和演示模型。需要可用的 Git 命令行。 |
| Rust | 在 backend 依次执行 `cargo fmt --all -- --check`、`cargo clippy --locked --workspace --all-targets -- -D warnings`、`cargo test --locked --workspace`、`cargo build --locked --release --bin reviewhub` 和 `./target/release/reviewhub --help`。另构建浏览器测试所需的 debug 二进制。 |
| Foundation | [isolated.sh](../backend/crates/foundation/tests/isolated.sh) 单独运行 `identity_authorization_and_fencing`，使用临时 PG、Redis、SMTP 和 OAuth 测试服务，覆盖登录、授权隔离、事务围栏。 |
| 短信与 GitHub | [sms.sh](../backend/crates/foundation/tests/sms.sh) 和 [github.sh](../backend/crates/foundation/tests/github.sh) 分别补跑数据库集成测试。回环服务接收短信签名请求、处理 GitHub 回调，验证开关、注册、绑定、撤销和并发。 |
| 企业与支付 | [企业测试](../scripts/verify-companies.py) 覆盖入驻、撤权、授权和套餐版本。[支付测试](../scripts/verify-alipay.py) 使用临时密钥、本地签名通知和回环查单，覆盖订单幂等、金额与商户校验、冲突和事务回滚。 |
| 模型与跨模块结算 | [模型测试](../scripts/verify-models.py) 以两个本地网关测试按项选模、自带授权、预留和 Worker 接管。[联合回归](../scripts/verify-saas.py) 通过订单购买和充值、触发 Git 评审、核对扣款与流水，并发争用仓库和席位。 |
| 保留期限 | [retention_scheduler.sh](../backend/crates/foundation/tests/retention_scheduler.sh) 在隔离环境运行两个 API，跨两个调度周期检查保留期和有效期边界。此项单列为阶段，不计入 Rust 或浏览器用例数。 |
| Forge | [forge-probe.py](../scripts/forge-probe.py) 设置 `FORGE_INTEGRATION=1`，在临时 Gitea 仓库验证签名回调、根提交差异、25 提交 Push、PR、保护规则、评论和检查幂等，并执行 `api::live::live_gitea`。GitLab 仅为契约测试。 |
| Reviews | [integration.py](../tests/fixtures/reviews/integration.py) 执行 `workflow`。本机 Gitea、PG、Redis 和模型替身验证策略、评审、审批及回写，业务任务由测试驱动。 |
| 队列 | [test-queue.sh](../scripts/test-queue.sh) 执行 `queue::tests::two_workers_recover`，覆盖并发迁移、双消费者争抢、租约、任务中断、Redis 暂停、重启与流丢失。另启动 API 和 Worker 进程验证 CLI、健康和降级收件。 |
| 恢复 | [test-restore.sh](../scripts/test-restore.sh) 构建后端镜像，在随机 Compose 源项目验证重启、备份，再恢复到新项目，核对记录与暂停状态。 |
| Webhook | 使用同一个 release 二进制重复迁移、启动 API 和 Worker，校验健康和 Redis 消费者。独立测量入库，方法见下节。 |
| 前端 | 在临时副本按 package-lock.json 运行 `npm ci`、`npm run typecheck`、`npm run build`、`npm run test:e2e -- --reporter=json`。[浏览器夹具](../frontend/e2e/isolated.py) 自建数据库、缓存、Gitea、Mailpit、模型替身、API、Worker 和 Vite Preview。 |

缺少工具、源码、锁文件或 Docker 时直接报错。开始执行后，某一阶段失败仍会运行其余独立阶段，结束时返回非零。数据库失败、零用例、未补跑的 Rust 忽略项、无效的 Playwright 报告、测试失败或任一子命令失败均不会被计为验收成功。原始浏览器错误、容器命令和请求上下文可能包含临时凭据，日志只在私有临时目录中处理，结束时删除，不上传原始报告。

## 单独复验快捷登录与企业入驻

在项目根目录构建调试二进制，沿用上文的本机 Docker 环境。先准备 Compose 指定的 PostgreSQL 和 Redis 镜像。该脚本独立运行，不计入统一脚本的用例数。

```bash
(cd backend && cargo build --locked --bin reviewhub)
python3 -B scripts/verify-onboarding.py
```

[入驻联调](../scripts/verify-onboarding.py)使用两个隔离的数据库。第一组只用正式模式的启动配置，域名为测试保留值，未联系外部服务。默认模型三项全空且配置两个允许的网关时，API 和 Worker 能启动。默认模型只填一项时，进程拒绝启动。第二组在演示模式启用短信和 SaaS，验证码仅由本机回环服务接收。手机号首次登录后没有邮箱和密码，仍可创建团队、申请入驻、经管理员审批获得套餐、查看 3 个仓库和 2 个席位的配额与流水。关闭短信入口后原会话和权益仍有效。正式停用前应提示用户先补绑邮箱。

## 隔离与 Linux 回调

- 入口清理继承的应用环境，按文件清单复制测试快照。每次独立使用 Cargo target、前端依赖、测试输出、随机桥接网络和临时容器。旧夹具的镜像标签通过 [Docker 适配脚本](../scripts/e2e-docker.py) 映射到 compose.yaml 和 deploy/demo.yaml 里的镜像摘要。恢复脚本使用自己的 Compose 项目与卷。正常结束和可捕获中断时按本轮标签或脚本持有的 ID 清理，不执行全局 prune。
- Python 探针、Rust Forge、Reviews 和浏览器 API 均监听回环地址。Docker Desktop 走内置 `host.docker.internal`。原生 Linux 的桥接网关无法直接访问仅绑定回环的服务。只在这些测试进程的 PATH 中启用适配脚本，仅测试用 rootless Gitea 使用 `--network=host`，其容器内将 `host.docker.internal` 映射到 127.0.0.1。HTTP 只绑定回环随机端口，SSH 和 Actions 关闭。此模式要求独立可信的本地 Linux 测试机或临时 CI runner，Gitea 可访问该主机的回环网络。
- Forge 的根提交和批量提交夹具从容器内 3000 端口克隆。适配脚本只对该测试容器内执行这些操作的 `docker exec -i` 子进程设置 Git URL 重写，将地址指向该轮 Gitea 的随机端口。不改主机 hosts、全局 Git 配置、防火墙或其他进程的 PATH。单独运行原始夹具不包含这一 Linux 适配。

## Webhook 性能复现

```bash
python3 scripts/e2e-webhook.py --samples 200 --concurrency 8
```

参数默认值如上。并发为 1–64 且不能超过样本数。单端点最多 1200 个样本，以免越过当前每分钟的限流值。脚本从锁文件构建 release，创建新 PG、开启 AOF 的 Redis 和新密钥，不接受用户提供的仓库、地址或凭据。对空库迁移两次并核对 SQLx 版本、校验和与安装时间。真实 API 就绪后，确认 Worker 已加入事件流消费组并正常退出，随后测量 API 及其 Outbox 调度器的收件路径。

测试通过真实账号登录和仓库接入 API 安装钩子。只在安装阶段用回环 HTTP 服务模拟 Gitea，收取 API 随机生成的钩子配置。压测客户端按原始 JSON 字节计算 HMAC-SHA256，每次发送不同投递 ID 和提交范围。每个请求新建本机 TCP 连接，计时范围从发起 HTTP 到读完响应，包含网络与落库开销。p95 取全部样本按耗时升序的第 `ceil(0.95 × N)` 个值，吞吐为 HTTP 202 数除以并发批次墙钟秒数。失败和超时均保留，任一非 202 即失败。

压测结束独立查 PG，要求验签通过、accepted、无重复的 Push 数量，关联唯一 events 任务数和 Outbox 总数都等于样本数，并逐条核对任务所指的 delivery ID。p95 必须小于 2000 ms，结束后健康探针必须仍为就绪。该指标不包含模型费用、评审耗时、队列等待或 Git 端到端网络延迟。

## 本机证据

### 企业版与快捷登录，2026-12-27 02:41 至 02:52（上海时间）

独立解压候选源码执行 `bash scripts/test-all.sh`，**27 阶段全部通过，退出码 0。95 项通过，0 失败，0 剩余忽略或跳过。** 宿主机 Darwin 25.6.0 arm64，Docker 29.2.1，PostgreSQL 16.16，Redis 7.2.17。

| 范围 | 实测结果 |
|---|---|
| Rust | 57 个常规用例，7 个默认忽略项分别在隔离服务补跑通过，包括身份、短信、GitHub、Forge、支付宝查单、评审与队列。格式、Clippy、锁定构建和命令行检查通过。 |
| Git 与浏览器 | 网桥黑盒测试 11 项。浏览器 20 项，其中快捷登录 4 项、企业与支付 3 项，0 跳过，0 重试后通过。另有 Gogs、通用 Git、Gitea 联调阶段。 |
| 企业 | 入驻审批、人工授权、订单幂等、密钥轮换、在途订单、主动查单、两个模型网关、并发余额及 Worker 重启接管均通过。重复签名通知未重复入账，套餐 3900 分，独立充值 18 分，两项评审分别扣 7 和 11 分，最终余额 0。 |
| 可靠性 | 过期身份清理、历史数据库升级、队列和独立项目备份恢复通过。Webhook 并发 8，200 次全部为 HTTP 202，200 条投递与 200 个关联任务，p95 为 13.27 ms，批次 0.233 秒，每秒 858.49 次。 |
| OpenAPI | 发布二进制导出与[存档](openapi.json)一致。118 条路径、137 个唯一操作，路径参数一致，180 处内部引用可解析。 |

**交付版差异与复验。** 统一脚本开始后完善了前端移动布局、私钥输入、模型摘要和登录页加载，扩展升级检查至 0012。最终应用源码另行解压，升级测试、npm 锁定安装、类型检查、生产构建及全部 20 项浏览器用例再次通过，浏览器耗时 2.6 分钟。另以更新后的镜像通过 [Compose 双 Worker 复验](demo-flow.md)，7 份演示报告全部 PASS。后端与上述统一验收快照一致。新增的 [入驻脚本](../scripts/verify-onboarding.py) 单独执行通过。以上复验不重复计数。

所有新渠道均使用隔离环境。短信、GitHub.com、支付宝与大模型由本机协议服务或浏览器拦截替代，未向外部用户发送短信或邮件，未进行真实支付。尚未验证真实商户、云端授权、运营商送达、外部模型效果和生产部署。未触发云端 CI。

### 多平台版本，2026-12-27 02:07（上海时间）

从独立解压的源码包运行 `bash scripts/test-all.sh`，**21 个阶段通过，退出码 0。75 项通过，0 失败，0 剩余忽略或跳过。** 交付包只在本次实测之后更新说明文档。早先开发目录的一轮在运行中修改了 Bash 脚本，输出旧测试统计后又读取了脚本尾部，退出 127。该轮未计作通过，本次使用独立副本。

| 项目 | 验收结果 |
|---|---|
| Rust | 47 个常规测试，另将 4 个默认忽略项在临时服务上全部补跑，覆盖身份、Forge、评审和双 Worker。格式检查、Clippy、锁定构建与命令行帮助通过 |
| Gogs、通用网桥 | [真实 Gogs 0.13.3](gogs.md) 37 份报告和 74 条本地记录。网桥黑盒测试 11 项通过，[独立进程回归](bridge-verification.md)通过。平台全流程按阶段单列 |
| 数据与部署 | 身份保留期、带历史数据的迁移升级、备份恢复均通过。另运行 [Compose 双 Worker 回归](demo-flow.md)，69.2 秒完成 |
| Webhook | 并发 8，200 次投递全部返回 HTTP 202，0 错误，200 条投递与 200 个关联任务均落库。p95 为 12.79 ms，批次约 0.198 秒，每秒 1008.24 次。仅测本机入库 |
| 前端 | npm 锁定安装、类型检查、生产构建及 13 项浏览器测试通过，0 跳过、0 重试后通过 |
| OpenAPI | 89 条路径、102 个操作，操作 ID 唯一、路径参数与模板一致，106 处内部引用均可解析。平台枚举含 6 项，平台能力对象含 12 个字段 |

Forgejo 15.0.15 的[独立容器实测](forge.md)不重复计入上述统计。GitHub、企业版 GitHub 和 GitLab 仍为本地协议验证。本机验证未触发远端 CI。

2026-12-27，macOS 26.6.2 arm64，Docker Engine 29.2.1、Compose 5.1.0，PostgreSQL 16.16、Redis 7.2.17、Gitea 1.25.3 rootless，ReviewHub 0.1.0 release，Playwright 1.66.1、Chrome 159.0.8154.113。工作区持续开发中，以下结果按快照区分，不能跨轮累加用例。

### 交付前复验（上海时间）

01:31 将候选源码包解压至独立目录，运行 `bash scripts/test-all.sh`，退出码 0。**17 个阶段全部通过，45 项测试通过、0 失败、0 剩余忽略或跳过。** 此前 01:30 的开发快照中 workflow 失败，44 项通过。该版撤权夹具直接停用了仓库唯一所有者，违反数据库约束。测试改为在事务中完成所有权移交再验证撤权，保留生产约束。

| 阶段 | 核对结果 |
|---|---|
| fmt、Clippy、workspace、release、help、debug | 31 个常规测试通过。锁定构建、命令行帮助和静态检查通过 |
| foundation、forge、reviews、queue | 4 个默认忽略的真实依赖测试逐项执行，4 通过 |
| retention、restore | 双 API 调度按 500 条上限分批清理，恢复验证账号、仓库、策略、报告、知识与审计，待回写仍暂停 |
| webhook | 并发 8、样本 200，200 次 HTTP 202，0 错误。200 条投递、200 个关联任务、200 条 Outbox。p95 16.06 ms，批次 0.225 秒，每秒 889.89 次 |
| npm-ci、typecheck、build、playwright | 锁定安装、类型检查、构建通过。10 项浏览器测试全部通过，0 跳过，0 重试后通过，含保留期变更及刷新 |

该快照之后仅有两处 Rust 源码文件变动，涉及过期快照的用量保存、计数溢出处理和新增重试计量单测。交付版另行运行 workspace 格式检查、Clippy、锁定测试、release 构建与 `--help`，**32 项常规 Rust 测试通过**，包含新增用例。4 项容器测试默认忽略，其中受影响的 reviews workflow 又单独执行通过，见[计量证据](reviews.md)。交付版的前端生产构建、1400 和 390 像素统计页验证、完整[双 Worker 演示](demo-flow.md)也均通过。上面 45 项统计只计同一次全量执行。

由交付版 `reviewhub openapi` 导出的 [OpenAPI 3.1.0](openapi.json) 含 89 条路径、102 个操作，操作 ID 无重复，路径参数与模板一致，102 处内部引用均可解析。

### 01:21 全量复验快照（上海时间）

在项目根目录运行 `bash scripts/test-all.sh`，退出码 0。**16 个阶段全部成功，实际执行 42 项，42 通过、0 失败、0 剩余忽略或跳过。** 从创建快照到写入本机模拟的 GitHub Step Summary 约 317 秒。关键文件的 SHA-256 前 12 位如下，便于核对并行开发中的测试版本。

| Cargo.lock | package-lock.json | forge-probe.py | Forge live.rs | Foundation oauth.rs | app.spec.ts | 浏览器 isolated.py |
| --- | --- | --- | --- | --- | --- | --- |
| cf149e3f6325 | ab10831c1936 | 39be1588a7be | 851b9c8365ec | 3c55b43631db | c4d3eeb36d85 | 05d95013ae16 |

| 阶段 | 实际通过 | 失败 | 忽略 / 跳过 |
| --- | ---: | ---: | ---: |
| Cargo 工作区（Forge 9、Foundation 5、ReviewHub 1、Reviews 14） | 29 | 0 | 4 |
| Foundation、Forge、Reviews、队列各补跑 1 项 | 4 | 0 | 0 |
| Playwright（55.09 秒，重试后通过 0 项） | 9 | 0 | 0 |
| 合计（扣除已补跑项） | **42** | **0** | **0** |

格式、Clippy、release 构建、帮助输出、debug 构建、恢复演练、npm ci、类型检查、前端构建均通过。恢复后保持暂停。Forge 输出 `Root diff verified`，实际读取 Gitea 自动初始化 README 根提交、嵌套路径、CRLF 和缺末行换行的文本，拒绝空树、二进制和超限输入。Foundation 的演示授权地址回归覆盖回环发布端口和拒绝非演示实例覆盖。Reviews 实测 PR #1 评论 7、8 对应 EX-5 申请和批准，经原生合并后只核销一次，两个 PR 上的重放均拒绝，再走 API 返回 409。浏览器场景见[前端验收](frontend.md#浏览器验收)。

本轮 Webhook 达到 p95 小于 2 秒的目标。下表吞吐按未取整的耗时计算。

| 并发 | 样本 | HTTP 202 | 错误 | 投递 | 关联唯一任务 | Outbox | p95 | 批次耗时 | 吞吐 |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 8 | 200 | 200 | 0 | 200 | 200 | 200 | 12.47 ms | 0.213 s | 936.81 次/秒 |

本轮已包含 Forge 根提交修复、Foundation 演示 OAuth 端口映射和 9 项浏览器测试。启动后 Foundation、Reviews 和队列仍有并行改动，例如保留期限和指标相关文件。上表只证明本轮快照的结果，后续修改需重新运行入口。

### 分阶段验证与历史快照

| 验证 | 实际结果 |
| --- | --- |
| 首轮全量入口 | 工作区 25 通过、4 默认忽略，隔离补跑 4 通过，Playwright 3 通过。共 32 通过，0 失败、0 剩余忽略。格式、Clippy、构建、CLI、恢复和 Webhook 阶段通过。 |
| 首轮全量入口内的 Webhook | 并发 8，200 样本，HTTP 202、投递、关联任务和 Outbox 各 200，错误 0。p95 为 17.38 ms，批次 0.262 s，762.82 次/秒。 |
| 独立压测复测 | 同并发与样本，后台另有编译和集成测试。200 次 202、200 条投递、200 个关联任务、200 条 Outbox，0 错误，p95 为 221.93 ms，批次 2.254 s，88.71 次/秒。本机负载显著影响结果。 |
| 01:15 开发中快照 | 完整入口 37 项，36 通过、1 失败、0 剩余忽略。8 项浏览器测试中的 Gitea OAuth 绑定及审批流程失败，入口返回 1，汇总保留失败用例名。该快照早于上方最终复验。 |
| 前端单独复测 | 开发中快照有 7 项，6 通过、1 项在邀请后成员列表邮箱断言失败。01:17 的后续快照在独立副本执行 npm ci、类型检查、构建和 Playwright，9 通过、0 失败、0 跳过、0 重试后通过，耗时 56.06 秒，包含团队邀请和 Gitea OAuth 绑定流程。 |
| Linux 回调 | 用本机 Docker 的隔离 Linux 网络命名空间共同运行 Gitea 和回环接收器，验证真实签名回调和临时仓库随机端口克隆。未执行原生 Linux runner 或云端 CI。 |
| 失败路径 | 用合成结果验证通过与跳过计数、测试失败、空 Rust 套件、空浏览器套件、恢复命令失败均能正确区分。临时 PATH 模拟 Docker 不可用时入口退出 1，压测并发超过样本数时退出 2。 |

各项业务验收和外部限制见 [验收表](progress.md)、[运行与恢复](reviewhub.md)、[平台记录](forge.md) 和 [评审记录](reviews.md)。额外的整套 Compose 演示与双 Worker 远端回读使用 [演示复验](demo-flow.md) 中的 `python3 scripts/verify-demo.py`，独立于上表。真实 GitLab、生产模型与生产合并限制不在自动验收范围内。
