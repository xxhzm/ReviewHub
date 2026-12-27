# 支付宝网站支付与空间订单

本模块按 [SaaS 契约](saas.md) 接入直连商户的电脑网站支付。仅支持 RSA2 公钥模式和人民币一次性付款。没有自动扣款、退款接口、人工标记已付或客户端开通权益的入口。新部署的 SaaS 和两套支付配置均默认关闭，迁移见 [0011](../backend/migrations/0011_alipay.sql)。

## 配置收款

1. 部署时设置正确的 `PUBLIC_BASE_URL`，生产使用外部可访问的 HTTPS 站点根地址。反向代理应按原样转发 `POST /api/v1/payments/alipay/notify` 的表单，允许支付宝免登录访问。浏览器回到 `/company` 只读取服务端订单，回跳参数不能证明到账。代理和监控不要记录查询串、支付请求体、签名或返回的收银台链接。
2. 系统管理员在支付宝设置填写已开通电脑网站支付的应用 ID、同一签约商户的 PID、应用私钥、支付宝公钥。私钥与平台公钥使用不同的 2048 位 RSA 密钥，支持未加口令的 PEM 或 Base64 DER，应用私钥为 PKCS#8 或 PKCS#1，公钥为 SPKI 或 PKCS#1。请核对支付宝开放平台登记的应用公钥与应用私钥配对。保存时只在本地检查密钥格式，无法确认签约关系和平台账户状态。
3. 启用收款、上架套餐并启用 SaaS。个人空间所有者可充值、购买和续费个人套餐。已入驻且状态为 `active` 的企业由所有者购买企业套餐。下单和结算均校验空间与套餐类型，旧订单未记录类型时按企业套餐处理。企业管理员可查账，系统管理员可跨企业查账和发起查单。管理员权限本身不授予企业购买权限。

| 部署 | 固定网关 | 可处理订单 |
| --- | --- | --- |
| `APP_PROFILE=demo` | `https://openapi-sandbox.dl.alipaydev.com/gateway.do` | 仅沙箱 |
| `APP_PROFILE=prod` | `https://openapi.alipay.com/gateway.do` | 仅正式 |

部署环境决定配置行、下单、列表、查单和通知的范围，接口不能指定其他网关或切换环境。沙箱权益也会写入所在数据库。演示与生产必须分别部署，使用独立数据库、主密钥和 Redis 前缀，不要把演示库直接转为生产库。

## API 与密钥轮换

路径均相对于 `/api/v1`，接口定义见 `GET /api/v1/openapi.json`。除了签名通知，所有操作使用已有用户会话，写操作遵循本站 Origin 校验。

- `GET /system/alipay` 返回状态、应用与商户标识、版本和两个由部署地址推导的回调地址。用 `PUT /system/alipay` 保存 `version`、`enabled`、`sandbox`、`app_id`、`seller_id` 和只写的 `app_private_key`、`alipay_public_key`。版本不符返回 409。首次配置同时提供两把密钥，以后空白保留原值。两者都由应用主密钥加密存储。
- 传 `enabled=false` 暂停新收款，传 `clear=true` 并带当前版本可关闭并清除当前配置。在途订单保留原应用、商户、加密私钥和加密公钥，仍接受可信通知和主动查单。离开待付状态时清除订单私钥副本，保留验签公钥处理重放和异常通知。历史备份和仍待付的订单需要原主密钥。外部平台撤销旧密钥会影响查单，建议先核对待付单，再进行平台侧轮换。
- `POST /companies/{sid}/orders` 接收套餐的 `kind=package`、`plan_id`、`plan_version` 或充值的 `kind=topup`、`amount_fen`，两者都须带新的 UUID `request_id`。充值为 1 到 100000000 整数分。套餐价格由服务端读取，版本不符或已下架返回 409。相同空间、环境和请求编号重试返回原订单，参数冲突返回 409。返回 `{order,pay_url}`。订单已结束、当前不可收款或支付配置版本已改变时，重试返回的 `pay_url` 为 null，请先核对原单，避免重复付款。
- `GET /companies/{sid}/orders` 和 `GET /system/orders` 支持 `page`、`page_size`，管理列表还可按 `space_id`、`status` 过滤。空间订单列表包括 `payment_enabled` 和 `sandbox`。所有者或系统管理员可用 `POST /companies/{sid}/orders/{id}/sync` 查单，服务端只对待付单请求网关。
- `POST /payments/alipay/notify` 接受 UTF-8 表单。使用原订单公钥对去除 `sign`、`sign_type` 后按字段名排序的内容验签，必须同时匹配应用 ID 和商户 PID。重复表单键、无效签名或缺少凭据的通知不变更订单。处理成功或幂等重放返回纯文本 `success`，未接受返回 `failure`。

## 到账与对账

网站支付和查单分别调用 `alipay.trade.page.pay` 和 `alipay.trade.query`。服务端对原始查询响应中的 `alipay_trade_query_response` JSON 片段验签，要求成功码 `10000`。直连商户的标准查单响应没有固定的应用和商户字段，因此收银台签名时将应用 ID、PID 和内部订单 UUID 写入 `passback_params`。查单使用原应用私钥、原网关与随机商户单号，要求签名响应带匹配的回传参数或完整的应用与商户标识，任何一项存在都要匹配。缺少归属证据、网关错误、重定向或验签失败时查单返回 503，订单保持原状，可等待异步通知或稍后重试。

| 支付宝状态或异常 | 订单处理 |
| --- | --- |
| `WAIT_BUYER_PAY` | 待付单保持 pending，记录交易号。迟到的等待消息不回退已完成状态。 |
| `TRADE_SUCCESS`、`TRADE_FINISHED` | 按商户单号、归属、交易号、精确金额与当前权益复核，满足条件后转 paid。 |
| `TRADE_CLOSED` | 待付单转 closed，已付单遇关闭消息转 review，保留历史入账。 |
| 已验签但金额、身份、交易号、状态或权益相冲突 | 转 review，停止自动发放。 |

结算按空间、订单和交易号串行化，交易号另有唯一约束。一次 PostgreSQL 事务内更新订单、调用 `saas_post`、写入审计并应用权益。任何一步失败整体回滚。充值记正额 `topup`，套餐记零额 `package`，业务参考号取 `out_trade_no`。有效期内只能续购相同套餐且仓库、席位、自带模型许可和计费方式完全一致。付款时再次检查，按订单快照从当前到期日顺延，已过期则从到账时起算。天数按每 24 小时计算。

人工对账时按 `review` 筛选，用商户单号、交易号、空间、实付金额、`paid_at` 与流水核对支付宝商户账单，并查看 `alipay.review` 审计原因。已入账后出现冲突时保留原流水和权益。系统不会自动冲销、退款或再次发放。未创建实际交易的订单可能一直待付，查无交易不能作为关闭或到账依据。

## 隔离回归

从项目根目录运行，使用 Python 3.11 以上、OpenSSL、已缓存依赖的 Rust 工具链以及本机 Docker。PostgreSQL 16 和 Redis 7.2 使用 [verify-bridge.py](../scripts/verify-bridge.py) 约定的镜像摘要，脚本禁止拉取镜像。

```sh
export RUSTUP_HOME="$PWD/.local/rustup" CARGO_HOME="$PWD/.local/cargo"
export PATH="$CARGO_HOME/bin:$PATH"
(cd backend && cargo build --locked --offline -p reviewhub && cargo test --locked --offline -p reviewhub alipay::)
python3 scripts/verify-alipay.py
```

脚本自动构建并启动仅测试编译可用的 ignored 用例 `alipay::tests::loopback_api`。普通后端程序负责迁移、下单和通知，测试程序只将查单请求送到动态回环端口。收银台链接只在本地解析，签名参数由回环 HTTP 替身用临时 OpenSSL 密钥验证。测试覆盖并发幂等、个人购买与到期、跨类型下单拦截、跨企业交易号冲突、订单快照、回滚、续费、凭据轮换、查单和通知重放、环境隔离与脱敏。结束时清理容器、网络和临时目录。该测试未连接支付宝正式或沙箱服务，不能证明商户已签约、线上回调可达或真实资金已到账。

## 协议依据

- [支付宝官方 Node.js SDK 网站支付示例](https://github.com/alipay/alipay-sdk-nodejs-all)、[公共参数与签名](https://github.com/alipay/alipay-sdk-nodejs-all/blob/master/src/util.ts)、[回调与响应原文验签](https://github.com/alipay/alipay-sdk-nodejs-all/blob/master/src/alipay.ts)
- [官方 Java SDK 网站支付字段](https://github.com/alipay/alipay-sdk-java-all/blob/master/v2/src/main/java/com/alipay/api/domain/AlipayTradePagePayModel.java)、[查单响应字段](https://github.com/alipay/alipay-sdk-java-all/blob/master/v2/src/main/java/com/alipay/api/response/AlipayTradeQueryResponse.java)、[支付宝统一收单交易查询](https://aipay.alipay.com/docs/subscribe/api-list/other-basic-interfaces/alipay-trade-query.html)
- [RustCrypto rsa](https://docs.rs/rsa/0.9.10/rsa/) 的 PKCS#1 v1.5 签名和验签配合 SHA-256 实现 RSA2，签名使用操作系统随机源。
