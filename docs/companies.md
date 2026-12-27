# 企业入驻、套餐和账本

[企业 SaaS 合同](saas.md)定义计费和支付边界。以下接口统一使用 `/api/v1` 前缀、站内会话和现有 Origin 校验。运行中的服务在 `/api/v1/openapi.json` 提供请求及响应结构。

## 管理和权限

默认全局开关关闭。个人空间和从未申请过的团队沿用自托管方式，`managed=false` 时无需检查 `entitled`。启用后所有空间均受管，团队所有者可申请入驻。关闭后不再接受新申请和重提，已提交过申请的团队继续受管，包括待审、已驳回和暂停的团队。管理员仍能审核和维护企业权益。个人空间由所有者独立使用。开启 SaaS 后可直接接入仓库、配置评审、添加自带模型、购买个人套餐或按量使用平台模型。个人余额、订单与流水独立保存，不占用企业配额，个人空间不参与企业审核或套餐授予。

| 操作 | 接口 | 权限 |
| --- | --- | --- |
| 查看、修改开关 | GET、PUT `/system/saas` | 系统管理员 |
| 查看、创建、更新套餐 | GET、POST `/system/plans`，PUT `/system/plans/{id}` | 系统管理员 |
| 查看上架套餐 | GET `/plans` | 已登录用户 |
| 查询、筛选团队 | GET `/system/companies` | 系统管理员 |
| 审核、暂停、恢复、调整权益 | PUT `/system/companies/{sid}` | 系统管理员 |
| 查看企业或个人空间状态 | GET `/companies/{sid}` | 空间有效成员 |
| 提交或重新提交申请 | POST `/companies/{sid}/apply` | 当前团队所有者 |
| 查看企业流水 | GET `/companies/{sid}/ledger` | 团队所有者、团队管理员或系统管理员 |

`sid` 是空间 UUID。系统管理员通过管理列表查询其他企业，平台权限不会授予团队成员身份或仓库访问权。普通成员的企业响应省略 `contact`、`reason`、`balance_fen`。联系方式和审核说明使用 `APP_MASTER_KEY` 经应用已有加密接口封存，密文包含空间及字段标识。备份恢复要保留原主密钥。审核说明对企业所有者和企业管理员可见，请勿填写密钥、代码或内部调查记录。

列表返回 `{items,total}`。`page` 默认 1，`page_size` 默认 20，最大 100。企业列表按更新时间倒序，支持 `status` 精确状态筛选和 `q` 搜索企业名、团队名或完整空间 UUID。名称搜索不区分大小写，百分号和下划线按普通字符处理。套餐按整数分价格升序，账本按创建时间倒序，同值按 UUID 排序。

## 个人与企业套餐

用户和管理列表均可传 `?audience=personal` 或 `?audience=enterprise`，不传则列出两类。新增时省略类型默认为企业。旧套餐与历史订单沿用企业类型。编辑时须保留原类型。下架停止新购和续费，已创建的订单仍按下单快照结算。

个人套餐仅供本人使用。以下为未上架的示例，`repo_limit=0` 是存储占位值，个人空间不受企业仓库上限限制。个人无需申请企业入驻，开通支付后可在个人空间下单。

```json
{"audience":"personal","name":"个人月卡","description":"个人空间使用","price_fen":2900,"days":30,"repo_limit":0,"member_limit":1,"allow_byok":true,"billing_mode":"fixed","enabled":false}
```

## 企业开通示例

1. 管理员在 `POST /system/plans` 创建套餐。允许提前配置和下架。更新通过 PUT 提交完整套餐字段及最近读取的 `version`。价格 `price_fen` 为 1 至 100000000 的整数分，`days` 为 1 至 3660。仓库上限为 0 至 1000000，席位为 1 至 1000000，含所有者。

```json
{"audience":"enterprise","name":"团队月包","description":"30 天","price_fen":9900,"days":30,"repo_limit":5,"member_limit":10,"allow_byok":true,"billing_mode":"fixed","enabled":true}
```

2. 确认平台模型及支付配置后，管理员读取 `GET /system/saas`，用其返回版本 PUT 同一路径，例如 `{"enabled":true,"version":1}`。仅通过管理员授权试用时可以不配置支付。
3. 团队所有者从 `GET /companies/{sid}` 取得版本，提交 `{"company_name":"示例企业","contact":"负责人@example.test","version":1}`。名称最多 100 个字符，联系方式最多 150 个字符，均不能为空。只有 `draft` 和 `rejected` 可提交。提交后进入 `pending` 并清空上次说明。
4. 管理员用 `GET /system/companies?status=pending` 取得最新版本。PUT 管理接口传 `{"version":2,"status":"active"}` 通过，或传 `{"version":2,"status":"rejected","reason":"请补充联系方式"}` 驳回。说明最多 500 个字符。审核通过即可购买，只有 `active` 且到期时间晚于数据库当前时间才有权益。

所有变更从各自资源的最新版本开始。示例版本只适用于无其他写入的新数据。版本冲突返回 HTTP 409，调用方重新读取并核对后再提交。企业申请和管理员部分更新都返回最新企业对象。

## 企业授权与续期

管理员对 `/system/companies/{sid}` 进行部分更新。审批通过时可同时授权。已通过或已暂停的企业可单独调整权益。

- 指定有效的 `plan_id` 会读取当前上架的企业套餐快照。同套餐从原到期时间与当前时间两者中较晚的一刻续算，每天为 24 小时。管理员更换套餐从当前时间重算。套餐日后改价、调整或下架均不回溯已发放权益。所有者的在线购买和续费另受[支付规则](saas.md)限制。
- 直接授权可指定 `expires_at`、`repo_limit`、`member_limit`、`allow_byok` 和 `billing_mode`。例如 `{"version":3,"expires_at":"2030-01-01T00:00:00+08:00","repo_limit":8,"member_limit":20,"allow_byok":true,"billing_mode":"metered"}`。仅修改额度时省略 `plan_id` 和 `expires_at`。同时指定套餐和单项值时先应用套餐，再覆盖单项。直接调整传 `expires_at:null` 可清空有效期，授予套餐时空日期使用套餐期限。
- 暂停传 `status:"suspended"`，恢复传 `status:"active"`。状态变更时省略 `reason` 会清空旧说明。暂停期间原到期时间继续生效。缩减额度保留已有仓库和成员，仓库解绑、成员停用后不再计数。重新接入和启用须符合届时的权益。
- 管理授权和直接调整在同一事务中写入零余额变动的 `package` 流水，业务参考号为 `admin:<企业版本>`，详情标记 `source=admin`。这些操作不创建订单，不能传入余额。状态审批、暂停、恢复单独记审计。账本返回有符号的整数分、入账后余额和经过字段筛选的业务详情。套餐实付金额以支付订单为准。

查询权限、分页总数和当前页共用 [PostgreSQL 可重复读快照](https://www.postgresql.org/docs/16/transaction-iso.html)。写入使用[数据库行锁](https://www.postgresql.org/docs/16/explicit-locking.html)和版本检查，审计、权益、流水在同一 [SQLx 事务](https://docs.rs/sqlx/0.8.6/sqlx/struct.Transaction.html)提交。时间按 [PostgreSQL 日期时间规则](https://www.postgresql.org/docs/16/functions-datetime.html)处理。

## 独立回归

在项目根目录运行。需要 Python 3.11 或更新版本、Git、可用的项目 Rust 工具链及本机 Unix 套接字 Docker。预先准备 [Compose](../compose.yaml) 和[演示配置](../deploy/demo.yaml)锁定摘要的 PostgreSQL 16、Redis 7.2 和 Mailpit 镜像。脚本仅使用本地镜像。

```sh
export RUSTUP_HOME="$PWD/.local/rustup" CARGO_HOME="$PWD/.local/cargo"
export PATH="$CARGO_HOME/bin:$PATH"
(cd backend && cargo test --locked -p reviewhub companies:: && cargo build --locked -p reviewhub)
python3 scripts/verify-companies.py
```

[回归脚本](../scripts/verify-companies.py)复用本地 Git 桥测试环境和回环 HTTP 客户端，自动创建临时网络、数据库、Redis、Mailpit、Git 仓库及应用进程，使用动态回环端口并在退出时清理。脚本不接收目标地址或已有账号。只在新库内执行迁移、检查审计和密文、撤销测试账号权限。注册验证码与邀请由本机 Mailpit 截获。

覆盖注册、申请和驳回重提、角色转移和撤权、两家企业隔离、个人空间、分页、套餐上下架和快照、直接授权、同套餐续期和切换、停用与恢复、额度增减、仓库和成员重新启用、并发版本冲突及账本。测试通过真实 PostgreSQL 和本地 API 执行。未发起真实支付、外部邮件投递或云模型调用。
