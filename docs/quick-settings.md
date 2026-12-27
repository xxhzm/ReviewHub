# 快捷登录管理与邮箱补绑

接口字段见[快捷登录与注册](quick-login.md)。以下路径均相对 `/api/v1`。先应用 0007、0008、0009 三个迁移再启动新版 API，登录响应和 `/me` 需要两张新身份表。升级保留原全站策略、版本、邮箱账号、邀请和 Git 实例绑定。短信和 GitHub 的登录及注册初始均关闭。

## 管理员配置

只有系统管理员能读取或修改 `/system/quick-login`。未登录返回 401，普通用户及仅有空间管理权限的用户返回 403。

1. 用 `GET` 读取当前版本和配置。首次版本为 1。与 `/system/settings` 分开计数，两个快捷登录渠道共用一个版本。
2. 配置短信时，使用审核通过的签名、模板编号及模板中唯一的验证码变量名，默认 `code`。填写变量名本身，省略模板占位符。按[阿里云 SendSms](https://help.aliyun.com/zh/sms/developer-reference/api-dysmsapi-2017-05-25-sendsms) 授予发送权限 `dysms:SendSms`。本服务每次发给一个号码。
3. 配置 GitHub.com 时，把返回的 `github_callback_url` 完整填入 OAuth App 的授权回调地址。它由 `PUBLIC_BASE_URL` 和 `/api/v1/auth/github/callback` 组成。填写该应用的 Client ID 与 Client Secret，详见 [GitHub OAuth 授权流程](https://docs.github.com/en/apps/oauth-apps/building-oauth-apps/authorizing-oauth-apps)。站点登录和空间 Git 实例的授权彼此独立。
4. 用 `PUT` 提交 `version` 和变更字段。先保存配置再开启也可以。开启时检查必要字段、格式和密文是否能解密，缺项返回 400。保存时不会联系供应商，`*_configured` 仅表示本地配置齐全，无法证明签名已获审核、凭据有效或短信送达。
5. 需要允许新账号时，开启对应注册选项并确认全站注册策略为 `open`。全站仅邀请时可以保留渠道注册偏好，公开的 `/auth/config` 对应注册开关仍为 `false`。已有账号可继续用已开启渠道登录。仅邀请的新用户先按邀请邮件注册，再登录绑定。

同一版本并发保存时仅一项成功，另一项返回 409。应重新读取配置，核对变更后再保存。每次保存都会递增版本，未完成的短信验证和 GitHub 授权须重新发起。旧版客户端只修改 `/system/settings` 不会覆盖快捷登录配置。公开的四个开关和全站策略通过一次查询读取。

## 轮换、停用与审计

- `sms_access_key_id`、`sms_access_key_secret`、`github_client_secret` 仅写入。非空值用已有 `APP_MASTER_KEY` 和随机 nonce 加密后保存，省略或传空字符串保留原值。轮换阿里云密钥时建议同一次提交新 ID 和 Secret。请妥善保留部署主密钥，使用新主密钥直接启动无法解密旧凭据。
- 关闭登录同时关闭该渠道注册，保留配置。重新开启登录后需主动重开注册。`clear_sms: true` 或 `clear_github: true` 优先于同次请求中该渠道的其他字段，关闭渠道并清空当前配置及密文。数据库备份和上游凭据仍需按部署方策略处理。清除配置不删除账号或既有绑定。
- **关闭前先提醒仅使用该渠道的用户设置邮箱和密码。** 渠道关闭后，已登录用户仍可补绑邮箱。有邮箱但尚无密码者使用原有忘记密码流程。
- 变更和 `system.quick_login.changed` 审计在同一事务提交。管理员可在自己的个人空间查看前后开关、版本、轮换和清除标志。审计不记录输入值、凭据、验证码或密文。客户端和代理应避免持久化表单、请求体、Cookie 或 OAuth 回调查询串。

## 邮箱与成员身份

无邮箱账号使用 SQL `NULL`，保留原非空邮箱的规范化和唯一约束。[PostgreSQL 唯一约束](https://www.postgresql.org/docs/16/ddl-constraints.html) 默认允许多条空值。会话继续按用户 ID 校验。登录响应和 `GET /me` 对未绑定邮箱返回空字符串，另含 `has_password`、`phone_masked` 和 `github_login`。空间和仓库成员列表沿用 `email` 展示字段，无邮箱时返回可搜索的“用户-”加 UUID 前八位。代号只供展示，授权按完整用户 ID 处理，邀请仍需匹配邮箱和邮件令牌。

1. 无邮箱用户在当前会话调用 `POST /me/email/send` 提交 `email`。地址去除两端空白并转小写。已占用的地址返回通用成功结果，不发信也不合并账号。每账号、每目标邮箱各限 15 分钟 5 次。
2. 在同一会话调用 `POST /me/email/bind` 提交 `email`、字符串 `code` 和 `password`。验证码 8 位，保留前导零，10 分钟有效，最多尝试 5 次。每账号 10 分钟最多提交 12 次。密码沿用非空白、12 至 256 字节和 Argon2id 哈希规则。
3. 每个账号只有一条待绑定记录。新发信覆盖旧记录，SMTP 接收后才可使用。验证码以区分用途、账号、会话、邮箱的 HMAC 摘要校验。绑定时事务内复核账号与会话、设置邮箱和密码、消费验证码并写入 `account.email.bound`。成功后可直接用邮箱密码登录同一账号。已有邮箱不可由此接口更换。

清理任务沿用 `identity_retention_days`，将 `email_bind_challenges`、`sms_challenges`、`github_states` 纳入同一截止时间的分批清理，每表每轮最多 500 行，跳过已加锁记录。保留时间从过期开始计算，不延长验证有效期。

## 本地验证

在配置好仓库 Rust 工具链的 `backend` 目录运行以下命令。

```sh
cargo test --locked -p foundation --lib
cargo clippy --locked -p foundation --lib --test isolated -- -D warnings
bash crates/foundation/tests/isolated.sh
```

本次库单测通过 12 项，包括 50 个 OpenAPI 操作、引用与只写字段检查。隔离脚本通过 1 个综合场景，使用新建 PostgreSQL 16.16、Redis 7.2.17、回环 Axum 服务与本机 SMTP 和 Git OAuth 协议替身，结束自动清理。已验证旧数据迁移、管理员权限、同版本并发、密文解密核对、响应及审计脱敏、注册策略、关闭和清除。邮箱场景将隔离库内的测试账号设为无邮箱并保留两个真实会话，验证跨会话拒绝、限次、过期、同码并发仅一次成功、补绑后密码登录、邀请限制、仓库权限和三张新表的过期清理。该场景未调用真实短信、邮件或 GitHub 服务。
