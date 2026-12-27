# 通用 Git 网桥独立验收

2026-12-27 在 macOS 26.6.2、Python 3.15.2、Git 2.56.1、Docker Engine 29.2.1 的新建隔离环境实测。网桥黑盒测试 **11/11 通过**，真实 ReviewHub 进程回归通过。部署步骤、读取上限和兼容范围见[管理员手册](git-bridge.md)，协议见 [generic v1](git-platforms.md)。

## 网桥和镜像同步

从项目根目录执行。需要 Python 3.11+、支持 SHA-256 和 git-http-backend 的 Git、Bash、支持 `req -addext` 的 OpenSSL。脚本需要保留执行权限，尤其是同步和 askpass 脚本。此组不使用 Docker 或外部网络。

```sh
bash -n scripts/git-mirror-sync.sh
sh -n scripts/git-mirror-askpass.sh
python3 -B tests/fixtures/bridge/test_bridge.py -v
```

[测试代码](../tests/fixtures/bridge/test_bridge.py)每例使用临时目录、全新裸仓库、回环端口和随机凭据，独立启动 Python 网桥，检查 HTTP 响应与原始回调正文。预期日志包含故意模拟的读取失败和回调重试。

| 覆盖 | 已验证结果 |
|---|---|
| 权限和路由 | 0600 配置、令牌、协议、分页、仓库隔离、URL 和事件限制。拒绝任意路径、缩写 SHA、无效对象、超大请求 |
| 提交集合 | 分叉合并图、排除旧历史、回退、分页结束、1500/1501 边界。SHA-1 和 SHA-256 分别验证 |
| 文本差异 | 根提交、第一父差异、无替换对象干扰、无本地 diff 或 textconv。拒绝空变更、浅仓库、二进制、非法 UTF-8、LFS 指针、子模块、超大 blob 或补丁 |
| 生命周期 | 首次基线、同 URL 幂等创建、密钥不回显、测试签名、新增分支、更新、回退、删除、忽略标签、密钥更新、暂停与恢复、幂等脱钩 |
| 可靠性 | 扫描故障不推进基线。307 不跟随，重启后保留相同投递 UUID 与正文，随后补发停机期间变更。等待确认事务落盘再重启时没有重复 |
| HTTPS 同步 | 临时自签证书、只在回环监听的 [Git Smart HTTP](https://git-scm.com/docs/git-http-backend)、一次性 HTTP Basic 认证。实际调用同步脚本执行 Git 拉取，核对首次认证后重定向失败不建立镜像、成功更新触发签名投递、差异可读、强推和删分支同步、来源更换被拒绝 |

## ReviewHub 端到端回归

需要本地 Docker Unix socket、项目 Rust 工具链、已构建的 debug 后端及项目锁定的 PostgreSQL 16、Redis 7.2 镜像。镜像摘要固定在[回归脚本](../scripts/verify-bridge.py)的 `PG`、`REDIS` 常量中，使用 `--pull=never`。提前按项目 Compose 配置准备相同镜像。回归不读取已有部署的配置文件。若已有当前版本二进制，可省略构建。

```sh
(
  if [ -x "$PWD/.local/cargo/bin/cargo" ]; then
    export RUSTUP_HOME="$PWD/.local/rustup" CARGO_HOME="$PWD/.local/cargo"
    export PATH="$CARGO_HOME/bin:$PATH"
  fi
  cd backend && cargo build --locked --bin reviewhub
)
python3 scripts/verify-bridge.py
```

本次回归使用全新 Docker 网络、临时存储、动态回环端口、独立数据库与 Redis 密码。实际运行迁移 0001–0006、`init-admin`、API、Worker、网桥及本地演示模型。将新建工作仓库的变更通过 `git push` 推送至临时裸仓，禁用 Git 模板和钩子。回归通过登录会话调用业务 API，在最后以只读事务直接核对 PostgreSQL。脚本会停止临时进程并移除容器、网络、凭据及临时目录。复测结束后确认无本轮容器或网络残留。

| 操作 | 最近一次实测证据 |
|---|---|
| 实例与仓库 | generic v1 协议通过，团队仓库可选择、预检、绑定。重复安装后仅有一个 push 订阅，`strict=false` |
| 回调 | 测试钩子验签成功，无评审任务。未签名请求返回 403，没有入队 |
| 真实推送 | 首次变更 `e7f5ac26f202`，恢复后 `390fe3a55db6`。两个 SHA 前缀仅对应本次临时仓库，复现时会改变。演示模型收到了匹配上一次文件内容和此次变更的 unified diff，两个提交均有对应验签记录与报告 |
| 暂停与恢复 | 暂停期间推送没有生成报告，修复后下次推送成功。最后解除绑定并删除订阅，钩子列表为空 |
| 本地记录 | `review_runs` 共 2 条。`pending` 和 `summary` 各 2 条，均为 `LOCAL_ONLY`，`remote_id` 与 `last_error` 为空。`writeback_attempts` 为 0 |
| 审批边界 | 未找到 PR 门禁，提交快照不能申请 PR 例外。`exceptions` 与 `manual_reviews` 均为 0 |

演示模型固定返回带标记的 PASS。此处只验证差异到达、报告生成和本地状态，不能说明模型质量或托管平台允许合并。两组测试分别覆盖 HTTPS 上游至签名接收器、裸仓推送至 ReviewHub 后端。未使用任何托管商真实凭据，未运行对外 SSH 会话、生产 HTTPS 反代或 Linux systemd 服务。各平台授权和正式部署仍需管理员在获授权的独立环境验证。
