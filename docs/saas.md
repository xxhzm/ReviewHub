# 个人与企业 SaaS 计费

一个团队空间对应一家企业，以已有空间 UUID 作为租户标识。系统管理员负责企业审核、权益、套餐、收款和平台模型，企业所有者负责申请、购买与续费，企业管理员可协助管理模型和查看账单。企业之间的成员、仓库、模型密钥、余额和流水不得共享。所有操作均由服务端复核身份。个人空间不作为企业入驻。

## 开通顺序和规则

默认保留自托管行为。先配置平台模型、套餐和支付宝，再由系统管理员启用 SaaS。启用后，个人空间可购买个人套餐、按量调用平台模型或自带模型，无需申请企业入驻。尚未开通权益的企业不能新增仓库或调用模型。已入驻的企业即使在全局关闭后仍执行自己的权益，暂停企业或套餐到期时保留资料和历史报告，不再新增仓库、成员或发出模型请求。系统管理员可分配免费试用或合同权益。未配置支付时照常允许管理员分配权益，不产生支付成功记录。

- 对应 [0010](../backend/migrations/0010_saas.sql) 的 saas_settings、saas_companies 和 saas_plans。新团队默认 draft，所有者提交后 pending，系统管理员审核为 active 或 rejected。被拒可修改重提。active 允许购买，suspended 暂停。只有 active 且到期时间在未来才有权益。saas_access 视图提供 managed、entitled、repo_limit、member_limit、allow_byok、billing_mode、expires_at、balance_fen。所有计费和模型读写以服务端的真实 space_id 为准。
- 每个套餐按天数一次性购买，不自动续费。相同套餐续费从当前到期时间顺延，过期后从到账时起算。有效期内只允许续购同一套餐且权益不变，其他情况提示联系管理员，避免损失剩余权益。订单保存下单时完整快照，套餐编辑不回溯。系统管理员调整单家权益时更改到期日、仓库额度、席位、是否可自带模型和计费方式，不动余额。缩减额度不删除数据或中断已有仓库的历史报告。非 detached 仓库和启用成员（含所有者）计入配额，数据库在写入和重新启用时实施并发限制。
- 金额为人民币整数分，前端显示元。fixed 将平台模型费包含在套餐价格中。metered 采用空间预充值，按每个智能体产出的有效结果及该平台模型单价计费。首次请求在 model_reservations 预留额度，余额不足时拒绝调用。PASS、FAIL、REVIEW 在保存结果的同一事务内结算，自动重试按评审项去重，手动重评和独立试跑另计。失败或超时释放预留，既未扣款也不生成退款流水。
- saas_post 按空间、类型和业务参考号去重。saas_ledger 中 model 为扣款，topup 为充值，fixed、byok、package 记录零余额变动，套餐实付金额见订单。自带模型由使用者向上游付费。网关用量报告只做统计，不作为计费依据。详见[模型预留与结算](model-billing.md)、[企业与套餐](companies.md)和[订单对账](alipay.md)。

## 接口约定

前缀 /api/v1。使用原有会话、Origin 保护、审计和错误格式。列表统一 {items,total}，支持 page、page_size。下列金额字段均为整数分，日期使用带时区的 RFC3339，ID 为 UUID。管理接口必须校验当前用户 active 且 is_admin，不将平台管理权限等同于访问企业代码的权限。新接口均并入 OpenAPI。版本不符返回 409。

### 企业与套餐

- GET /system/saas → {enabled,version}，PUT /system/saas {enabled,version}。GET /system/companies?status=&q=，PUT /system/companies/{sid} 部分更新 {version,status,reason,plan_id,expires_at,repo_limit,member_limit,allow_byok,billing_mode}，可审核、暂停、恢复、授予指定已启用套餐或逐项覆盖，状态不可改回 draft。plan_id 非空时应用对应快照和有效期。响应为企业对象。
- GET /companies/{sid} 供当前空间成员调用。所有者 POST /companies/{sid}/apply {company_name,contact,version}，仅全站 SaaS 开启时。企业对象 {space_id,space_name,company_name,contact,status,reason,plan_id,plan_name,expires_at,repo_limit,member_limit,allow_byok,billing_mode,balance_fen,version,updated_at,repo_count,member_count,managed,entitled,saas_enabled}，普通成员隐藏联系信息、余额和审核私密信息。个人空间 GET 返回 {space_id,managed,entitled,saas_enabled,status:"personal",repo_count,balance_fen,allow_byok,billing_mode,plan_id,plan_name,plan_active,expires_at}。`plan_active` 表示个人套餐是否生效，`entitled` 不代表已购买。
- GET /system/plans，POST /system/plans，PUT /system/plans/{id}。套餐 {id,audience,name,description,price_fen,days,repo_limit,member_limit,allow_byok,billing_mode,enabled,version}，创建不传 id 和 version，更新传 version。用户 GET /plans 只返回上架项。两个列表均可按 `audience=personal|enterprise` 筛选，省略时返回全部类型。已有套餐默认归企业，类型不可修改。个人套餐固定使用 `fixed`，允许自带模型，限本人使用，无企业仓库配额。GET /companies/{sid}/ledger 个人空间仅供本人查账，企业空间供所有者、企业管理员、系统管理员分页查账，只返回安全字段 {id,space_id,kind,reference,amount_fen,balance_fen,detail,created_at}。

### 支付宝

- GET /system/alipay → {enabled,configured,sandbox,app_id,seller_id,notify_url,return_url,version}。PUT /system/alipay 另收只写 app_private_key、alipay_public_key，空值保留；clear=true 关停并清除。密钥加密，不能返回私钥。沙箱与正式收款配置隔离。生产环境禁止沙箱订单兑换正式权益。未启用时拒绝新订单，必须保留在途订单可信验签所需的原配置。
- GET /companies/{sid}/orders 分页订单，附顶层 payment_enabled 和 sandbox。所有者 POST /companies/{sid}/orders {kind:"package",plan_id,plan_version,request_id} 或 {kind:"topup",amount_fen,request_id}，request_id 每笔新订单使用新 UUID，重试复用。返回 {order,pay_url}，只允许支付宝固定 HTTPS 收银台网页。GET /system/orders?space_id=&status= 管理全站订单。POST /companies/{sid}/orders/{id}/sync 由所有者或平台管理员发起服务端查单，返回更新后的订单。订单字段 {id,space_id,out_trade_no,kind,subject,amount_fen,status,created_at,paid_at,trade_no}，状态 pending、paid、closed、review。异常进入 review 以供人工对账，不能伪造支付。禁止平台以客户端参数直接修改支付结果。
- POST /payments/alipay/notify 仅由支付宝异步通知，按 [支付宝官方 SDK](https://github.com/alipay/alipay-sdk-nodejs-all)核对 RSA2 公钥模式，金额和商户核验、唯一订单和交易号、并发重放不重复发放。浏览器回到 /company 后只重新查询订单。支付场景以本地协议替身、临时密钥和真实 PG 验证，不使用真实资金。

### 模型与智能体

- GET /system/platform-models，POST /system/platform-models，PUT /system/platform-models/{id}。模型字段 {id,name,model,base_url,unit_price_fen,allow_private,is_default,enabled,version,configured}。POST 与 PUT 可带只写 api_key，更新时留空保留。允许多个平台模型、最多一个启用的默认项。GET /companies/{sid}/platform-models 仅向本空间成员返回可选项 {id,name,model,unit_price_fen,allow_private,is_default} 和顶层 {managed,entitled,allow_byok,billing_mode}，不返回凭据。
- 智能体草稿和版本 config 新增可空 platform_model_id，与已有 model_id 互斥。均空时使用平台默认模型。未托管的原部署保留 MODEL_BASE_URL 等默认行为。受管企业无可用平台模型时不得回退到免费环境模型。原 /models 企业自带模型 config 增加可选 base_url，密钥沿用原字段。受管企业没有 allow_byok 时禁止新增、测试、发布和运行自带模型。既有私有代码授权要求不能放宽。
- API 和 Worker 的 MODEL_ALLOWED_URLS 由部署者配置，逗号分隔、精确匹配受信 HTTPS 根地址（含 /v1），原 MODEL_BASE_URL 作为受信地址。仅 demo 允许本地测试回环和 mock-model。禁止携带密钥跟随重定向。系统管理员和企业模型凭据均需加密保存。
