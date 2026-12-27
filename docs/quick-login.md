# 快捷登录与注册

站点管理员可以分别控制短信登录、短信注册、GitHub 登录和 GitHub 注册。初始四项都关闭。注册开关仅在相应登录已开启且全站开放注册时生效。仅邀请模式下，新用户按邀请邮件走邮箱注册，登录后在账号页主动绑定。已有用户登录不受注册策略变更影响。保留邮箱密码登录和原有按 Git 实例 UUID 绑定的 OAuth 流程。新的 GitHub 快捷登录仅用 GitHub.com，无需用户填写实例或仓库信息，独立于空间管理员配置的代码托管身份。任何用户都不能仅凭同名、同邮箱、同电话自动合并两个账号。

## 接口约定

以下路径前缀均为 `/api/v1`。沿用站点 Cookie 会话、Origin 校验和错误模型。

- GET /auth/config 保留 registration_mode，增加布尔值 sms_enabled、sms_registration、github_enabled、github_registration。仅公开有效开关，注册标志需满足全站注册策略。关闭时登录页隐藏入口，后端也禁用，不接受已发出的验证码或已开始的 OAuth 登录。
- GET /system/quick-login 和 PUT /system/quick-login 仅系统管理员。GET 返回下列字段，PUT 发送当前 version 和要更新的字段，省略即保留，返回新配置。过期版本 409，未配置完整拒绝启用。密钥和 AccessKey ID 不回显，空字符串保留原值。通过 clear_sms 或 clear_github 为 true 明确清除该通道配置并关闭。关闭开关可保留已保存的密钥。不得在任何日志、错误、浏览器持久化或审计中存放凭据或验证码。

```json
{
  "version": 1,
  "sms_enabled": false, "sms_registration": false, "sms_configured": false,
  "sms_sign_name": "", "sms_template_code": "", "sms_code_param": "code",
  "github_enabled": false, "github_registration": false, "github_configured": false,
  "github_client_id": "", "github_callback_url": "https://review.example.org/api/v1/auth/github/callback"
}
```

PUT 另接收只写 sms_access_key_id、sms_access_key_secret、github_client_secret。保存注册开关时，对应登录关闭则注册自动关闭，登录开启但全站仅邀请可保留注册偏好。全站开关通过现有 /system/settings 管理。公开配置及登录执行时均取生效值。

- GET /me 保留 id、email、is_admin。未绑定邮箱时 email 为空字符串，界面展示“未绑定邮箱”。新增 phone_masked 和 github_login 两个可空字符串，以及布尔 has_password。不向其他成员暴露手机号。
- POST /auth/sms/send 发送 {phone}，POST /auth/sms/login 发送 {phone,code}。仅中国大陆手机号，接受 11 位或 +86 前缀。验证码为 6 位字符串，5 分钟内有效，再发间隔至少 60 秒。发送成功返回 {ok:true}。登录成功设置会话并返回与邮箱登录一致的数据。未绑定手机仅在允许短信注册时首次登录建号，生成个人空间。
- POST /me/phone/send 发送 {phone}，POST /me/phone/bind 发送 {phone,code}，DELETE /me/phone 解绑。绑定和登录验证码不可互用，绑定需验证当前账号和会话。绑定已有电话时拒绝覆盖，须先安全解绑。
- POST /me/email/send 发送 {email}，POST /me/email/bind 发送 {email,code,password}。仅无邮箱账号可用，验证新邮箱后设置密码。已有邮箱无密码的账号可通过原有忘记密码设置。所有绑定或解绑成功返回 {ok:true}。为避免锁死，手机或 GitHub 解绑须已有邮箱密码。关闭渠道后仍允许登录中的用户安全解绑。
- POST /auth/github/login 和 POST /me/github/bind 请求体 {}，返回 {authorization_url} 和一次性浏览器 Cookie。GET /auth/github/callback 处理回调。成功跳转 / ，失败跳转 /?quick_error=github 或 /?quick_error=github_link 或 /?quick_error=github_registration，分别对应失败、需先从原账号绑定、注册不开放。禁止传回上游错误详情。DELETE /me/github 解绑。仅新注册时读取 GitHub 已验证主邮箱，邮箱与本地账号冲突时必须先登录再绑定。身份按不可变 GitHub 用户 ID 识别。

## 上线和停用

- 先部署迁移 0007–0009。管理员按[配置页面说明](quick-ui.md)逐项开启。凭据加密保存，每次更新都会使未完成的验证码与授权失效。关闭前请提醒单一渠道用户补绑邮箱并设置密码。详见[管理与邮箱补绑](quick-settings.md)。
- [短信验证码](sms.md)按登录和绑定场景分开。系统持久化手机号的 HMAC 索引和掩码。[GitHub 登录](github-login.md)使用不可变的用户 ID，注册时核对已验证的主邮箱。重新开启渠道后原绑定仍然有效。
- 生产固定使用阿里云 [SendSms](https://help.aliyun.com/zh/sms/developer-reference/api-dysmsapi-2017-05-25-sendsms) 与 [ACS3 签名](https://help.aliyun.com/zh/sdk/product-overview/v3-request-structure-and-signature)、[GitHub 授权码流程](https://docs.github.com/en/apps/oauth-apps/building-oauth-apps/authorizing-oauth-apps)及[已验证邮箱](https://docs.github.com/en/rest/users/emails)。只有 demo 且显式设置 RH_TEST_SMS_URL 或 RH_TEST_GITHUB_URL 才可使用严格限定的 http://127.0.0.1:端口 测试服务。GitHub 替身基址同时服务授权、令牌、/user 和 /user/emails。不得在生产允许测试端点。凭据禁止跟随重定向。
