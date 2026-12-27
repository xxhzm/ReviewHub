# GitHub.com 快捷登录与注册

管理员可单独开启全站 GitHub 登录，再决定是否允许 GitHub 新用户注册。两项默认关闭。无需 Git 实例、仓库或 `FORGE_ALLOWED_URLS`。此入口不授予仓库访问权限，也不读取或修改空间里的 Git 账号映射。已有的[按实例 OAuth](foundation.md#oauth)继续独立工作。

## 管理员配置

1. 将生产环境的 `PUBLIC_BASE_URL` 设为站点对外的 HTTPS 根地址。反向代理应保留回调查询参数用于转发，访问日志只记录路径，过滤查询串、Cookie、授权头和请求体。确认服务端能通过 HTTPS 访问 `github.com` 和 `api.github.com`。
2. 在系统设置里复制 `github_callback_url`。按 GitHub 的[创建 OAuth App 指引](https://docs.github.com/en/apps/oauth-apps/building-oauth-apps/creating-an-oauth-app)为本站单独注册客户端。Homepage URL 填站点根地址。Authorization callback URL 要与复制的地址完全一致，例如 `https://review.example.org/api/v1/auth/github/callback`。每个环境使用独立客户端，不与仓库授权共用。
3. 在系统设置里保存 Client ID 和 Client Secret，开启 GitHub 登录。保存后密钥不回显，留空会保留原值。开启注册还需要全站注册策略为 `open`。仅邀请期间新用户须通过邀请邮件注册，再登录并绑定。已有绑定可继续登录。
4. 关闭登录会同时关闭 GitHub 注册，保留配置。清除配置会移除本站保存的客户端信息并关闭入口。变更快捷登录配置后，已发起的授权需重新开始。关闭前建议提醒仅使用 GitHub 的用户通过已验证邮箱设置密码。关闭后已登录的用户仍可安全解绑。

## 账号操作

以下路径均相对 `/api/v1`，与[快捷登录合同](quick-login.md)共用站点会话。

| 操作 | 接口 | 结果 |
| --- | --- | --- |
| 登录或注册 | `POST /auth/github/login`，提交 `{}` | 浏览器带上响应设置的一次性 Cookie，顶层跳转到返回的 `authorization_url`。 |
| 绑定 | 登录后 `POST /me/github/bind`，提交 `{}` | 在同一浏览器完成授权，保留发起会话。已绑定的账号须先解绑。 |
| 返回站点 | `GET /auth/github/callback` | 成功返回 303 到 `/`。登录签发 12 小时站点会话，绑定不换会话。通过 `GET /me` 查看 `github_login`。 |
| 解绑 | `DELETE /me/github` | 须有邮箱和密码。成功返回 `{"ok":true}`，撤销其他站点会话，保留当前会话。仅有邮箱时可先使用忘记密码流程。 |

回调失败只跳转到站内固定地址，浏览器和审计都不接收上游错误详情。

- `/?quick_error=github` 表示授权失败、取消、超时、会话或配置变化。请在同一浏览器重新发起，每次只完成一个授权流程。
- `/?quick_error=github_link` 表示无法直接关联身份。例如邮箱已占用、身份已绑定，或 GitHub 未提供唯一且已验证的主邮箱。请核对 GitHub 主邮箱，或先登录原账号再主动绑定。
- `/?quick_error=github_registration` 表示未开放注册。请用已有账号登录，或取得邀请后按邮件指引注册。

## 授权范围与安全边界

- 按 [GitHub OAuth Apps 授权码流程](https://docs.github.com/en/apps/oauth-apps/building-oauth-apps/authorizing-oauth-apps)，浏览器前往 `https://github.com/login/oauth/authorize`。生成独立随机的 state、浏览器标识和 PKCE verifier，发送 S256 challenge。数据库仅保存分用途摘要和加密后的 verifier。浏览器 Cookie 为 HttpOnly、SameSite=Lax，HTTPS 下增加 Secure 和 `__Host-` 前缀。有效期 5 分钟，换令牌前原子消费，失败也不恢复。未使用的过期状态按站点临时身份数据保留策略清理。
- 服务端表单提交到 `https://github.com/login/oauth/access_token`，使用同一回调地址及原始 verifier。每次都用 Bearer 令牌查询 [GET /user](https://docs.github.com/en/rest/users/users#get-the-authenticated-user)。只用正整数 `id` 识别身份，`login` 用于展示且可随用户改名更新。旧实例同号、同名、同邮箱均不会触发自动关联。
- 根据[权限范围说明](https://docs.github.com/en/apps/oauth-apps/building-oauth-apps/scopes-for-oauth-apps)，公开身份字段不需要私有资料权限。绑定及不开放注册时请求空 scope。开放注册时，发起登录尚不知道身份是否已绑定，仅请求 `user:email`。仅当该 ID 尚未绑定且仍允许注册时查询 [GET /user/emails](https://docs.github.com/en/rest/users/emails#list-email-addresses-for-the-authenticated-user)，只接受同时为 `primary` 与 `verified` 的主邮箱。不会用公开资料里的邮箱或次邮箱替代。
- 换令牌及查询身份、邮箱均禁止跟随重定向，响应限 64 KiB。访问令牌和刷新令牌不落库，不传给浏览器或仓库模块。回调响应带 `Cache-Control: no-store` 和 `Referrer-Policy: no-referrer`。
- 重新核对登录开关、配置版本和浏览器会话。事务中锁定快捷配置，绑定时再锁定有效账号与原会话，只有注册时才锁定全站注册策略。用户、个人空间、绑定和会话在同一事务内提交。唯一约束防止同一身份重复建号或绑定到多个用户。个人空间审计包含 `github.registered`、`github.bound`、`github.login`、`github.unbound`，不写入授权参数。
- Redis 对发起和换令牌分别限制为全站每分钟 120 次，绑定另限每账号 10 分钟内 12 次。限流不可用时拒绝请求。

## 本机验证

从仓库根目录执行以下命令。集成脚本需要本机 Docker，自动创建和清理独立的 PostgreSQL、Redis，使用临时密钥和随机回环端口。

```sh
export RUSTUP_HOME="$PWD/.local/rustup" CARGO_HOME="$PWD/.local/cargo"
export PATH="$CARGO_HOME/bin:$PATH"
cd backend
cargo test --locked -p foundation --lib github::
cargo clippy --locked -p foundation --lib --test github -- -D warnings
bash crates/foundation/tests/github.sh
```

单测 2 项、独立集成测试 1 项及上述 Clippy 检查通过。集成脚本使用 PostgreSQL 16.16、Redis 7.2.17 和本机 Axum 协议替身，运行默认忽略的 `github_site_login`。只有 `APP_PROFILE=demo` 且显式指定 `RH_TEST_GITHUB_URL=http://127.0.0.1:端口` 才可使用替身，生产设置该变量会拒绝发起授权。

| 验证项 | 实测结果 |
| --- | --- |
| 授权与回调 | 替身核对回调地址、表单、S256、User-Agent、Bearer 和 scope。错误浏览器、重复参数、取消、过期、空令牌、无效 ID、超大响应均失败。令牌、资料、邮箱端点返回 307 时另一个回环服务收到 0 次请求。 |
| 开关与策略 | 默认关闭。关闭后重新开启拒绝旧 state。等待用户资料期间关闭登录未签发会话，等待邮箱期间切到仅邀请未创建账号。已有身份在关闭注册或仅邀请时仍可登录。 |
| 注册与并发 | 未验证主邮箱、邮箱冲突均未建号。同一 state 并发回调只换取一次令牌。同一 ID 用不同邮箱并发注册只创建一个账号和个人空间。改名后仍登录原账号，禁用账号无法登录。 |
| 绑定与解绑 | 换会话、授权期间退出、身份被占用均拒绝绑定。无密码拒绝解绑。清除通道后可解绑并注销其他会话，保留旧实例身份。 |
| 运维 | 检查逾期清理、审计、限频 429 和 Redis 断连 503。未访问真实用户账号，未发送短信或邮件。 |

以上证据覆盖本机协议交互。GitHub.com 真实授权页面、线上回调代理和生产客户端仍待部署环境验证。
