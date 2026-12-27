# Reviews 接入

以下路径相对 /api/v1，使用 foundation 会话。列表返回 {items,total}，查询支持 page、page_size（1–100）、q、status。所有 UUID 均用字符串，时间为 RFC3339。变更使用 JSON 对象，空操作体发 {}。可传 Idempotency-Key。轮询刷新。

* GET /dashboard?space_id=…[&repo_id=…&from=…&to=…] 保留 runs、passed、pass_rate、blocked、pending_reviews、writeback_errors、duration_ms、tokens，新增三项耗时、样本数及分币种费用，见下文。按当前授权过滤。
* GET /repos/{rid}/runs → items 每项 {id,snapshot_id,repo_id,stage,sha,agent_name,agent_version,agent_version_id,mode,status,decision,summary,evidence,recommendations,usage,duration_ms,input_digest,created_at,number,gate,current,url}。GET /runs/{id} 同上附 snapshot、manual_review、writebacks。POST /runs/{id}/retry 对当前快照重评，旧审批失效。GET /repos/{rid}/pulls/{number}/gate → {id,head,base,gate,version,current,protection,strict:false,number,url,...}。gate 是本地判断，未证实原生强制阻断。
* GET /repos/{rid}/writebacks → {id,target,marker,purpose,remote_id,status,last_error,version,created_at,...}，POST /writebacks/{id}/retry。
* GET /repos/{rid}/manual-reviews → {id,snapshot_id,run_id,status,reviewer_id,opinion,version,summary,number,...}；POST /manual-reviews/{id}/decide {decision:"approve"|"reject",opinion,version}。
* GET /repos/{rid}/exceptions → {id,code,snapshot_id,number,status,head,base,reason,plan,opinion,applicant_id,approver_id,expires_at,failures,version,events,...}；POST /repos/{rid}/pulls/{number}/exceptions {reason,plan,snapshot_id}；POST /exceptions/{id}/approve 或 reject、withdraw、revoke，{version,opinion,head}，批准/拒绝需要意见和版本 SHA。
* GET /agents?space_id=… → {id,name,builtin,draft,version,active,owner_id,latest_version_id,...}。POST /agents {space_id,name,draft}。draft 为 {kind:"quality",description,instructions,language:"中文",model_id,knowledge_ids:[],tool_ids:[],paths:[],exclude:[],max_tokens:1024,timeout_seconds:30,require_evidence:true,missing:"ERROR",context:["diff"],rules:[]}，可省略字段。kind 取 license/security/dependency/quality/architecture/tests。PATCH /agents/{id}/draft {version,name,draft,active}。POST /agents/{id}/test {sample:"脱敏样本"} 或 {repo_id,sha}。POST /agents/{id}/publish {version} 或 {version,rollback_id}，POST /agents/{id}/clone {name}，GET /agents/{id}/versions → {id,agent_id,version,config,created_at}。
* GET /models、/tools、/knowledge-bases、/documents 均传 ?space_id=…。POST 同路径 {space_id,name,repo_id?,config,api_key?} 同名创建新版本，返回 {id,space_id,repo_id,name,version,config,active,...}。POST /资源名/{id}/test {} 或 /disable {}。models 的 config 为 {model,allow_private:false}，使用部署的 MODEL_BASE_URL；knowledge-bases 及 documents 用 {text}，tools 用 {sha,kind,entries:[]}，工具只接受已授权的既有报告，必须限定 repo_id。
* GET /repos/{rid}/policies → {version,config}，PUT 同路径 {version,config}。config 形如
```json
{"commit_mode":"each","exceptions":false,"approvers":[],"bindings":[{"agent_version_id":"UUID","commit":"hint","pr":"manual","premerge":"required","include":[],"exclude":[],"dependency_only":false}],"branches":[]}
```
  每项可用 off/hint/manual/required，commit_mode 为 each/push/latest，approvers 为用户 UUID 数组，branches 每项 {source,target,priority,bindings}。POST /repos/{rid}/policies/preview {source,target,config?}，POST /repos/{rid}/policies/copy {source_repo_id,version}，GET /repos/{rid}/policies/history。默认版本 0。

## 请求、响应及失败处理

* 全部操作通过 foundation 的服务端会话鉴权。空间管理者可创建资源、发布版本，仓库管理者维护本仓库策略。访问记录和审批时另查当前仓库权限。开发者可申请本人 PR 的例外或重评，写回重试需管理权。传入角色字段不会改变权限。
* 日期区间用 RFC3339 的 from（含）和 to（不含）。列表支持 sort=asc，默认按创建时间降序。pass_rate 单位为百分数，统计单智能体原始 PASS。blocked 是当前本地 BLOCKED 的快照数，pending_reviews 是人工复核件数。总时长和用量按结果求和。
* 变更成功返回更新后的对象。试运行直接返回报告，资源测试返回 `{"ok":true}` 或 `{"ok":false}`，结果重试返回 `{"status":"PENDING","snapshot_id":"原快照 UUID"}`。对有持久副作用的网页请求，Idempotency-Key 按用户、路径和请求体去重，同键不同内容会冲突。连接测试和试运行重新执行，不写入 Git。
* 400 表示配置、模板或引用非法，403 表示缺少权限，404 表示对象不存在，409 表示快照、版本或状态已变化，503 表示当前不能验证或访问依赖。错误沿用 `{code,message,trace_id}`，收到 409 应重新读取详情。审批按钮不依靠前端角色字段授权。
* 无配置仓库 GET policies 返回虚拟版本 0 和六个不可直接编辑的内置模板绑定。复制模板后编辑草稿。PATCH 时只需提交修改的 draft 字段及当前顶层 version。发布返回不可变版本 id、version、config、最新草稿并发号 agent_version、已引用该智能体的可见仓库 affected_repos。回滚需要同一智能体旧版本的 id，生成新版本，已有仓库不会自动跟随。GET versions 可直接对比两个 config。跨空间导出可取 name 和 config，导入时删除 model_id、knowledge_ids 和 tool_ids 后重新绑定，密钥永不包含在模板内。
* 指令只允许 `{{sha}}` 和 `{{language}}` 模板变量。context 默认含 diff，选择的文档和工具按 ID 固定，文档按关键词排序取最多 4 段，每段 800 字符。paths/include/exclude 支持星号，分支支持字面值与末尾星号。branches 先比较精确匹配字段数，再比较 priority，重叠同优先级规则拒绝保存。bindings 可设置 events 为 push、pull 的数组，空数组不限。preview 返回 version、config、bindings 和 reason。复制策略保留目标仓库自己的 exceptions、approvers 和通知别名，不复制成员、凭据、钩子或历史。引用仓库受限资源时必须仍在可见范围内。
* 模型必须返回单个 JSON 对象。decision 为 PASS、FAIL、REVIEW、ERROR 或 TIMEOUT；summary 是非空字符串，recommendations 是字符串数组。evidence 是对象数组，要求 source 及可定位的 file 或 entry。若提供 line，必须为正整数且落在该文件 diff 的新行范围内。默认 require_evidence=true。不符合契约只再请求一次。缺失输入按 missing=ERROR 或 REVIEW 处理。回写前清理控制字符和 Markdown，展示有长度限制，完整项可从受权限控制的报告查看。

示例，创建代码质量模板后发布

```json
{"space_id":"10000000-0000-4000-8000-000000000001","name":"变更质量","draft":{"kind":"quality","instructions":"检查 {{sha}} 的边界处理","language":"中文","paths":["src/*"],"max_tokens":1024,"timeout_seconds":30,"require_evidence":true}}
```

POST /agents/{id}/publish 提交 `{"version":1}`。返回示例节选

```json
{"id":"10000000-0000-4000-8000-000000000003","version":1,"agent_version":2,"affected_repos":[]}
```

PUT /repos/{rid}/policies 使用返回的 id，approvers 使用本仓库已有审批权限的用户 UUID。可选 mentions 仅用于在申请通知中提及相应 Git 登录名，不参与认证或权限判断。

```json
{"version":0,"config":{"commit_mode":"each","exceptions":true,"approvers":["10000000-0000-4000-8000-000000000002"],"mentions":{"10000000-0000-4000-8000-000000000002":"maintainer"},"bindings":[{"agent_version_id":"10000000-0000-4000-8000-000000000003","commit":"hint","pr":"required","premerge":"off"}],"branches":[]}}
```

报告响应示意，省略部分元数据

```json
{"stage":"pr","mode":"required","status":"DONE","decision":"FAIL","summary":"补齐边界处理","evidence":[{"source":"diff","file":"src/main.rs","line":12}],"recommendations":["补充空输入测试"],"usage":{"total_tokens":11,"attempts":1,"worker_attempt":1,"queue_wait_ms":64,"review_duration_ms":22,"model_duration_ms":13,"model_calls":1,"model_costs":[]},"duration_ms":22,"gate":"BLOCKED","current":true}
```

## 第 12 章用量与耗时

单项记录沿用 `review_runs.usage`。工作台和趋势使用同一接口，先按当前用户可查看的仓库、可选 repo_id、评审创建时间区间 `[from,to)` 筛选，再汇总。试运行和连接测试不写入评审历史。下例为隔离网关的测试数据节选，金额仅用于验证小数与分组。

```http
GET /api/v1/dashboard?space_id=10000000-0000-4000-8000-000000000001&from=2026-12-01T00:00:00Z&to=2027-01-01T00:00:00Z
```

```json
{
  "runs": 2, "tokens": 44, "duration_ms": 411,
  "queue_wait_ms": 1000, "queue_samples": 2,
  "review_duration_ms": 411, "review_samples": 2,
  "model_duration_ms": 58, "model_calls": 4, "priced_calls": 4, "unmetered_runs": 0,
  "model_costs": [{"currency":"CNY","amount":"0.01002"},{"currency":"USD","amount":"0.00250"}]
}
```

| 字段 | 统计方式 |
|---|---|
| queue_wait_ms、queue_samples | 首次领取 reviews 任务时读取 PG 同一 outbox 行，取进入 running 时的 updated_at 减去 created_at，向下取整到毫秒。先保存再访问 Git 和模型，后续续租、退避和再次领取不累加排队时间。若首次领取未能保存就终止，后续不推算。 |
| review_duration_ms、review_samples | 从开始评估到产生结果或超时，使用单调时钟，包含配置、授权资源、变更读取、规则、模型调用和解析。排队、外层快照复核和回写单独处理。每项保留已记录的各次执行总耗时。历史记录缺此字段时沿用 duration_ms，原有 duration_ms 仍统计每项最终一次评估的值。 |
| model_duration_ms、model_calls | 逐次从 HTTP 发送计到接收完响应体、网络失败或超时，累加后转为毫秒。该时长已包含在评审耗时内。格式重试的两次请求分别计算时长、调用数、令牌及已返回的费用。只有本地规则时调用数为 0，模型耗时为 null。无耗时样本的汇总为 null，实测不足 1 毫秒可以是 0。 |
| model_costs、priced_calls | 单项列表保留每次有有效金额的调用，汇总使用 PG NUMERIC 同币相加，按币种排序，金额为十进制字符串。priced_calls 是有费用信息的调用数。与 model_calls 的差值为未提供费用的次数。空数组显示“未提供”。只有网关明确返回零金额和币种才显示零。 |
| unmetered_runs | 已结束且缺少模型调用记录的项数，包括旧数据。不会从旧 attempts、令牌数或时长倒推费用。 |

只接受部署者设定的受信网关在 HTTP 成功响应外层返回的 `{"usage":{"cost":"0.00125","currency":"USD"}}`。cost 可为十进制数或对应字符串，整数和小数部分各最多 12 位。负数、指数、空白、重复键、缺币种及非法类型一律忽略。币种限大写 CNY、USD、EUR、GBP、JPY、HKD、TWD、SGD、KRW、INR、CHF、CAD、AUD、NZD、BRL、MXN、ZAR、SEK、NOK、DKK、PLN。评审正文、提示词和客户端配置中的费用不会参与统计。

Worker 使用 PG 租约和递增的 worker_attempt 保存每次已完成的测量，同一尝试重复提交不重复累计。快照失效时只保留已测用量，不发布过期结论。手动重评有独立记录。进程在落库前中止或丢失租约时不能恢复未记录的网关用量，费用汇总只反映收到且已保存的金额。

## 数据范围与部署

* 仅访问部署者提供的 MODEL_ALLOWED_URLS 和 MODEL_BASE_URL，完整地址含 /v1。企业按[多模型和计费规则](model-billing.md)选择默认模型、特定平台模型或自带模型。禁止重定向和代理转发。生产限定 HTTPS，拒绝 mock-model，默认不发送仓库内容。显式设置 MODEL_ALLOW_PRIVATE=true 并在指定模型 config 中设置 allow_private=true 才能发送私有上下文。授权只应用于可信内网网关。演示限定回环地址或 mock-model 的 HTTP 网关。生产内置模板不使用全局放行，需克隆并绑定明确授权的模型。若选择加密 API key，只在服务端解密使用。每个进程同时最多四项模型推理。每个仓库的 MODEL_REQUESTS_PER_MINUTE 默认为 120，Redis 故障保守拒绝。上下文最多 128000 字节，超限记录 ERROR。
* 安全、依赖、许可证模板仅处理管理员上传且与仓库、SHA 及 kind 匹配的已有报告，不运行仓库脚本或发起主动检测。许可证报告条目需要 source、entry、name、version、path、license 和 clause。示例规则为 `[{"field":"license","equals":"MIT","decision":"PASS"},{"field":"license","equals":"Restricted","decision":"FAIL"}]`，随智能体版本固定。未知、双重、证据冲突或缺乏定位信息交人工。未覆盖的仓库版本需要发布新的报告并重新绑定。试运行可传入 JSON 数组的脱敏字符串。
* 首个 outbox 写回尝试 pending，再派发独立 reviews 任务。快照同时固定 PR 编号、分支、源和目标 SHA、提交集合、策略、智能体及其不可变引用。创建任务、发布结果和后继入队均带 PG 事务与任务租约校验。PR 任务执行前后与写回前重新查询 Git。每次重评使用新快照，旧结论留档。PG 成员、权限和身份变更触发待重新验证，reconcile 处理脏快照、过期、死信未完成项，定期重查开放 PR。系统不从 Redis 推断审批。
* 查看 gate 时以最新远端快照复核，未核实返回 PENDING。严格保护固定为 false。契约只提供 SHA 状态，不能核验精确合并候选或授权单人放行。远端 context 为 reviewhub/pr-编号 或 reviewhub/commit，等待与人工复核写 pending，明确阻断写 failure，其他未能证明安全放行的场景写 error，并以描述展示本地结论。请勿把这些仅报告的上下文直接设为生产必需检查。Gitea 提交评论降级为检查和报告链接。个人项目仅在绑定作者、本地所有者权限及 forge 原生权限均成立时记录 PERSONAL_OVERRIDE。生产服务没有合并操作。
* 例外默认 24 小时，EXCEPTION_TTL_HOURS 可设 1–24。仅支持新增评论，身份由实例和不可变外部 ID 解析。申请正文三行依次为 `/reviewhub request`、`原因：说明`、`补救计划：说明`。批准示例 `/reviewhub approve EX-104 a1b2c3d 同意并跟踪`，拒绝改为 reject。撤回和撤销分别使用 withdraw、revoke 加编号。只有当前失败集、分支、完整 SHA 和授权相符才能放行。原始报告、复核决定、例外历史各自保存。PR 机器人维护一个汇总评论，显示最近 12 个时间线事件，完整历史见 exceptions 的 events。实际合并事件后，若 Gitea 已把目标 SHA 更新到合并结果，提交范围必须恰好等于原批准集合加最终合并提交才计 USED。无法证明时归档并失效。

## 验收复现

2026-12-27，macOS arm64，Rust/Cargo 1.101.0。依赖镜像 postgres:16-alpine（实测 16.16）、redis:7.2-alpine（7.2.17）、gitea/gitea:1.25.3-rootless（1.25.3）。从根目录执行，普通 Cargo 环境可省略前两行隔离工具链设置。

```bash
export RUSTUP_HOME="$PWD/.local/rustup" CARGO_HOME="$PWD/.local/cargo"
export PATH="$CARGO_HOME/bin:$PATH"
(
  set -e
  cd backend
  cargo fmt -p reviews -- --check
  cargo clippy --locked -p reviews --all-targets --no-deps -- -D warnings
  cargo test --locked -p reviews
  cargo build --locked -p reviews
)
CARGO_NET_OFFLINE=true python3 tests/fixtures/reviews/integration.py
# 前端已按锁文件安装依赖，使用本机 Chrome 或 Playwright 已安装的 Chromium
out=$(mktemp -d)
(cd frontend && npm run build -- --outDir "$out")
node tests/fixtures/reviews/dashboard.mjs "$out"
```

本次结果为 fmt、Clippy（本包与全部测试目标，-D warnings）和锁定构建均通过。默认 17 个单元测试全部通过，另有 1 个 Docker 集成项显式忽略。脚本单独运行该项，1 通过、0 失败、0 忽略，workflow 耗时 49.59 秒。

第 12 章的计时样本取自上述隔离集成的首个真实 PR，单个测试消费者串行领取 2 项评审。两项首次领取的时间差分别与 PG 逐行核对，累计等待 1000 毫秒、评审 411 毫秒、其中 HTTP 调用 58 毫秒。每项先收到错误格式再成功取得合规的 FAIL，共 4 次调用、44 个令牌，CNY 0.01002 与 USD 0.00250 分开返回。另测无报价、超时、无模型、空区间、跨仓库、旧记录和撤销授权后的汇总。毫秒数随负载变化，测试断言计时边界与分项求和关系，不把这组样本当作性能目标。

前端使用 Node 24.14.0、Vite 7.3.8，vue-tsc、生产构建和 Prettier 检查通过。[浏览器用例](../tests/fixtures/reviews/dashboard.mjs) 在 Chrome 159.0.8154.113 使用本地构建及拦截的 API 样本，验证 1400 和 390 像素宽度下三项趋势、旧记录、分币种小数精度、费用部分缺失和无模型调用。真实 API 另由上面的 PG 集成验证。

集成脚本使用带 host.docker.internal 支持的 Docker Desktop 和 Python 3 标准库，创建随机名称、随机回环端口的临时容器。脚本不读项目 .env，启动独立的本地模型替身，自动生成测试身份和临时密钥，测试结束只停止自身创建的容器。未启动依赖时，默认 Cargo 测试明确忽略 workflow，脚本单独运行此项，连接或断言失败会非零退出。重复执行 SQLx 迁移、登录、签名钩子、服务端 API、真实 Git 请求和回读均在隔离环境完成。worker 的 PG 领取和状态更新由测试驱动，直接调用生产 process，没有把它计为 Redis Streams 双进程故障恢复测试。

| 编号 | 实测与判定 |
|---|---|
| A03 | 在第二个空间和仓库为同一登录账号仅分配 observer，两个空间的远端仓库编号均为 1。会话可 GET 策略，但用当前版本 PUT 将 commit_mode 改为 latest 时返回 HTTP 403。再次 GET 内容和版本不变，策略历史总数仍为 0。无授权跨空间读取见 [foundation 验收](foundation.md)。 |
| A06 | 两个 PG 仓库绑定，目标复制后改为 latest，源仍为 each，目标审批人为空、无原评审。策略隔离通过，第二个远端接入未在本脚本重复验证。 |
| A07 | 真实 API 创建、试运行、发布、改草稿、再发布、回滚。第三版配置等于第一版，试运行无 Git 副作用。模型为本地替身。 |
| A08 | Gitea 实际构建 25 个提交，签名样本仅提供末次 SHA。each、push、latest 分别建 25、1、1 个快照，覆盖 25、25、1 个提交。实际截断回调另见 [forge 验收](forge.md)。 |
| A09 | 真实 PR 创建回调加十次重复签名样本，重复消费后两项结果、一条机器人汇总。真实用户申请和审批评论保留，机器人更新不循环。 |
| A10、A11 | 延迟执行旧任务后保留 SUPERSEDED，新快照不变。同一 head 的两个 PR 目标不同，前者获批时后者仍 BLOCKED。目标变化后重新拉取并重评。 |
| A12、A13 | 领域测试逐阶段交换必选失败、提示失败、人工复核、异常与超时，明确失败无法通过普通复核覆盖。实测必选失败和提示失败分开存储，判定仅针对本地 gate。 |
| A14 | 单测覆盖许可证允许、禁止、未知、组合、缺直接或间接路径和空报告。缺失必要证据不得 PASS。 |
| A15 | 同一次申请贯穿 Gitea PR #1 的申请、审批、原生合并与核销。本次作者和指定审批人的真实评论 ID 为 7、8，对应 EX-5。主动回调逐条验签，审批后本地为 APPROVED_EXCEPTION。作者在 Gitea 合并，远端回读 merged=true，真实合并事件处理后本地 MERGED，例外恰好一次 USED，原始 FAIL 保留。重复审批不能复用。 |
| A16、A17 | 自批被拒、网页驳回、并发撤销、调前过期时间、更新目标 SHA 后旧命令无效。权限收回的 PG 联动另见 [foundation 验收](foundation.md)。 |
| A18 | 个人模式下本地绑定所有者查询原生 owner 权限，自己 PR 为 PERSONAL_OVERRIDE，另一作者为 BLOCKED。没有以机器人身份解除保护，不能证明平台限制所有协作者。 |
| A19 | 故障注入占用远端写租约，观察 ERROR，人工重试原标记，保留两次尝试。模型格式错误两次后 ERROR。独立网关将有效 PASS 延迟 2 秒，必选项时限 1 秒，本次实测 1001 毫秒后 TIMEOUT。网关尝试发送迟到的 PASS 后，复查本地仍为 ERROR，Gitea 对应检查为 error，无 success。 |
| A21 | 两个并发 PG 领取只有一次成功，错误尝试号被拒，并发撤销只出现一次成功、一次 409。两个实际 Worker 的 Redis 领取恢复另见 [reviewhub](reviewhub.md)。 |
| A22 | 真实 Gitea 回读 pending 与 failure，API strict=false，始终明示仅报告、未强制保护。 |
| M5 | 使用 forge 统一接口，无真实 GitLab 授权，MR 原生强制检查与完整跨平台工作流待外部验证。 |

### 复核 A15 和 A19 的证据

* [workflow.rs](../backend/crates/reviews/tests/workflow.rs) 中的 `git_command` 通过 Gitea API 以不同用户身份发评论，按远端评论 ID 等待真实 Webhook，核对签名验证结果、作者、PR 号和正文。审批命令从该 PR 的机器人汇总中提取。测试进程在 ReviewHub 之外用隔离作者身份调用原生合并 API。核对同一例外时间线仅有 PENDING → APPROVED → USED。以新评论 ID 在已合并的 PR #1 和同头开放 PR #2 重发审批命令，例外及时间线保持不变，PR #2 仍为 BLOCKED。对已使用的例外再提交网页审批返回 409。编号为本次运行实测值，复跑时动态取得。这里验证的是平台 API 和主动回调，没有验证浏览器按钮或平台强制保护。
* [integration.py](../tests/fixtures/reviews/integration.py) 的 delayed-pass 模式通过回环 HTTP 服务延迟发送响应。在已具备个人放行资格的 PR 上绑定必选智能体，先确认评审超时，再用测试探针确认网关已尝试返回 PASS，随后再次读取报告、gate 和 Gitea 检查，按本次运行链接匹配远端结果。这覆盖实际 HTTP 等待期间触发的评审时限，模型内容由本地替身产生。

### 仅本地的提交报告

从迁移 0006 起，Gogs 和通用 Git 依据数据库中的实例类型分流，只为 Push 生成 Commit 任务。复制策略时保留的 PR 和合并前规则不会生成任务。服务跳过 PR 发现、评论命令和远端投递。一次推送在初始化和汇总时仍通过队列执行，完成后这两类记录的状态均为 `LOCAL_ONLY`，没有远端编号和投递尝试。模型失败、超时或需要人工复核时，应查看各项评审的原始结论。仅本地状态不代表检查通过。

汇总在同一事务中检查任务租约和快照版本，更新本地结论并记录审计。必选项失败会得到 `BLOCKED`，不能使用 PR 例外和个人放行。提示项保留原始失败，不阻断其他评审。部署前请先备份数据库，按顺序执行待应用的迁移至 0012，并同步更新 API、Worker 和前端。

限制与恢复。没有可验证的精确候选时不写成功检查。运行历史不因重试删除。对任务错误可用 retry，对错误配置发布或重绑旧版本，审批需要重新申请。若需应用回退，先暂停相关仓库与消费、保留 PG 数据，再恢复与已安装迁移和校验和兼容的应用（当前为 0012）。不要用删除评审表的方式回滚。
