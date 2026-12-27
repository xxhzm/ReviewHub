# Git 平台接口

除独立回调外，路径前缀为 `/api/v1`。所有管理接口使用服务端会话，列表返回 `{items,total}`，查询参数 page、page_size（默认 20，最大 50）、q。ID 为 UUID，external_id 和远端用户 ID 为十进制字符串。错误沿用 foundation。连接使用专用机器人令牌，评论作者不能用同一机器人账号。

| 方法和路径 | 输入 | 返回或说明 |
|---|---|---|
| GET /git-providers | 无 | 返回[六项接入能力](git-platforms.md)，无需分页。enabled 表示适配器可用，连接仍需地址许可和实例授权 |
| GET /git-instances | ?space_id= | 实例列表，每项含 id,space_id,provider,base_url,owner_id,api_version,capabilities |
| POST /git-instances | {space_id,provider,base_url,token} | 实例，provider 限 gitea、gitlab、github、forgejo、gogs、generic。原创建人使用同一个平台账号可更新令牌 |
| GET /git-instances/{id}/repos | 分页 | 可选仓库列表，每项含 external_id,path,default_branch |
| POST /repos/preflight | {instance_id,external_id,mode} | {external_id,path,default_branch,permissions,protection,ready,warning}，只读探测 |
| POST /repos | 同预检，mode 为 team/personal | 仓库。自动安装订阅，缺权限时 status=pending，last_error 给出原因 |
| GET /repos | ?space_id=&status= | 显式授权的仓库列表 |
| GET /repos/{rid} | 无 | 仓库详情 |
| PATCH /repos/{rid} | {version,status:"detached",confirm:true,delete_hook:false} 或 {version,mode,confirm:true} | 解除绑定或所有者确认切换模式。重新绑定需所有者提交 {version,status:"pending",confirm:true} 再 repair |
| GET /repos/{rid}/hook | 无 | 仓库及订阅详情，含 endpoint,remote_id,permissions,protection,verified_at,checked_at |
| POST /repos/{rid}/hook/ensure、repair、test、pause | 无请求体 | 仓库及订阅详情。repair 恢复暂停并重新探测。test 请求测试投递，轮询 verified_at 确认 |
| GET /repos/{rid}/deliveries | 分页，q 可过滤事件类型 | 每项含 id,kind,verified,accepted,reason,duplicates,job_id,job_status,replays,created_at |
| POST /repos/{rid}/deliveries/{did}/replay | {replays:0}，传当前重放次数 | {job_id}，仅活动仓库已验签且可重放的事件 |

仓库响应示意（节选）

```json
{"id":"10000000-0000-4000-8000-000000000001","space_id":"10000000-0000-4000-8000-000000000002","instance_id":"10000000-0000-4000-8000-000000000003","provider":"gitea","external_id":"1","path":"example/demo","default_branch":"main","mode":"team","status":"active","version":2,"last_error":null,"last_event_at":null,"verified_at":null,"strict":false,"warning":"仅报告，未强制保护"}
```

## 连接、权限与回调

1. 生产为 API 和 Worker 配置同一 `FORGE_ALLOWED_URLS`，例如 `https://git.example.org,https://gitlab.example.org`，逗号分隔、精确匹配根地址。留空拒绝连接。不得带用户信息、查询串、片段或 API 版本后缀。仅 demo 接受回环、`http://gitea:3000` 等指定主机的 HTTP。Git 客户端禁止重定向和环境代理，连接 4 秒、请求 12 秒。
2. 设置 Git 可达的 HTTPS `HOOK_BASE_URL`，留空采用 `PUBLIC_BASE_URL`。生产保留 TLS 校验。demo 容器通常使用 `http://web:8080`，同时在隔离 Gitea 允许该回调主机。浏览器报告链接始终用 PUBLIC_BASE_URL。生产不加载任何夹具路由。
3. 实例的空间管理员须有 connect 权限。使用专用机器人令牌，授权读取用户、仓库、PR 和变更、管理钩子、写评论和提交状态。Gitea 需要仓库管理权并授予相应 repository、issue 和用户读取范围。GitLab 需要项目 Maintainer 及相应 API 权限。仅令牌接入者可用这份授权浏览和新接仓库，实例以空间、平台、根地址唯一，重新授权核对本地用户及远端数字用户 ID。GET 响应不返回令牌或钩子密钥。
4. 创建实例后，在同一实例完成个人 Git OAuth 绑定再选择个人模式。个人模式只允许已核验的 Git 仓库所有者，Gogs 和通用 Git 仅允许团队模式。团队转个人前应明确提示其余成员将停用，审批授权可能失效，原生必需检查不会自动解除。只有仓库所有者可确认。原生权限无法证实、仓库归档、镜像、存在保护规则时，`native_merge` 返回 false。该方法无目标分支参数，故对任意保护规则保守处理。程序不执行合并。
5. 预检检查平台角色、仓库属性、PR 开关、钩子列表、默认分支保护和 GitLab 的流水线限制。permissions.write_evidence 为 `role_only` 表示使用角色推断写权限。只读预检不能证明特定 PAT 可以写评论、状态或钩子。安装失败保留 pending 和 last_error。修正权限后重新授权并 repair。完全无法读取仓库时返回 403。仓库首次创建时同事务授予显式仓库 owner。
6. 使用 hook/test 发起投递，再轮询 verified_at 是否晚于测试前的值，结合 deliveries 查看验签和跳过原因。active 代表已安装，签名确认时间独立显示。GitLab 的 test/push_events 可能发送真实 Push 形状的载荷，请在授权测试仓库验证。Gitea 测试 Push 的 before 与 after 相等，记录但不评审。
7. pause 在本地停止接收新任务，保留远端订阅。解除绑定应先核对远端必需检查，避免停投后阻塞后续 PR。默认保留钩子。显式 delete_hook 只删除远端 ID 及完整 URL 均匹配的条目。解除后轮换独立密钥，旧请求不可重用。远端回调被替换或冲突时停止覆盖，请人工核对。

示例请求体和预检响应，令牌占位不可使用。

```json
{"space_id":"10000000-0000-4000-8000-000000000002","provider":"gitea","base_url":"https://git.example.org","token":"<专用令牌>"}
```

```json
{"instance_id":"10000000-0000-4000-8000-000000000003","external_id":"1","mode":"team"}
```

```json
{"external_id":"1","path":"rhlab/sample","default_branch":"main","ready":true,"permissions":{"read":true,"hooks":true,"pull_comment":true,"pull_requests":true,"status":true,"write_evidence":"role_only"},"protection":{"available":true,"branch":"main","enable_status_check":true,"status_check_contexts":["reviewhub/gate"],"block_on_outdated_branch":true,"block_admin_merge_override":true,"strict":false,"warning":"仅报告，未强制保护"},"warning":"仅报告，未强制保护"}
```

独立入口为 `POST /hooks/{provider}/{endpointId}`，最大 2 MiB。Gitea 以原始字节验证 X-Gitea-Signature 的 HMAC-SHA256，GitLab 用恒定时间比较 X-Gitlab-Token。校验绑定平台和仓库数字 ID，评论还要校验事件发起人与作者数字 ID。只处理新增 PR 评论，忽略机器人自身、可识别机器人、编辑及非 PR 留言。GitLab webhook-id 或 Idempotency-Key 优先，Gitea 使用 X-Gitea-Delivery，评论按仓库及评论数字 ID 去重。数据库只保存加密的规范事件，原始正文和签名不进日志。验签失败按端点和分钟合计，拒绝请求不能抢占有效投递键。

验签与绑定错误返回 403，未知或解除的回调返回 404，超限 413，写库失败返回 5xx。有效投递、重复或忽略均返回 202。投递与 events Outbox 在同一事务，队列载荷仅为 `{"delivery_id":"…"}`。列表不展示事件原文。只有 connect 角色可重放 active 仓库已核验且上次任务为 done/dead 的非评论事件。replays 作为乐观锁，条件不符返回 409。禁止重放审批命令。重放操作追加审计。

## 平台能力与边界

实例 capabilities 的各项含 state、checked_at、evidence。Gogs 和 GitHub 标明所用 REST 接口代际，其余从版本接口读取。其他能力按契约列出 supported、unsupported、unknown，不能视作当前令牌的实测写权限。仓库权限、投递与保护探测单列。六项接入的 strict 都为 false，均为 **仅报告，未强制保护**。

| 项目 | Gitea 1.25.3 API v1 | GitLab API v4 |
|---|---|---|
| 仓库读取与订阅 | 按 /repositories/{id} 解析当前路径，查找、创建、更新、测试、删除已验证 | 按 projects 数字 ID，契约夹具验证创建、更新 |
| 事件 | push、pull_request、pull_request_sync、issue_comment、pull_request_comment 实测，关闭与合并用契约测试 | Push Hook、Merge Request Hook、Note Hook 契约测试 |
| 提交和 PR | sha + not 排除旧图，读取 PR 提交及 .diff | ref_name 版本区间、MR commits、diffs 和当前目标分支 SHA |
| 回写 | PR 评论创建及修改、SHA 检查实测。无原生提交评论，明确降级为检查摘要及链接 | MR Notes、提交 Discussions 可回读更新。failure/error 映射为 failed，均仅夹具验证 |
| 权限与候选 | 读取保护规则及 owner 权限，无法证明候选精确隔离 | 读取项目权限、分支保护和流水线限制，合并结果流水线与原生按钮待外部验证 |

按当前 PR 源和目标快照检查，读取提交集及变更前后重复核对。新分支从 after 遍历可达历史，删除分支不执行提交评审。强推用图差，回退到祖先时重查当前 tip。最多 50 页、1500 条和累计约 12 MiB，单响应 6 MiB，文本变更 256 KiB。超限、二进制、可识别折叠或缺失变更均报错，不能作为完整评审依据。GitLab 服务端静默裁剪仍有风险。Gitea 1.25 和 Forgejo 15 单个 PR 评论和保护列表忽略分页，读取单份有界响应。

按仓库和目标使用短期 PostgreSQL 租约串行化远端操作，事务外执行 HTTP。已接仓库出现 429 时按数字秒 Retry-After 登记实例限流窗口，后续 Worker 创建客户端也会遵守，未提供时默认 30 秒。评论只更新相同机器人 ID 和首行精确标记匹配的条目，重试前从平台查证。检查先比对最新同上下文的作者、状态、摘要、链接。Gitea 写 state，读 status 优先并兼容 state。reviews 决定策略、过期判断、状态和重试。管理员不要把仅报告的 `reviewhub/pr-N` 当作已能精准放行的必需检查。

### GitHub 和 GitHub Enterprise Server

使用 `github`，云端实例填写 `https://github.com`，API 和 Worker 都需设置 `FORGE_ALLOWED_URLS=https://github.com,https://api.github.com`。企业版填写管理员许可的 HTTPS Web 根地址，REST 使用同源 `/api/v3`。请勿填写 API 地址。凭据使用专用账号令牌，需读取用户和仓库内容、管理仓库钩子、读写 PR 讨论和 Commit 状态。分支保护读取权限单独核验，403、404 不代表分支无保护。GitHub 和 Forgejo 的 `native_merge` 始终保守返回 false。

- 使用 [web 钩子](https://docs.github.com/en/rest/repos/webhooks)，配置 JSON、TLS 校验、push、pull_request 和 issue_comment。测试调用 pings。校验原始正文的 [X-Hub-Signature-256](https://docs.github.com/en/webhooks/using-webhooks/validating-webhook-deliveries)，要求 `sha256=` 前缀。事件名和去重键来自 X-GitHub-Event 和 X-GitHub-Delivery。仅接收带 `issue.pull_request` 的新增讨论评论，发起人 ID 必须等于评论作者 ID，代码行评论和审批 Review 不执行命令。回写使用 [Issue Comments](https://docs.github.com/en/rest/issues/comments) 和 [Commit Statuses](https://docs.github.com/en/rest/commits/statuses)，提交不单独发评论。
- 普通和强制推送按完整 SHA [比较提交](https://docs.github.com/en/rest/commits/commits)，逐页核对基线、总数、重复项和最后一项。新分支从 tip 分页遍历，删除不评审。无法取得比较结果时停止，避免仅根据事件载荷判断覆盖。[PR 列表接口](https://docs.github.com/en/rest/pulls/pulls)的单个 PR 提交列表上限为 250，超过时按固定的目标和源 SHA 比较并核对 PR 提交数。差异使用 `application/vnd.github.diff`，核对文件数、新增和删除行数。单提交的文件元数据单独分页，最多 1500 个文件。无文本变更、二进制、超限或统计不符均报错。
- GitHub 和企业版目前只通过契约验证，待有授权的实例实测。浏览器 OAuth 的配置见[身份绑定](foundation.md#oauth)。

### Forgejo

使用 `forgejo` 和实例 Web 根地址。按 [Forgejo Webhook 文档](https://forgejo.org/docs/latest/user/repository/webhooks/)配置 `type=forgejo` 的 JSON 钩子，使用 X-Forgejo-Event、X-Forgejo-Delivery 和原始正文 HMAC-SHA256 的 X-Forgejo-Signature。即使同一次请求带其他平台的兼容头，也只读取本平台字段。仓库、Push、PR、差异、讨论评论及状态使用 API v1。实测范围仅为下方隔离版本。

### Gogs 和通用 Git

这两项接入只管理团队仓库的 Push 订阅。预检确认可管理钩子后允许安装，无需 PR 和检查权限。禁止个人模式和 PR 事件，开放 PR 列表直接返回空。远端评论和状态方法明确报不支持。评审请在 ReviewHub 内查看，`LOCAL_ONLY` 表示本地报告。

- Gogs 0.13.3 用专用 PAT 连接 `/api/v1/user`，不请求不存在的版本接口。按单次 `/user/repos` 列表匹配数字 ID 后在当前仓库路径再次核对。钩子列表也只读一次，配置 [type=gogs](https://github.com/gogs/docs-api/blob/master/Repositories/Webhooks.md) 和 push。验签与去重只用 X-Gogs-Signature、X-Gogs-Event 和 X-Gogs-Delivery。没有测试投递接口，`hook/test` 返回 400，须由真实推送确认。提交图逐项读取，文本变更基于 Git 对象，归档仅读目录核对文件模式，不解压执行。限制及复现见 [Gogs 实测记录](gogs.md) 和 [gogs-verify.py](../scripts/gogs-verify.py)。
- [Gogs 0.13.3 PATCH](https://github.com/gogs/gogs/blob/v0.13.3/internal/route/api/v1/repo/hook.go) 不更新密钥。普通暂停和恢复复用钩子。解绑时如保留钩子，0005 增加的 `recreate_on_rebind` 会记录换密需求。再次接入时核对旧 ID、类型和回调 URL，删除旧钩子并回查确认，再持久化清除旧 ID，重建后回读确认。失败保留 pending，可 repair 重试。未能确认归属时请管理员人工核对。
- 通用 Git 使用[只读镜像协议](git-platforms.md)，需填写管理员部署的网桥地址和独立的网桥令牌，切勿传入托管平台令牌。接入核验 `reviewhub-git-bridge/1` 协议及网桥身份，订阅只发 push，测试事件 before 与 after 相同。每个回调端点拥有独立密钥，按协议只读取 X-Gitea 系列头，平台名与绑定必须一致。

## M0、M2、M5 验收记录

2026-12-27，macOS arm64，Docker 29.2.1，Rust 1.101.0，PostgreSQL 16.16，Gitea 1.25.3 rootless，镜像索引 `sha256:68362381faad5f237edda9cf2d81a72acb42ec52968ace3da80a1b112ddbd815`。根目录执行，需预先拉取 gitea/gitea:1.25.3-rootless 和 postgres:16-alpine。脚本仅创建随机名称及回环随机端口的临时容器，回调依赖 Docker Desktop 的 host.docker.internal。脚本退出时只停止自己创建的容器。

```bash
export RUSTUP_HOME="$PWD/.local/rustup" CARGO_HOME="$PWD/.local/cargo"
export PATH="$CARGO_HOME/bin:$PATH"
(cd backend && cargo fmt -p forge -- --check && cargo clippy --locked -p forge --no-deps --all-targets -- -D warnings && cargo test --locked -p forge)
FORGE_INTEGRATION=1 python3 scripts/forge-probe.py
```

本次常规测试通过 21 项，默认忽略 1 项容器测试，上述脚本单独执行该项。脚本生成平台用户、临时仓库 rhlab/sample 及试验钩子，Rust 测试另装一个受管钩子并启动真实 Axum 回调、运行 0001、0002 和 0005 迁移。测试未启动模型、Redis 消费者或策略 Worker。以下结果仅涵盖适配器。

| 编号 | 操作与证据 | 结论 |
|---|---|---|
| A05 | 只读 PAT 接入 pending，换授权后原仓库 active，重复 POST 和模拟远端成功后本地 remote_id 遗失再 repair，始终只有一个受管钩子。显式解绑后测试钩子仍在，恢复后旧签名 403 | 通过，模拟丢失本地确认。GitLab 夹具在保存钩子后返回 504，客户端通过列表确认原记录 |
| A08 | 在隔离容器内一次 git push 25 个提交，真实回调只带 5 个，按 before/after 查询恰好 25 个，PR 含原始提交共 26 个 | 补齐通过，批次策略由 reviews 验证 |
| A09 | 同一签名请求投递 10 次，duplicates=9，绑定一个 job_id。无效签名 403，暂停后不入队。真人复制机器人标记仍保留原评论，机器人新增和编辑不回流。已完成的 Push 可重放，旧计数重试被拒 | 通过，业务乱序收敛由 reviews 验证 |
| A10、A11 | 临时 PR #1、#2 的 topic 同头，目标 main 和 release 不同。查询 topic 命中两条，main 仅一条。更新源后拒绝旧 SHA 评论。目标变化和状态串用见下表 | 快照识别通过，不能保证原生候选隔离 |
| A19 | 机器人评论 first→updated→updated 复用 ID 7。检查 pending→failure→failure 最终仅两条记录 | 重试幂等通过。GitLab 夹具模拟评论和检查落地后返回 504，重试未重复创建。未覆盖真实传输超时或模型异常 |
| A22 | 两个平台均返回 strict=false 和警告。临时仓库有保护时 native_merge 返回 false，移除本次规则后仅真实 owner 返回 true | 降级与权限实测通过 |
| A24 | Gitea 实际回调、PG 入队、评论、检查和原生合并区已验证。GitLab 仅用 tests/fixtures/git 和本地 HTTP 契约服务验证令牌、MR、提交、评论更新、状态去重 | Gitea 适配器通过，GitLab 待外部实例授权，未证明全应用端到端 |

### 六平台扩展复验

2026-12-27，在本机独立容器中以相同的 Rust、回调和 PostgreSQL 测试流程分别验证 Gitea 和 Forgejo。Forgejo 使用 [官方 rootless 镜像](https://forgejo.org/docs/latest/admin/installation/docker/) `codeberg.org/forgejo/forgejo:15.0.15-rootless`，拉取摘要 `sha256:976f532ed1953db0464b45f7efacaf5a28da77b57cd2ce56fb5c00a4bc2d8507`。预先拉取 PostgreSQL 后，从根目录执行。

```bash
docker pull codeberg.org/forgejo/forgejo:15.0.15-rootless
FORGEJO_INTEGRATION=1 python3 scripts/forge-probe.py
```

- Forgejo API 版本返回 `15.0.15+gitea-1.22.0`。只读授权 pending，补充权限后安装成功。真实 Push 35 个提交，回调仅 15 个，按范围跨页查询得到 35 个，PR 查得 36 个。两条 PR 同步事件持久化，真人评论保留，机器人创建与更新复用同一 ID。pending、failure、failure 最终两条状态。根提交、无效签名、重复、暂停、受管删除和密钥轮换通过。关闭和合并事件仅在本地样例验证，未测试原生合并按钮。
- Gitea 的 25 个提交真实推送、PR、评论、状态和下方保护规则实验已复跑。两个脚本模式均会额外启动仅回环可达的 HTTP 夹具，配合临时 PG 校验 GitLab、GitHub、Gogs 和网桥接入。GitHub 夹具覆盖 307 不跟随、授权头、分页和提前截断、251 个提交的 PR、两类差异、真实作者字段、写入后 504 和重复投递。Gogs 夹具覆盖换密删除失败后重试及创建响应丢失。网桥夹具覆盖协议拒绝、无写权限安装和本地报告分流。夹具不能证明真实平台授权或远端写入。
- [Gogs 0.13.3 独立验收](gogs.md)使用真实私有测试仓库验证 7 次签名 Push 和重绑后的新钩子，37 组报告对应的 74 条回写均为 LOCAL_ONLY。网桥和 Gogs 的整套评审流程另见[测试说明](testing.md)。

### A08 新分支首次推送与根提交

2026-12-27 在临时 Gitea 1.25.3 仓库实测，`auto_init` 创建的提交 `fc79ee07a9` 的 `parents=[]`，文件树包含 10 字节、两行的 README.md。只读 `GET /api/v1/repos/{owner}/{repo}/git/commits/{sha}.diff` 返回 HTTP 200、281 字节，首行是 `commit <完整 SHA>`，随后是作者、日期和提交消息，最后才是完整的 `diff --git` 补丁。原先只认第一行的判断误拒这类变更。

现在仅在 Gitea 单提交带此前言时核对提交 API 的完整 SHA 和空父列表，移除前言，再按同一 SHA 从 `/git/trees/{sha}?recursive=true` 核对文件树未截断、总数、各文件路径和模式、对象编号前缀、新增行数及原文件字节数。原始响应仍受 256 KiB 上限约束。树或补丁缺失、只有空文件、二进制、非 UTF-8、特殊文件以及无法与文件树精确匹配的 Git 转义路径均返回错误。没有放宽 PR 或 GitLab 的读取条件。

用上述 `FORGE_INTEGRATION=1` 命令复跑，新分支从全零 before 到 topic 头提交查询恰好两项，第一项为初始化根提交，补丁以 `diff --git a/README.md b/README.md` 开头且包含两行新增内容。另在同一临时仓库创建四个独立根提交，嵌套目录、空格路径、CRLF 和无末尾换行的组合通过，空树、内含 NUL 的二进制和 270000 字节单文件均拒绝。单元测试还覆盖伪补丁消息、父列表缺失、SHA 错误、树截断、漏文件及漏字节。以上仅验证评审输入，未重跑双 Worker 或改动已存评审结论。

### 保护分支原生证据

用本次临时仓库管理员登录，读取原生 `/rhlab/sample/pulls/{n}/merge_box` 返回的合并提示与前端 `canMergeNow`。测试专用规则 main 启用必需检查 reviewhub/gate、阻止过期分支、禁止管理员强行绕过。直接在临时仓库写入测试状态验证平台行为。未执行合并。

| 步骤 | PR #1，目标 main | PR #2，目标 release |
|---|---|---|
| 源 ec4a7c2211，目标 3ead14484e，检查 failure | 必需检查未通过，false | 未作断言 |
| 同源检查 success | 允许合并，true | 同样显示该 SHA 的成功检查，true |
| main 前进至 a95e7db51a，源未变 | 仍显示检查成功，但分支过期，false | 未过期，true |

此结果说明按 SHA 的状态可被其他目标看到。Gitea 管理员应在隔离仓库核验过期限制、管理员绕过及必需上下文，先确认候选精确绑定再配置生产阻断。GitLab 管理员需核验流水线必须成功、外部状态附着的流水线、合并结果流水线或合并列车及授权级别。系统不会自动更改保护分支。

官方核对依据包括 [Gitea 1.25 Webhook](https://docs.gitea.com/1.25/usage/repository/webhooks/)、[分支保护](https://docs.gitea.com/1.25/usage/access-control/protected-branches/)、[提交区间实现](https://github.com/go-gitea/gitea/blob/v1.25.3/routers/api/v1/repo/commits.go) 和 [对应版本 OpenAPI](https://github.com/go-gitea/gitea/blob/v1.25.3/templates/swagger/v1_json.tmpl)。GitLab 核对了 [项目钩子](https://docs.gitlab.com/api/project_webhooks/)、[事件](https://docs.gitlab.com/user/project/integrations/webhook_events/)、[提交与状态](https://docs.gitlab.com/api/commits/)、[MR](https://docs.gitlab.com/api/merge_requests/)、[Notes](https://docs.gitlab.com/api/notes/)、[Discussions](https://docs.gitlab.com/api/discussions/)、[合并检查](https://docs.gitlab.com/user/project/merge_requests/auto_merge/) 和 [合并结果流水线](https://docs.gitlab.com/ci/pipelines/merged_results_pipelines/)。
