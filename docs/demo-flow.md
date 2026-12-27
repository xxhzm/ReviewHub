# Gitea 演示与端到端验收

## 企业版兼容复验

2026-12-27 从独立解压的企业版源码构建全新 Compose，运行 0001–0012。保留默认自托管设置，复验用时 51.6 秒。两组账号、真实 Gitea 1.25.3 授权和两个私有仓库通过，跨空间读取被拒绝。7 份演示模型报告均为 PASS，其中包含非空根提交和后续变更。重评更新既有 PR 评论。两个 Worker 分别完成 7 和 15 个任务，事件、评审、回写三条流分别有 5、7、10 条记录，pending 与 lag 均为 0。项目容器、卷、网络和应用镜像标签已清理。

企业审核、购买和计费另见[企业中心](saas-ui.md)和[独立 SaaS 联调](../scripts/verify-saas.py)。本轮不在 Gitea 演示中开启支付或限制旧账号。

## 一条命令复验

从项目根目录运行，使用本机 Unix socket 上的 Docker Engine、Compose 插件、BuildKit、Python 3.9 及以上版本的标准库、Bash 和 OpenSSL。首次构建需要下载镜像、Rust 和 npm 依赖。无需预先启动 ReviewHub。

```bash
python3 scripts/verify-demo.py
```

脚本调用 `scripts/init-demo.sh` 创建临时配置，以 `compose.yaml`、`deploy/demo.yaml`、`--profile demo` 和 `--scale worker=2` 执行构建和启动。它不会运行固定项目名的 `demo.sh`，也不读取现有项目环境文件或接收外部地址、令牌、项目名。每轮使用全新 `rhverify-<随机值>` 项目、应用镜像标签、内部网络、卷、Redis 前缀、密钥和三个随机回环端口。先核对配置和资源名，再启动服务并核对端口归属。正常结束、断言失败、Ctrl+C 或 SIGTERM 都会清理并检查本轮资源，保留基础镜像和构建缓存。只在验收和清理都成功后打印 PASS。失败时返回非零，隐藏命令输出、认证信息、OAuth 查询参数和响应正文。不要对共享主机执行全局清理。

## 交付源码包复验

将交付候选包解压到独立目录后执行 `python3 scripts/verify-demo.py`。2026-12-27，macOS arm64、Python 3.15.2、Docker Engine 29.2.1、Compose 5.1.0。包含保留期和评审计时改动的最后一轮用时 69.5 秒，退出码 0。PG 16.16 从空库应用全部 4 个迁移，脚本逐项核对 SQLx 历史与打包的 SQL 文件列表。

| 环节 | 观察值 |
|---|---|
| 两仓与 Git 授权 | Gitea 1.25.3 OAuth 授权回调和外部 ID 绑定成功，两个私有仓库的钩子均已验签 |
| 推送与 PR | alpha 提交 14b595c97b，PR #1 重评复用评论 ID 2。beta 根提交 8ccba77cf2 和后续 2bce3934d2 都有对应证据。跨空间读取拒绝 |
| 评审与检查 | 演示网关 7 份 PASS，含 2 份历史报告，共 431 ms、0 token。远端为仅报告，strict=false |
| Redis 7.2.17 | 事件、评审、回写流新增 5、7、10 条，各 8 个消费者，pending 和 lag 均为 0。两个 Worker 分别完成 15 和 7 个任务，无死信 |
| 结束状态 | 验收项目的容器、卷、网络和临时应用镜像标签已清理。下面的手动演示需单独启动 |

## 手动演示

以下使用默认端口和全新的演示环境。自动验收会销毁它自己的项目。要在浏览器中保留结果，请另用干净的本地演示环境。若已有同名 `reviewhub-demo` 项目、数据卷或 `.env.demo`，请先确认它们专用于此次演示。端口冲突见[部署说明](reviewhub.md)。

1. 执行 `bash scripts/demo.sh`。打开 [ReviewHub](http://127.0.0.1:18080)，用测试邮箱注册，密码至少 12 字节。在 [Mailpit](http://127.0.0.1:18025) 打开验证邮件，输入八位验证码，验证并登录。创建并切换到团队空间。团队模式的评审无需配置 OAuth。如要复验绑定，可先按下节创建独立平台管理员，由其配置登录客户端，仓库操作使用企业账号。
2. 在 [Gitea](http://127.0.0.1:13000) 分别注册作者 `author` 和机器人 `rhbot`，每个账号使用独立测试密码。用作者创建私有仓库 `alpha`，默认分支 `main`，勾选初始化仓库。进入仓库设置，将 `rhbot` 添加为协作者并赋予管理员权限，让它能管理钩子。等待仓库初始化完成，先不要创建远端分支。自动脚本会在装钩子前执行容器内的 `gitea manager flush-queues`，让初始化事件先处理完。
3. 以 `rhbot` 登录 Gitea，在用户设置的应用页面生成仅供本次演示的令牌。给用户只读、仓库和议题读写权限，即 `read:user`、`write:repository`、`write:issue`，允许访问本次私有仓库。将令牌只填到 ReviewHub 的 Git 实例授权表单，退出 Gitea 的机器人账号并切回作者。
4. 在 ReviewHub 的「接入仓库」选择 Gitea，实例地址填 `http://gitea:3000`，这是容器内 API 和 Worker 使用的地址。选团队模式和 `author/alpha`，验证权限。配置阶段策略时移除其他行，只保留「代码质量」v1，Commit 选「仅提示」，PR 选「必须通过」，合并前选「关闭」，不设路径或分支限制。确认接入并安装钩子。默认六个模板中的许可证、安全和依赖检查需要另行提供报告，不能用演示模型替代缺失的证据。
5. 在「三阶段策略」将「推送评审范围」改为「仅最新提交」，保存新版本。到「钩子与事件」点击「测试投递」，等最后验签时间更新。Gitea 回调经 `http://web:8080/hooks/gitea/…` 进入 Nginx。测试事件会被跳过，不产生评审。
6. 在新的临时目录用作者账号推送。下面的命令关闭本次 Git 操作的凭据缓存，按终端提示输入演示密码。仓库名或端口改过时同步修改 URL。

```bash
cd "$(mktemp -d)"
git -c credential.helper= clone http://author@127.0.0.1:13000/author/alpha.git
cd alpha
git checkout -b topic
echo "ReviewHub demo" > demo.txt
git add demo.txt
git -c user.name=author -c user.email=author@example.test commit -m demo
git -c credential.helper= push -u origin topic
git rev-parse HEAD
```

7. 先等「钩子与事件」中的 Push 任务完成。比对「评审记录」的 SHA、模型证据和 Gitea 提交上的 `reviewhub/commit` 检查。再用作者在 Gitea 创建从 `topic` 到 `main` 的 PR。在「评审记录」看该 PR 的 Commit 和 PR 两份报告，在「回写日志」核对投递。Gitea 应有一条 `rhbot` 汇总评论和 `reviewhub/pr-1` 检查，实际编号随 PR 变化。检查和评论指向需要 ReviewHub 会话的报告接口。
8. 在「钩子与事件」重放已完成的 PR 事件，核对没有新增报告、评论或检查。打开当前 PR 评审详情，点击「重新评审」并确认。新快照生成两份报告，原快照留档。同一条远端评论更新报告链接，检查历史增加一次等待和一次结论。可从评论链接中的数字核对评论 ID。

**如何读结果**　模型为 `deploy/mock.py`，按请求 SHA 返回固定 PASS 和零 token。Gitea 无原生提交评论时只写检查。默认 `strict=false`，本地 `ALLOWED` 表示策略计算结果。Gitea 检查从 `pending` 变为 `error`，说明中带「仅报告，未强制保护」。这是服务为未验证的精确合并候选保留的降级行为。不要将该检查设为生产必需检查。演示不更改分支保护，不执行合并，不验证 GitLab、真实模型或原生强制阻断。

### 可选的 Gitea 账号绑定

在全新 demo 启动后、首次注册前，可从项目根目录用 Bash 运行一次管理员初始化命令。密码经标准输入传入，避免进入命令历史。Web 注册的普通账号没有配置 OAuth 客户端的权限。

```bash
read -rs -p '演示管理员密码（至少 12 字节）' demo_password
printf '\n'
printf '%s\n' "$demo_password" | env -i PATH="$PATH" HOME="$HOME" docker compose \
  -p reviewhub-demo --env-file .env.demo -f compose.yaml -f deploy/demo.yaml \
  --profile demo exec -T api reviewhub init-admin platform@example.test
unset demo_password
```

用企业账号创建团队并接入 Git 实例，在「Git 实例」找到对应 UUID，再邀请平台管理员作为观察者。以作者身份在 Gitea 设置中创建机密 OAuth2 应用，将回调精确设为 `http://127.0.0.1:18080/api/v1/auth/oauth/<实例 UUID>/callback`。平台管理员通过邀请邮件接受邀请，在 ReviewHub「Git 登录配置 → 配置 OAuth」填写客户端 ID 和密钥。切回企业账号，打开「账号与空间 → Git 绑定 → 绑定账号」，以作者身份同意授权。应自动打开本机 Gitea 端口并回到 ReviewHub，绑定的外部数字 ID 应与作者一致。服务端交换令牌仍使用容器地址。演示结束后从根目录执行 `env -i PATH="$PATH" HOME="$HOME" docker compose -p reviewhub-demo --env-file .env.demo -f compose.yaml -f deploy/demo.yaml --profile demo down`，保留演示卷及相应配置。

## 实测记录

2026-12-27，macOS arm64，Python 3.15.2、Docker Engine 29.2.1、Compose 5.1.0。ReviewHub 0.1.0 release 构建，PostgreSQL 16.16、Redis 7.2.17、Gitea 1.25.3 rootless、Mailpit 1.27.8、Nginx 1.28.2。运行命令为 `python3 scripts/verify-demo.py`。下表按一次完整运行统计，时间含本机缓存构建、启动和清理。没有把此前调试轮次相加。

| 验证点 | 本次证据 |
| --- | --- |
| 空库与入口 | 迁移 1、2、3 成功。就绪探针确认 PG、Redis 和迁移均可用。API、两个独立 Worker、Nginx、PG、Redis、Gitea、Mailpit、mock-model 正常启动。 |
| 登录和 A03 隔离 | `init-admin` 和开放注册各一人。Mailpit 原始邮件取得验证码后验证并登录。非成员读取团队策略、读取已知 ID 报告分别返回 HTTP 403。两次请求都使用真实的第二个登录会话。 |
| Gitea OAuth | 创建客户端、配置实例、请求绑定，核对系统直接返回的授权地址为 `http://127.0.0.1:<本轮 Gitea 端口>/login/oauth/authorize`，保留原查询参数。提交原生登录和授权表单，回调 303，身份列表的实例和外部 ID 与 Gitea 作者一致。未做地址改写。 |
| A05、A06 | 作者建两个私有仓库，机器人有各自管理权。预检、重复接入、ensure 后每仓远端只有一个有效钩子，回调地址不同。两次测试投递验签。复制策略后只改 beta，alpha 仍为 latest。alpha 运行时 beta 无报告、无回写。 |
| Push 和 PR | 验收从 Gitea 容器内的独立目录通过 Git HTTP 执行两次真实 `git push`。另以作者调用 Gitea 创建一次 PR。脚本未手工构造 Webhook。通过签名投递 ID、任务 ID、快照、版本、SHA 和远端报告链接逐项比对。 |
| A09、A22 | 重放同一 PR 事件生成新的事件任务，原三条报告、四条回写、检查 ID 和评论均不变。主动重评使旧 PR 快照失效，产生新回写并更新同一条评论，未生成第二条评论。检查保留 pending → error 历史，严格保护始终为 false。 |
| 回归样本 | alpha 推送 `a1c8ef5bc0`，PR #1 的机器人评论 ID 为 2。beta 同一条 Push 的根提交 `94c823d65f` 和最新提交 `93acfd79c6` 都获得各自的 SHA 证据、PASS、检查和可访问的报告链接。 |
| 报告统计 | alpha Push 1 份，PR 首次 2 份，重评 2 份。beta Push 2 份。共 7 份，演示 PASS 7，ERROR 0，保留历史 2，累计报告耗时 310 ms，0 token。远端有 1 条 PR 汇总，10 条检查历史记录。 |
| 调度与回收 | Redis `reviewhub-v1` 消费组中 events、reviews、writebacks 三条流累计新增 5、7、10 条，每条流各 8 个消费者，pending、lag 和长度都归零。两个容器的完成日志分别包含 8、14 个任务，与 PostgreSQL 的 22 条已完成 Outbox 记录按 ID 和种类一致，死信 0。全程 76.3 秒，退出时确认本次项目资源清理完成。 |

再次从根目录执行同一命令，另一个全新项目用时 101.9 秒。此轮额外核对 Web 入口、未登录返回 401、开放注册配置和 Gitea 注册表单。alpha 为 `a033431cc6`，beta 的根和后续提交分别为 `26c86bffd5`、`dc8d20581e`。仍为 7 份演示 PASS、0 ERROR、1 条 PR 汇总和 10 条检查，报告累计 199 ms。两名 Worker 完成 12 和 10 个任务，三条流新增量仍为 5、7、10，积压和死信为零。两轮均通过资源清理检查。调度分配和耗时随负载变化。

### 多平台版本的 Gitea 回归

2026-12-27 从解压后的多平台源码包运行 `python3 scripts/verify-demo.py`，69.2 秒完成。PostgreSQL 16.16 迁移 1–6 均成功，Redis 7.2.17。Gitea 1.25.3 完成 OAuth 绑定。alpha 提交 `52d1a00ee5`，PR 1 使用评论 2，重放去重、重评复用原评论，跨空间读取被拒绝。beta 根提交 `0ddf448d49` 和下一提交 `7d50363ba0` 都产生有效报告。7 份演示报告均 PASS，其中 2 份为历史报告。三个消费组分别有 5、7、10 条新增消息，pending 和 lag 均为零。两个 Worker 分别完成 12、10 项，结束时已清理本轮临时资源。

### 初始提交的回归与复现

在第二个私有仓库 `beta` 接入后，到「三阶段策略」从 alpha 复制，确认后将 beta 单独改为「逐个新增提交」并保存。不要预建远端 `topic`。在新目录按第 6 步操作，把仓库名换为 beta。首次推送新分支时，Gitea 报告的旧分支头为全零，适配器会遍历新分支可达的提交历史。因此即使作者只新写了一个提交，beta 也会对初始化提交和新增提交各生成一份报告。alpha 采用「仅最新提交」，同类 Push 只评最新 SHA。脚本在接口接入时直接保存目标范围，手动向导接入后再保存，策略版本号会相应增加。

修复前的隔离轮次，beta 根提交 `498b824474` 没有父提交，树内有一个 8 字节文件。Gitea 的 `.diff` 接口返回 HTTP 200、280 字节，补丁头 `diff --git` 从偏移 145 开始。旧适配器只接受首行是补丁头的响应，产生「变更读取失败或超限」的 ERROR。同一签名投递中的后续提交 `00c0650707` 为 PASS。两条任务都已执行完成，处于仅提示模式，本地均为 ALLOWED。早期快速创建远端分支的试验还出现过安装钩子后才收到第二个 Push 的情况，无法仅凭事件先后认定来源。现在按单条投递 ID 核对两个 SHA，保留所有报告。

[根提交处理](../backend/crates/forge/src/snapshot.rs) 修复后，在新项目重建并复测，同样的 280 字节响应在偏移 145 出现补丁头。验收确认有非空 README 和真实文本补丁，逐项断言两份报告都使用固定的代码质量版本、都有对应 SHA 的模型证据、各有一次 pending 和一次最终检查。任一项缺失或发生 ERROR 都使脚本失败。上述验收覆盖真实 HTTP、Git、容器、数据库和队列链路，未自动点击浏览器页面。故障注入、租约回收和并发争抢见[运行与恢复](reviewhub.md)。
