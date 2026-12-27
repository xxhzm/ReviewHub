# 集成约定 v1

这是各模块的实现接口。使用 Rust 2024，crate 根重导出下述公共符号。所有路由为 axum 0.8 Router<App>。各 crate 导出 pub fn routes() -> Router<App>，相对 /api/v1；forge 另导出 hooks() -> Router<App>，含完整 /hooks/{provider}/{endpointId}。各 crate 导出 pub fn openapi() -> utoipa::openapi::OpenApi，operation 路径含完整前缀。列表返回 {items,total}，分页 page,page_size，单项直接返回对象，字段 snake_case，时间 RFC3339，路径按执行书。每个模块将请求和响应字段及示例写在 docs/<crate>.md 便于前端对接。

扩展功能的契约分别见[快捷登录](quick-login.md)、[企业 SaaS](saas.md)、[平台模型](model-billing.md)、[支付宝支付](alipay.md)。接口字段以[当前 OpenAPI](openapi.json)为准。

## foundation

App: Clone，公开字段 db: sqlx::PgPool, redis: redis::Client, http: reqwest::Client, prefix: String, public_url: String, profile: String。提供 App::new(db: PgPool, redis: redis::Client, http: reqwest::Client) -> anyhow::Result<Self>，从环境读取配置，APP_MASTER_KEY 与 SESSION_SECRET 各为独立随机 32 字节的 64 位 hex。profile 为 prod 或 demo。app.seal(&str) 和 app.open(&str) 返回 Result<String, ApiError>，使用成熟 AEAD 加密。pub struct User { pub id: Uuid, pub email: String } 实现 FromRequestParts<App> 读取服务端会话。ApiError 实现 IntoResponse 和 From<sqlx::Error>，提供 bad、forbidden、conflict、not_found、unavailable、internal 各接受一个 &str，返回 Self，脱敏并带 trace_id。pub async fn trace(req: axum::extract::Request, next: axum::middleware::Next) -> axum::response::Response 负责链路 ID。

以下为 pub async fn，省略生命周期，均返回 Result<_, ApiError>。
- require_space(app: &App, uid: Uuid, sid: Uuid, permission: &str) -> ()，require_repo(app: &App, uid: Uuid, rid: Uuid, permission: &str) -> Uuid 返回 sid。权限码 view, manage, connect, invite, request, approve, merge, owner, audit。仓库需显式成员。角色 owner, admin, reviewer, developer, observer。
- audit(conn: &mut sqlx::PgConnection, sid: Uuid, rid: Option<Uuid>, uid: Option<Uuid>, action: &str, detail: serde_json::Value) -> ()。
- init_admin(app: &App, email: &str, password: &str) -> ()。
- enqueue(conn: &mut sqlx::PgConnection, sid: Uuid, rid: Uuid, kind: &str, key: &str, payload: serde_json::Value) -> Uuid。kind 为 events、reviews 或 writebacks，唯一 (repo_id,kind,dedupe_key)。payload 仅存 PG。Job 由 foundation 定义，derive Clone,Debug,sqlx::FromRow，所有字段公开 id: Uuid, space_id: Uuid, repo_id: Uuid, kind: String, payload: serde_json::Value, attempt: i32, trace_id: Uuid。发布结果前在短事务调用 fence(conn: &mut sqlx::PgConnection, job: &Job) -> () 条件锁定 running 且 attempt 相符且未过期。

0001 基础迁移至少提供以下列，公共时间 created_at、updated_at 默认 now()，主键 id uuid 默认 gen_random_uuid()。未列出的必填列应有默认值。外键可延迟至下游迁移添加。
- users(id,email text), spaces(id,name text,kind text personal/team,owner_id uuid), memberships(space_id,user_id,role text,active bool), repo_members(space_id,repo_id,user_id,role text,active bool 默认 true)，后两表成员唯一。auth_identities(instance_id uuid,external_id text,user_id uuid)。
- outbox_events 包含 Job 所有字段，另 dedupe_key text, status text 默认 pending 枚举 pending/sending/sent/running/done/dead, available_at timestamptz 默认 now(), lease_until timestamptz nullable, sent_at timestamptz nullable, last_error text nullable, attempt int 默认 0，trace_id uuid 默认 gen_random_uuid()。由 reviewhub 维护状态，foundation 创建表并实现 enqueue 和 fence。

## forge

0002 迁移 git_instances(id,space_id,provider text,base_url text)，repositories(id,space_id,instance_id,external_id text,path text,default_branch text,mode text team/personal,owner_id uuid,status text active/paused/pending/detached,version bigint)，unique(space_id,id)，接入时同事务插入 repo_members 所有者。实现 repo_members 复合 FK。POST /git-instances 入参 {space_id,provider,base_url,token}；POST /repos {instance_id,external_id,mode}。Git OAuth 的身份表由 foundation 维护，绑定使用 git_instances.id。钩子入库同事务 enqueue events，payload 为 {"delivery_id":uuid}。

以下为 forge 导出的 pub async fn，返回 anyhow::Result<T>。app: &App，rid: Uuid，number: i64。结构体字段均 pub，derive Debug,Clone,Serialize,Deserialize。
- event(app, rid, delivery_id: Uuid) -> Event，字段 kind: String (push/pull/comment/closed/merged/ignored), number: Option<i64>, branch: String (短名), before: String, after: String, actor_id: String (不可变外部 ID), comment_id: Option<String>, body: String，仅新增非机器人评论可解析为 comment。
- pull(app,rid,number) -> Pull，字段 number: i64, head: String, base: String, source: String, target: String, author_id: String, state: String (open/closed/merged), commits: Vec<String>, url: String。open_pulls(app,rid,branch: &str) -> Vec<i64> 返回源或目标受影响 PR。commits(app,rid,before: &str,after: &str) -> Vec<String> 补齐 Push SHA。
- diff(app,rid,sha: &str,number: Option<i64>) -> String 获取有界变更。comment(app,rid,number: Option<i64>,sha: &str,marker: &str,body: &str) -> String 按标记查找并更新自己的评论或创建，返回远端 ID。number 为 None 时指提交评论，无能力返回明确错误。status(app,rid,sha: &str,context: &str,state: &str,description: &str,link: &str) -> () 状态 pending/success/failure/error。native_merge(app,rid,external_user_id: &str) -> bool，无法确认返回 false。
- 证据不足时保持仅报告。Webhook 外部可达地址可通过 HOOK_BASE_URL 覆盖 PUBLIC_BASE_URL。demo 网络可用 http://gitea:3000 和 http://web。

## reviews 与 reviewhub

reviews 负责 0003 起迁移及所有策略、智能体、模型、报告、例外、任务处理、回写逻辑、dashboard。导出 pub async fn process(app: &App, job: &Job) -> anyhow::Result<()>，按 job.kind 处理 events/reviews/writebacks，使用 forge 获取真实数据。持久化结果和入队后返回；reviewhub 随后按 attempt 条件更新 done，重复调用幂等。pub async fn reconcile(app: &App) -> anyhow::Result<()> 扫描过期例外等。reviewhub 每分钟调用。模型兼容 /v1/chat/completions，MODEL_BASE_URL 包含 /v1，demo 可用 http://mock-model:8000/v1，响应 content 为 JSON 对象 {decision,summary,evidence:[],recommendations:[]}，用量取外层 usage。注册和新仓库应可直接用默认矩阵，无配置时安全降级。

reviewhub 装配上述三个 crate，提供 cli api/worker/migrate/init-admin、健康探针、Redis 调度、消费、恢复和部署，读取执行书变量。服务端会话由 foundation 负责，仓库权限与账号 API 同属 foundation；审计及通知 API 也由 foundation 实现。执行期间禁止外发私有代码，禁止调用真实生产 Git。
