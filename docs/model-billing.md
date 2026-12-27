# 平台模型、企业自带模型与评审计费

企业开通与账本接口见 [SaaS 契约](saas.md)。[0012 迁移](../backend/migrations/0012_platform_models.sql) 增加平台模型和预留记录，沿用 0010 的 `saas_access`、企业余额和 `saas_post`。新增接口均使用原会话和 Origin 检查，前缀为 `/api/v1`。

## 配置与授权

1. 部署者在 API 和 Worker 配置相同的 `MODEL_ALLOWED_URLS`，用逗号分隔完整根地址，例如 `https://gateway-a.example/v1,https://gateway-b.example/api/v1`。原 `MODEL_BASE_URL` 也受信任。服务逐字匹配根地址，包括端口、路径和末尾斜杠，再追加 `/chat/completions`。地址不允许用户名、密码、查询串或片段。生产仅允许 HTTPS，不接受回环地址和 mock-model。demo 仅允许回环或 mock-model。模型请求禁用代理、自动重定向和 HTTP 客户端的隐式重试。
2. 系统管理员通过 `GET /system/platform-models` 查询，通过 `POST /system/platform-models` 创建，或用 `PUT /system/platform-models/{id}` 提交完整字段并带上当前 `version`。单价 `unit_price_fen` 为 1 至 100000000 的整数分。版本过期返回 409。将启用项设为默认会同时取消上个默认项，并增加上个默认项版本。停用时同时清除默认标记。
3. 管理员传入的 `api_key` 只写，更新留空保留原凭据。已有密钥的模型更换网关需重新提供目标凭据。无须凭据的受信服务可不设密钥，`configured` 表示已保存密钥。企业成员通过 `GET /companies/{sid}/platform-models` 获取可选项及权益摘要，结果排除平台网关地址和密钥。两类列表均支持 `page`、`page_size`，最多 100 条一页。系统管理员仍需具有空间及仓库权限才能访问企业内容。
4. 企业所有者、管理员通过原 `POST /models` 新建企业模型版本。顶层传 `space_id`、`name`、`api_key`，按需指定 `repo_id`，在 `config` 中传 `model`、`allow_private` 和可选 `base_url`。省略地址使用部署网关。受管企业每个版本需提供自己的凭据，网关应核验每家企业的凭据和账户。平台密钥与企业密钥分别加密保存，不互相回退。撤销 BYOK 后禁止新增、测试、发布和调用，允许停用旧资源。
5. 智能体草稿的 `draft` 和已发布版本的 `config` 中二选一设置 `platform_model_id` 或 `model_id`。切换时须将另一项设为 null。均空时，受管空间使用已启用的默认平台模型，缺失则拒绝调用。未托管空间继续使用部署默认模型或原有自带模型，无法选择平台凭据。发布、回滚和策略绑定会检查选择，实际调用前再次校验。仅处理既有报告的智能体不需要默认模型。
6. 发送真实仓库上下文和引用文档、报告的试跑需要模型授权 `allow_private=true`。生产还需部署者设置 `MODEL_ALLOW_PRIVATE=true`。企业暂停、过期或未开通时禁止调用模型。SaaS 下个人空间可按量使用平台模型，也可购买个人套餐。有效期内平台模型调用记为 `fixed`，余额为零也可使用。到期后新请求恢复按量计费，余额不足时不调用平台模型。关闭 SaaS 后，未到期的个人套餐仍执行至到期。个人也可绑定自己的密钥，费用由上游收取。企业已入驻后全局关闭 SaaS 仍受企业权益约束。

## 费用和恢复

| 场景 | 账本类型 | 余额变动 |
| --- | --- | --- |
| 按量平台模型，成功产出有效评审 | model | 预留时单价的负值 |
| 固定套餐成功使用平台模型 | fixed | 0 |
| 成功使用企业模型或测试其连接 | byok | 0 |
| 跳过、纯报告规则、缺少上下文、失败、超时、结果过期 | 无模型流水 | 0 |

有效评审包括通过、发现问题和需要人工复核，即 PASS、FAIL 和 REVIEW。模型输出 ERROR 或 TIMEOUT 不计费。智能体试跑也执行同一规则，试跑的流水以服务端生成的 UUID 标识，`detail.trial=true`。建议提交试跑时携带 `Idempotency-Key`，同一会话重复提交相同键由现有 API 中间件拒绝重复执行。重新发起的独立试跑和手工重评生成新业务标识。

- 真实评审按 `review_runs.id` 唯一标识。在请求发送前对企业行加锁，按账面余额扣除其他未到期预留计算可用金额。余额不足时不发送请求。账面余额仅在成功结算时减少，因此并发请求期间可用金额可能低于账面余额。
- 第一次预留固定模型 ID、版本、价格和网关、模型标识、密文的组合摘要。默认项切换或调价不改变同一项的重试。停用、授权撤回、网关或凭据变更等情形会阻止不再符合原条件的重试。每个受管评审项累计最多两次 HTTP 请求，格式重试和 Worker 重投共享上限，发送前持久化计数。
- HTTP 期间不持有数据库事务。Worker 复核租约和快照，以同一事务更新评审、确认预留并调用 `saas_post`。重复投递不会重复扣费。失败时释放预留。进程中断后，原任务可在剩余次数内接管同一预留，旧执行者失去结算权限。每次预留有效三分钟，到期立即停止占用额度，Worker 定期将过期记录标为 released。迟到的结果无法结算。
- 预留位于 `model_reservations`，仅记状态，不产生实际扣费或退款流水。个人和企业可通过 `GET /companies/{sid}/ledger` 对账，正式评审的 `reference` 即评审项 UUID。`usage.cost` 与 `usage.model_costs` 属于网关用量统计，可能包含失败尝试和多种币种，绝不参与企业计价。

## 本地验收

在项目根目录运行，需 Python 3.11+、Git、本机 Docker 及 [bridge 验证脚本](../scripts/verify-bridge.py) 固定摘要的 PostgreSQL 和 Redis 镜像。脚本只使用本机已有镜像，动态绑定回环端口。

```sh
export RUSTUP_HOME="$PWD/.local/rustup" CARGO_HOME="$PWD/.local/cargo"
export PATH="$CARGO_HOME/bin:$PATH"
(cd backend && cargo test --locked -p reviews --lib && cargo build --locked --bin reviewhub)
python3 scripts/verify-models.py
```

脚本新建临时数据库、Redis、Git 仓库、bridge、API、Worker 和多个模型协议替身，退出时清理。用隔离数据库的测试余额验证分流、按量与固定计费、BYOK 开关、租户隔离、并发余额、重试、已结算任务重投、禁重定向、过期释放和 Worker 崩溃接管。通过修改隔离库中的租约与预留时间加速过期场景。该测试不使用真实模型、支付渠道或云服务。原有未托管 Gitea 流程另运行 `python3 tests/fixtures/reviews/integration.py`。

依赖行为可核对 [PostgreSQL 16 行级锁](https://www.postgresql.org/docs/16/explicit-locking.html#LOCKING-ROWS)、[SQLx 事务](https://docs.rs/sqlx/0.8.6/sqlx/struct.Transaction.html)、[reqwest 重定向策略](https://docs.rs/reqwest/0.12.28/reqwest/redirect/struct.Policy.html) 和 [reqwest 禁用自动重试](https://docs.rs/reqwest/0.12.28/reqwest/retry/fn.never.html)。
