# Foundation 前端接口

以下路径相对 `/api/v1`，同源 JSON，fetch 使用 credentials: 'same-origin'。会话由服务器 Set-Cookie 写入 rh_session（HttpOnly，SameSite=Lax，HTTPS 时 Secure），前端不保存登录令牌。错误读取 {code,message,trace_id}。401 回登录，403 提示无权，409 刷新状态，429 稍后重试，503 服务暂不可用。列表 {items,total}，可传 page 从 1 起、page_size 从 1 到 100，默认 20。

## 登录和邀请页面

- GET /auth/config 返回 registration_mode（open 或 invite）、sms_enabled、sms_registration、github_enabled 和 github_registration。POST /auth/login {email,password} 与 GET /me 返回用户 ID、邮箱、is_admin、has_password、phone_masked、github_login。尚未绑定邮箱时 email 为空字符串，按用户 ID 识别账号。POST /auth/logout 无请求体 → {ok:true}。密码 12 到 256 字节。管理员用 CLI 创建，无默认密码。完整的[快捷登录流程](quick-login.md)和[邮箱补绑](quick-settings.md)另列。
- POST /auth/register {email,password,invitation_id?,token?} → {ok:true}。仅邀请模式需提供最后两项，注册时保留邀请参数。POST /auth/verify {email,code} → {ok:true}，再登录。邮箱验证码为字符串，有效 10 分钟，最多 5 次。POST /auth/forgot {email}，再 POST /auth/reset {email,code,password}，均返回 {ok:true}。重置使已有会话失效。
- GET /spaces → 列表 {id,name,kind,owner_id,role,version}，注册自动建个人空间。POST /spaces {name} 建团队。切换时保存选中空间 id 并按空间重载资源。
- POST /spaces/{sid}/invitations {email,role} → {id,email,role,expires_at,...}。邀请链接 `/?invite_id=<uuid>#invite_token=<token>`，页面先取 location.search 与 hash，用 history.replaceState 清理地址栏，临时保留到注册验证、登录结束。POST /invitations/{id}/accept {token} → {space_id}，邮箱必须与登录账号一致。GET /spaces/{sid}/invitations 列表带 status，DELETE /spaces/{sid}/invitations/{id} 撤回。邀请邮件单次有效 48 小时。不能在前端日志记录令牌。
- GET /spaces/{sid}/members 和 GET /repos/{rid}/members → 列表 {user_id,email,role,active,version}。PUT /spaces/{sid}/members/{uid} 或 /repos/{rid}/members/{uid} {role,active,version?}，active=false 停用。普通角色 reviewer、developer、observer，只有所有者可分配 admin。POST /spaces/{sid}/transfer 或 /repos/{rid}/transfer {user_id,version?}。
- GET /repos/{rid}/effective-permissions?user_id=可选 → {user_id,role,permissions:[...]}。GET /repos/{rid}/roles → {items:[{role,permissions:[...]}],total,version}，PUT 同路径 {role,permissions:[...],version}。

## 页面状态与请求示例

- 先请求 `GET /me` 恢复账号，再加载 `GET /spaces`。页面只保存用户资料和选中的空间 ID。向同一源发 JSON 请求，实际浏览器地址必须与 `PUBLIC_BASE_URL` 的协议、域名和端口相符。GET 会话失效后清理旧空间数据并返回登录页。密码登录成功不需要读取 Set-Cookie。会话绝对期限 12 小时，退出后清理前端状态。
- `GET /me/sessions` 列出本账号当前有效的会话，含 `id,created_at,expires_at,current`。用 `DELETE /me/sessions/{id}` 注销单个会话，返回 `{"ok":true}`。注销当前会话建议调用 `POST /auth/logout`，同时清除浏览器 Cookie。
- 邮箱先去两端空白并转小写。验证码是 8 位数字，前导零需保留。再次发送会使旧码失效。已有账号重复注册、未知账号请求重置均使用通用成功文案，避免直接暴露邮箱是否存在。`/auth/verify` 成功后账号才存在，并自动创建个人空间。
- 邀请页在路由初始化前解析链接，尤其注意 hash 路由。令牌只保留在当前页面内存，不写 localStorage 或错误上报。刷新丢失可从原邮件重新打开。只要还没接受邀请，都不应把该团队加到空间列表。登录用户可用 `GET /me/invitations` 查看待接受的 `id,space_id,name,email,role,created_at,expires_at,status`，仍需邮件中的令牌。错账号提示切换，撤回或过期提示重新申请。错误令牌限 5 次，撤回和已使用状态都不可恢复。接受成功后重载空间并选中响应里的 space_id，再查询该空间中用户有权访问的仓库。
- 团队邀请状态为 `pending`、`accepted`、`revoked` 或 `expired`。发信失败返回 503 并撤销该邀请，发送成功以 SMTP 服务器接收为准。列表使用 `q` 过滤名称、邮箱或操作名，传 `sort=asc` 正序，默认按创建时间倒序。
- 所有变更可传随机 `Idempotency-Key`。主程序会对重复请求返回 409 和已知的原状态头 `idempotency-original-status`。请重新查询最新状态，每个独立操作用新键。

```ts
// 同一登录、注册页面内运行。不要输出 body 或邀请令牌。
const url = new URL(location.href)
const invitation_id = url.searchParams.get('invite_id')
const token = new URLSearchParams(url.hash.slice(1)).get('invite_token')
if (invitation_id && token) {
  url.searchParams.delete('invite_id')
  url.hash = ''
  history.replaceState(history.state, '', url)
}

async function post(path: string, body: unknown) {
  const res = await fetch('/api/v1' + path, {
    method: 'POST', credentials: 'same-origin',
    headers: { 'Content-Type': 'application/json', 'Idempotency-Key': crypto.randomUUID() },
    body: JSON.stringify(body)
  })
  const data = await res.json()
  if (!res.ok) throw new Error(data.message + ' ' + data.trace_id)
  return data
}
// 新账号先 post('/auth/register', {email,password,invitation_id,token})
// 收到验证码后 post('/auth/verify', {email,code})，已有账号跳过这两步。
async function signIn(email: string, password: string) {
  const user = await post('/auth/login', {email, password})
  return user
}
// 用户确认后独立执行。邀请失效不影响已经建立的登录会话。
async function join() {
  if (!invitation_id || !token) throw new Error('请打开完整邀请链接')
  return post('/invitations/' + encodeURIComponent(invitation_id) + '/accept', {token})
}
```

## 权限与所有权

空间和仓库是两层授权。接入仓库的所有者由 forge 同事务写入，其他成员必须显式授权。个人空间不可邀请或转让。个人模式仓库只接受所有者访问，转换模式与 Git 归属验证属于 forge。平台管理员不能访问企业工作区、仓库或评审详情，即使已经加入团队。

| 角色 | 默认权限 |
|---|---|
| owner | view, manage, connect, invite, request, approve, merge, owner, audit |
| admin | view, manage, connect, invite, request, merge, audit |
| reviewer | view, request, approve, merge, audit |
| developer | view, request, merge |
| observer | view |

- 成员修改返回 `{user_id,role,active,version}`。新增仓库成员时可带 `version:0`，已有成员提交列表里的版本。停用空间成员连带停用其仓库授权，重新启用空间成员后必须逐仓重新授权。空间与仓库所有者不能被直接停用或降级，须先移交。移交给当前已验证且有效的成员，原所有者改为 admin，返回 `{owner_id,version}`。
- 只有仓库所有者可改角色矩阵。保持 view，禁止分配 owner 权限，invite 只允许保留给 admin。普通管理员不能调整同级、所有者、自己或使用自定义权限的角色。示例 `PUT /repos/{rid}/roles` 请求 `{"role":"reviewer","permissions":["view","audit"],"version":1}`，响应 `{"role":"reviewer","permissions":["view","audit"],"version":2}`。矩阵版本与仓库版本共用。权限预览默认本人，查看他人需 invite 权限。预览表达本地权限，审批指派、PR 作者与 Git 原生权限须另行验证。
- 修改角色和成员使用行锁及版本检查。拒绝自提权、直接移除所有者等行为时提交 `authorization.denied` 审计。权限每次从 PG 读取。修改矩阵会触发 repo_members 更新，配合 0003 的失效触发器把有关快照改为 dirty/PENDING，后续重新对账由 reviews 处理。

## OAuth

1. 在受信任的 [Gitea](https://docs.gitea.com/development/oauth2-provider/)、[GitLab](https://docs.gitlab.com/api/oauth2/)、GitHub.com、GitHub Enterprise Server（GHES）或 Forgejo 注册机密客户端，精确回调地址为 `PUBLIC_BASE_URL/api/v1/auth/oauth/{id}/callback`，id 是 Git 实例 UUID。授权地址必须能被浏览器访问。
2. 企业可以邀请平台管理员作为观察者。管理员接受邀请后，通过 `GET /system/git-oauth` 查看获授权的登录实例，调用 `PUT /git-instances/{id}/oauth`，入参 `{client_id,client_secret,version?}`，返回 `{instance_id,version,redirect_uri}`。首次可省略版本，更新需带当前版本。密钥仅写入，不回显。授权端点来自已接入的 Git 实例，不接受前端传入回调目标。
3. `GET /me/identities` 列出有权访问且已配置 OAuth 的实例，含 `id,instance_id,base_url,provider,space_id,version,external_id,created_at`。external_id 为空表示尚未绑定。先用已验证的账号登录，`POST /auth/oauth/{id}/bind`，返回 `{authorization_url}`，用 `location.assign` 顶层跳转。以后登录页以实例 UUID 调用 `POST /auth/oauth/{id}/login`，响应及跳转相同。匿名用户不能枚举全站私有实例，登录界面需提供实例 ID 输入或保存已选实例。
4. `GET /auth/oauth/{id}/callback?code=…&state=…` 校验 5 分钟一次性的 state、浏览器 Cookie、实例及客户端版本。绑定还校验发起会话。除 GHES 外均使用 S256 PKCE，授权端发送 challenge，换令牌时发送原始 verifier。仅以实例和不可变外部 ID 定位已绑定用户。成功 303 到根页，重新请求 /me。失败后重新发起，每个浏览器同时保留一个 OAuth 流程。
5. `DELETE /me/identities/{id}` 解除本人对该实例的绑定，并注销除当前会话外的全部登录，返回 `{"ok":true}`。

### 端点、权限与边界

配置客户端、发起登录或绑定、处理回调时都重新检查同一实例地址。生产要求 HTTPS，`FORGE_ALLOWED_URLS` 逐项精确允许根地址。GitHub.com 需要同时允许 `https://github.com,https://api.github.com`，配置界面仅填前者。GHES 填企业实例的 Web 根地址，所有请求留在该源。演示 HTTP 仅用于回环地址或与平台匹配的内部 Gitea、GitLab 服务名。Gogs 和通用 Git 不支持 OAuth，即使有残留客户端记录也拒绝授权。

| 平台 | 授权 / 令牌路径 | 获取不可变账号 ID | 请求的 scope 与 PKCE |
| --- | --- | --- | --- |
| Gitea | `/login/oauth/authorize`、`/login/oauth/access_token` | 同源 `/api/v1/user` | `read:user`，S256 |
| GitLab | `/oauth/authorize`、`/oauth/token` | 同源 `/api/v4/user` | `read_user`，S256 |
| [GitHub.com](https://docs.github.com/en/apps/oauth-apps/building-oauth-apps/authorizing-oauth-apps) | Web 源 `/login/oauth/authorize`、`/login/oauth/access_token` | 仅 `https://api.github.com/user` | `read:user`，S256 |
| [GHES 3.23](https://docs.github.com/en/enterprise-server@3.23/apps/oauth-apps/building-oauth-apps/authorizing-oauth-apps) | 同源 `/login/oauth/authorize`、`/login/oauth/access_token` | 同源 `/api/v3/user` | `read:user`，该版本不支持 PKCE，因此不发送 challenge 和 verifier。保留客户端密钥和一次性 state 等校验 |
| [Forgejo](https://forgejo.org/docs/latest/user/authentication/oauth2-provider/) | `/login/oauth/authorize`、`/login/oauth/access_token` | 同源 [REST API](https://forgejo.org/docs/latest/user/api/usage/) 的 `/api/v1/user` | 请求 `read:user`，S256。官方说明部分版本未实施 OAuth 范围限制，令牌可能拥有用户的全部权限 |

仅为受信任的身份提供方启用 OAuth。Git 仓库机器人凭据与个人 OAuth 客户端分开配置。服务端使用表单换令牌，指定 `Accept: application/json` 和 [User-Agent](https://docs.github.com/en/rest/using-the-rest-api/getting-started-with-the-rest-api) `ReviewHub`，用 Bearer 令牌读取用户 ID。换令牌和查询账号均禁止跟随重定向，拒绝非成功响应、空令牌和无效账号编号。访问令牌和刷新令牌都不持久化，也不用于仓库操作。

### Docker 演示环境中的 Gitea

在 Compose 的 `GITEA_PORT` 设置宿主机端口，默认 13000。`deploy/demo.yaml` 将它作为 `DEMO_GITEA_PORT` 传给 API，与 Gitea 发布端口和 ROOT_URL 保持一致。修改端口后重建或重新创建 API 和 Gitea 容器，从 Docker 宿主机上的浏览器操作。

仅在 `APP_PROFILE=demo`、提供商为 `gitea` 且实例地址精确为 `http://gitea:3000` 时，登录和绑定返回的浏览器授权地址使用 `http://127.0.0.1:13000/login/oauth/authorize` 或配置的对应端口。API 在容器网络内继续访问 `http://gitea:3000/login/oauth/access_token` 和 `http://gitea:3000/api/v1/user`。回调地址仍由 `PUBLIC_BASE_URL` 决定。

`DEMO_GITEA_PORT` 只接受 1 至 65535 的十进制数字。缺失或无效时保留原实例地址，不接受 URL 或自定义主机。生产环境、其他提供商和其他实例均不使用此映射。

## 消息、审计、设置

| 路径 | 入参 | 响应 |
|---|---|---|
| GET /notifications | 可选 space_id、repo_id、q、分页 | items 含 id,space_id,repo_id,action,event_id,created_at,read_at |
| POST /notifications/{id}/read | 无 | {ok:true}，只可标记本人消息 |
| GET /audit-events | 可选 space_id、repo_id、q、分页 | items 含 id,space_id,repo_id,user_id,action,detail,created_at,trace_id |
| GET /system/settings | 系统管理员 | {registration_mode,identity_retention_days,version,profile,smtp_configured,worker_concurrency,task_timeout_seconds} |
| PUT /system/settings | {version,registration_mode?,identity_retention_days?} | {registration_mode,identity_retention_days,version}，至少提供一项要更新的策略 |

通知由审计写入同一语句派生给相关成员，重新读取时按有效授权过滤。审计明细按字段脱敏，PG 触发器拒绝更新和删除。仓库事件须具备相应仓库的 audit 权限。并发与任务超时只读，变更由部署环境管理。外部群通知未实现。

### 临时身份数据保留期

系统管理员可在「系统设置」查看、调整保留天数。默认 7 天，允许 1 至 365 的整数。缩短保留期会让已超期数据从下一轮起被分批删除，界面在保存前提示不可撤销。时间从各记录的 `expires_at` 开始计算，每天按 24 小时计算。过期记录不能用于登录、验证或授权，保留天数不延长有效期。

假设当前版本为 11，发送 `PUT /api/v1/system/settings`，请求 `{"version":11,"identity_retention_days":2}`，响应 `{"registration_mode":"invite","identity_retention_days":2,"version":12}`。旧客户端随后只提交 `{"version":12,"registration_mode":"open"}` 时仍保留 2 天。未提交注册策略时保留原有注册配置及环境回退行为。未登录返回 401，普通用户（含空间所有者）返回 403，越界整数返回 400，旧版本返回 409。成功变更与 `system.settings.changed` 事件同事务提交，管理员可在本人个人空间的审计中查看操作人、版本和 `detail.before`、`detail.after`。

迁移 `0004_retention.sql` 在 PostgreSQL 的 `system_settings` 增加带范围约束的 `identity_retention_days`，并补齐验证码到期时间索引。升级不会清空旧数据或改变注册策略和版本。API 调度器沿用 PG 的 `rh_runtime.next_reconcile` 每分钟竞争一次执行权，维护暂停期间不调度。每轮只删除过期时间早于当前时间减去保留期的以下记录，每张表最多 500 条。

| 表 | 清理对象 |
|---|---|
| verification_tokens | 已过期的注册和找回密码验证码 |
| sessions | 已过期的登录会话 |
| oauth_states | 已过期的 OAuth 授权临时状态 |

每轮使用同一事务和截止时间，跳过被锁定的记录，删除前复核过期条件。PG 单语句超时 1 秒，调度调用超时 4 秒，失败延至后续轮次，不阻止评审对账。积压可能使实际删除时间晚于保留期。清理不涉及用户、Git 绑定、邀请、仓库事件、报告、审批或审计。主动注销、密码重置、单次授权消费和验证码重发仍按原流程立即撤销、消费或替换对应凭据。

## 部署与公共接口

- `reviewhub migrate` 后执行 `reviewhub init-admin EMAIL`，从受保护的标准输入读取密码。只允许首次成功，不覆盖既有账号。启动 API 后按邮箱密码登录。密码为 Argon2id 哈希，放在有并发上限的阻塞线程上计算。
- 生产设置 `APP_PROFILE=prod` 和 HTTPS 根地址 `PUBLIC_BASE_URL`。注入独立随机的 APP_MASTER_KEY、SESSION_SECRET，每项 32 字节、64 个十六进制字符。前者用于带随机 nonce 的 XChaCha20-Poly1305，密文版本为 v1。迁移或恢复必须保留原密钥，否则已有平台、模型及 OAuth 凭据无法解密。后者用于会话、邮箱验证码和邀请令牌等分用途 HMAC 摘要，更换后原会话和待验证令牌失效。
- SMTP_HOST、SMTP_PORT、SMTP_USER、SMTP_PASSWORD、SMTP_FROM 均从环境注入。465 使用隐式 TLS，其余生产端口要求 STARTTLS，默认 587。只有 demo 可在非 465/587 端口使用明文测试收件服务。注册模式 REGISTRATION_MODE 为 invite 或 open。登录与邮件操作在 Redis 限流，Redis 故障保守拒绝。
- `enqueue` 在调用端 PG 事务内按 repo_id、kind、dedupe_key 去重，返回原任务 ID，保留首次 payload。仓库和空间须匹配，0002 添加复合外键。`fence` 在提交结果的短事务里先取得行锁，再按数据库时钟检查 running、attempt 和未过期租约。Redis 投递和消费由 reviewhub 负责。
- API 响应与审计使用请求 trace_id，HTTP 头为 X-Trace-Id。反向代理应避免记录 OAuth 回调查询串、Cookie 和请求体。完整请求与响应模型可由 `reviewhub openapi` 导出。

## 隔离验证记录

2026-12-27，Rust 1.101.0，Axum 0.8.9，SQLx 0.8.6，redis-rs 0.32.7，PostgreSQL 16.16 (Alpine aarch64)，Redis 7.2.17。脚本要求 Docker、Bash、Python 3、OpenSSL，创建独立随机名称、回环随机端口和 tmpfs，退出时只停止它创建的两个容器。

```bash
export RUSTUP_HOME="$PWD/.local/rustup" CARGO_HOME="$PWD/.local/cargo"
export PATH="$CARGO_HOME/bin:$PATH"
cd backend
cargo fmt -p foundation -- --check
cargo clippy --locked -p foundation --all-targets -- -D warnings
cargo clippy --locked -p reviewhub --no-deps -- -D warnings
cargo test --locked -p foundation
bash crates/foundation/tests/isolated.sh
cargo build --locked --bin reviewhub
bash crates/foundation/tests/retention_scheduler.sh
cd ../frontend
npm run build -- --outDir "$(mktemp -d)"
```

多平台扩展后，`cargo test --locked -p foundation` 共 7 项通过。默认忽略的 1 项另用 `bash crates/foundation/tests/isolated.sh` 在新建回环服务实测通过，0 失败。`cargo clippy --locked -p foundation --all-targets -- -D warnings` 通过。单测检查 37 个 OpenAPI 操作及引用、Cookie 解析、错误审计脱敏、演示端口边界和实例精确匹配。集成测试源码为 `backend/crates/foundation/tests/isolated.rs`，实际通过随机回环端口请求 Axum，使用空 PG 和真实 Redis。SMTP 收件器和 OAuth 服务器是测试代码中的本地协议替身。

| 验收 | 实际结果与界限 |
|---|---|
| A01 局部 | 隔离空库先迁移到 0003，写入注册策略、版本 11 和已过期验证码，再升级到 0004 并重复执行。确认原注册策略、版本和验证码保留，新列默认 7 天。容器卷及部署健康由主程序验证。 |
| 执行书 2.2、12 设置与清理 | 非管理员读写均返回 403，过期版本返回 409，非法天数被 HTTP 和数据库拒绝，旧客户端变更注册策略保留已有天数。审计中可核对 7 天改为 2 天。每表生成 502 条过期 49 小时的记录、1 条过期 47 小时记录及 1 条未过期记录。三轮实际删除总数分别为 1500、6、0。有效记录、保留期内记录以及被另一事务锁定并刷新的验证码均保留，已有登录继续有效，受保护表记录数未变。 |
| 执行书 12 每分钟调度 | `retention_scheduler.sh` 使用另建的 PG 和 Redis，运行同一 debug 二进制的 migrate 与两个 API 进程。默认 7 天，准备 501 条已过期 8 天的验证码、1 条过期 6 天和 1 条仍有效的验证码。两个进程共用同一 PG 调度记录。北京时间 2026-12-27 01:27:58 首轮合计删除 500 条，01:28:58 再删除 1 条。第 9 秒余 3 条，第 69 秒仅余保留期内和有效的 2 条。进程退出并停止临时容器。 |
| 执行书 2.2 系统设置页面 | Node 24.14.0、npm 11.20.0、Vite 7.3.8，`npm run build` 使用独立临时输出目录，包含的 `vue-tsc --noEmit` 类型检查与生产构建均通过。未在该项测试中执行浏览器交互。 |
| A02 | 通过。初始化管理员重复执行拒绝，开放/邀请注册、验证码错误次数耗尽、过期和重复验证、密码重置、旧会话失效、注销、邀请邮箱校验、并发接受 200/409 和撤回后失效均按预期。Redis 限流返回 429，断连返回 503。 |
| A03 基础授权 | 通过。未授权成员不可查看私有仓库，观察者无 manage 权限，跨空间成员读取和审计写入被拒，错误响应 trace_id 与 HTTP 头一致。具体策略路由由 reviews 验证。 |
| A04 | 通过。自提权、停用最后所有者返回 403，读取到两条拒绝审计。验证了仓库及空间移交、成员停用和重新启用后旧仓库授权未恢复。 |
| A16 局部 | 撤销 reviewer 的 approve 后，权限检查立即拒绝，已有获批快照变为 dirty/PENDING，旧矩阵版本返回 409。例外业务、超时与远端检查重同步不在本测试范围。 |
| A20/A21 局部 | 同键入队保留首次任务，旧尝试号、过期租约、等待行锁期间过期均被拒。两 Worker、Streams 故障与回写由 reviewhub 和 reviews 验证。 |
| 凭据及 OAuth | 本地协议验证了绑定、登录、解绑、state 防重放、错误浏览器拒绝、同外部编号不同实例隔离、密文篡改拒绝和审计不可修改。另在[浏览器验收](frontend.md#浏览器验收)中使用全新隔离 Gitea 实例验证真实登录与绑定，生产 SMTP TLS 和 GitLab OAuth 仍待授权环境实测。 |
| 多平台 OAuth 契约 | GitHub.com 仅在单元测试核对双域白名单、路径、scope 和 S256，未访问公网 API。GHES 与 Forgejo 使用本机 Axum 协议替身，检查表单、JSON、User-Agent、Bearer、PKCE 差异、拒绝令牌端点 307 跳转及无令牌的错误 JSON、同号用户隔离、非管理员拒绝配置、绑定前登录失败、绑定与登录成功及 state 防重放。Gogs 和通用 Git 拒绝配置，残留记录无法发起登录或绑定。GitHub.com、GHES、Forgejo 的真实授权均待实例实测。 |
| 演示授权地址回归 | 隔离 HTTP 测试用 23123 端口验证登录、绑定均返回回环授权地址，并保留回调地址、state 和 S256。用 `docker compose -f compose.yaml -f deploy/demo.yaml --profile demo config --format json` 校验默认 13000 和自定义 23008 两种配置，API 映射、Gitea 发布端口和 ROOT_URL 一致，Worker 未注入该变量。 |

