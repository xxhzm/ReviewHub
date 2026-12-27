# Gogs 原生接入

适用范围为 Gogs 0.13.3 的团队仓库、分支 Push 与 ReviewHub 本地提交报告。**仅报告，未强制保护**。所有配置均为 `strict=false`，不接入 OAuth、个人模式、PR 评审、远端评论或提交检查。页面上的本地结论不改变 Gogs 的合并权限。评审有错误或未覆盖时，应核对报告原始结论。

## 接入与验证

1. 将受信任的 Gogs HTTPS 根地址加入生产环境的 `FORGE_ALLOWED_URLS`。在 Gogs 创建专用账号和访问令牌，只授权目标仓库。账号需要读取仓库、提交、目录树、归档、文件以及管理仓库钩子的权限。Gogs 必须能访问 ReviewHub 的 HTTPS 回调根地址，内网地址需由 Gogs 管理员评估并按需单独允许。
2. 在 ReviewHub 团队空间的“Git 实例”选择 Gogs，填写根地址和令牌。在“接入仓库”选择已授权仓库和团队模式，检查预检中的钩子权限。只读协作者无法通过此预检。
3. 安装后核对 Gogs 中仅有一条指向本次接入地址 `/hooks/gogs/{endpointId}` 的活动 Push 钩子。在三阶段策略启用 Commit 评审。向授权测试分支推送小型 UTF-8 文本提交，在“钩子与事件”核对真实投递和验签时间，按 SHA 核对报告及回写日志。0.13.3 不提供 API 测试投递。
4. 日志中 `pending` 与 `summary` 的终态 `LOCAL_ONLY` 表示报告仅保存在 ReviewHub，远端 ID 为空，无远端尝试。停用时先暂停接入。确认解除绑定时可选择删除本系统的钩子。若保留旧钩子，重新接入时需要删除并重建以更换签名密钥，随后再次推送验证。若钩子在 Gogs 侧被改动，先核对归属和回调地址。

## 协议与读取边界

以下路径均以 `/api/v1` 为前缀，仓库接口另有 `/repos/{owner}/{repo}` 前缀。对照 [Gogs 0.13.3 路由](https://github.com/gogs/gogs/blob/v0.13.3/internal/route/api/v1/api.go)、[钩子文档](https://github.com/gogs/docs-api/blob/master/Repositories/Webhooks.md) 和 [版本对应的钩子实现](https://github.com/gogs/gogs/blob/v0.13.3/internal/route/api/v1/repo/hook.go)，本机实测如下。

| 能力 | 0.13.3 行为与接入方式 |
|---|---|
| 身份和选库 | 使用 `Authorization: token <PAT>` 请求 `/user`。实测 `/version`、`/repositories/{id}` 返回 404。使用 `/user/repos` 按数值 ID 选库，再按路径读取并复核 ID、全名及 `permissions.admin`。API v1 标记不能证明实例运行的产品版本。 |
| 列表与钩子 | 仓库列表和 `GET /hooks` 忽略 `page=2&limit=1`，按整表读取。POST 创建 `type=gogs`、`events=["push"]`、JSON 格式的活动钩子返回 201。列表不返回 secret。GET 单条和 POST 测试端点均返回 404。PATCH 返回 200，但实测修改 secret 后仍以旧密钥签名。DELETE 返回 204。 |
| 投递 | `X-Gogs-Event: push`、`X-Gogs-Delivery`、`X-Gogs-Signature`。对原始正文计算 HMAC-SHA256，签名为无前缀十六进制。即使同时收到 GitHub 兼容事件头，也只使用 Gogs 头。正文包含 `repository.id`、`sender.id`、`ref`、`before`、`after`。只处理分支 Push，不依赖载荷中的提交列表。 |

[提交列表实现](https://github.com/gogs/gogs/blob/v0.13.3/internal/route/api/v1/repo/commits.go) 从 HEAD 起读，仅接受 pageSize，无法据此证明任意分支区间的完整性。[适配器](../backend/crates/forge/src/gogs.rs) 通过 `/commits/{sha}` 逐对象遍历全部父边，父提交先于子提交，去重后以 after 结束。新分支从根覆盖，发生分叉时扣除 before 可达的整个旧图，纯回退返回已核对的新顶端。相同版本和删除分支返回空集合。仅接受完整小写 SHA-1，单次最多读取 1,500 个不同提交，每个至多 32 个父提交。缺失、重复父边、环或超限会使范围读取失败。长历史新分支或分叉可能达到上限或任务超时。

[目录树实现](https://github.com/gogs/gogs/blob/v0.13.3/internal/route/api/v1/repo/tree.go) 将普通、可执行和符号链接 blob 的模式都标为 `120000`，根目录接口和提交里的 tree.sha 回显提交 ID。适配器通过 `/archive/{sha}.zip` 读取 [Git 归档](https://git-scm.com/docs/git-archive) 的提交注释、路径和文件模式，仅在内存解析目录，不解压文件。递归读取 `/git/trees/{id}`，逐项核对路径、类型及子树对象 ID。根目录依赖平台按提交 ID 返回正确的树，无法独立核算根树 ID。对变动文件请求 `/git/blobs/{sha}`，校验 Base64、字节数和 Git blob ID。合并提交对比第一父提交，根提交对比空树，重命名按删除和新增表示。后端不执行仓库命令或脚本。

- 每个版本下载完整 ZIP，压缩后上限 8 MiB。每个版本至多 10,000 个条目、256 个目录（含根目录）、64 层子目录。单次变更至多 128 个文件路径，变动文件新旧内容合计最多 512 KiB，生成的统一差异至多 256 KiB。评审层另有上下文和超时限制。
- 不接受符号链接、子模块、控制字符等不安全路径、非 UTF-8 文本、含 NUL 的变动文件、无变更的提交或归档缺失条目（例如 `export-ignore`）。任一侧含不支持的条目可能使整个差异不可用。读取失败按评审策略记录缺失或错误，不把部分内容作为完整输入交给模型。

## 复现

需要非 root 用户、Git、Python 3.11+、本地 Docker 和项目 Rust 工具链。脚本默认下载并核对[官方 0.13.3 ZIP 包](https://github.com/gogs/gogs/releases/tag/v0.13.3)的 SHA-256。支持 macOS arm64、macOS amd64、Linux amd64 的固定发布包，本次实测主机为 macOS arm64。可选 `--archive /path/to/official.zip` 使用相同摘要的离线包。单独运行 `python3 scripts/gogs-verify.py --protocol-only` 只测 Gogs 协议，无需 Docker 或 ReviewHub。

```bash
(cd backend && cargo test --locked -p forge gogs --lib && cargo build --locked --bin reviewhub)
python3 scripts/gogs-verify.py
```

[脚本](../scripts/gogs-verify.py) 使用临时目录、独立 HOME、随机凭据和回环地址。Gogs 在测试实例的 `[security]` 下仅为 `127.0.0.1` 允许本地回调。脚本不读取部署配置，使用 compose.yaml 中锁定的 PostgreSQL 16 与 Redis 7.2 镜像新建一次性容器，运行迁移、API、Worker 和本地固定响应模型。测试提交、强推和钩子操作仅发生在新建的私有仓库 `rhfixture/sample`，正常退出或抛出异常时清理进程、容器及临时目录。

### 2026-12-27 验证记录

在 macOS arm64、Python 3.15.2、Git 2.56.1、Docker Engine 29.2.1 上运行以上命令，含 0006 迁移。6 项 Gogs Rust 单测通过，覆盖回退、删除、范围上限、提交图异常、对象校验、归档身份、文件路径、模式和补丁边界。`cargo clippy --locked -p forge --tests -- -D warnings` 通过。

| 实测项 | 结果 |
|---|---|
| 授权和钩子 | 只读协作者预检未就绪，仓库管理员选库和安装成功。重复确保后远端仅一条，保留旧钩子解绑后重新接入产生新 ID，新推送验签成功。 |
| 真实推送 | ReviewHub 接收 7 次已验签的分支 Push。首次覆盖 2 个提交，再单次推送 25 个提交，逐 SHA 核对模型输入和报告。随后验证分叉强推、合并图、第一父提交差异。 |
| 差异与报告 | 验证根提交、嵌套文件、无末行换行、删除全部文件、从空树恢复和仅修改可执行位。共 37 份报告，其中 34 个 SHA 有本地演示模型输入。二进制、归档排除文件和符号链接各 1 份记录为错误或待复核，均未发送给模型。 |
| 回写 | 37 组 pending 和 summary 共 74 条，均为 LOCAL_ONLY，remote_id 为空、attempts 为空数组。脚本结束清理临时实例及仓库。 |

真实验证涵盖隔离 Gogs 与 ReviewHub API、队列、Worker 及本地报告。演示模型使用固定响应，未验证模型质量、生产授权、生产网络或其他 Gogs 版本。纯回退和分支删除验证的是提交集合函数，未验证上游对此类更新的实际投递行为。
