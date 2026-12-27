<p align="center">
  <a href="https://yunque.cc/"><img src="docs/brand/yunque.png" width="112" alt="云鹊网络"></a>
</p>

<h1 align="center">ReviewHub</h1>

<p align="center">
  <strong>面向个人开发者与研发团队的开源 AI 代码评审平台</strong><br>
  <a href="https://yunque.cc/">山东省云鹊网络科技有限公司</a> 旗下产品
</p>

<p align="center">
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-MIT-16775d" alt="MIT License"></a>
  <a href="backend/Cargo.toml"><img src="https://img.shields.io/badge/Backend-Rust-374151" alt="Rust 后端"></a>
  <a href="frontend/package.json"><img src="https://img.shields.io/badge/Frontend-Vue%203-338568" alt="Vue 3 前端"></a>
  <a href="compose.yaml"><img src="https://img.shields.io/badge/Deploy-Docker%20Compose-2463cc" alt="Docker Compose 部署"></a>
</p>

<p align="center">
  <a href="#快速开始">快速开始</a> ·
  <a href="#平台支持">平台支持</a> ·
  <a href="docs/deployment.md">私有化部署</a> ·
  <a href="#开发文档">开发文档</a> ·
  <a href="https://github.com/xxhzm/ReviewHub/issues">问题反馈</a>
</p>

ReviewHub 在代码推送、拉取请求（PR）更新和合并前，按仓库策略检查代码变更。开发者可以在评审报告中定位问题、查看证据和修改建议。团队可以为不同分支设置评审规则，指定复核人，并追溯每次评审采用的策略版本。

![ReviewHub 工作台，展示演示仓库的评审次数、通过率、用量趋势与耗时](docs/screens/dashboard.png)

更多界面（演示数据） · [仓库接入与策略配置](docs/screens/repository-setup.png) · [个人套餐](docs/screens/plan-personal.png) · [企业用量与账单](docs/screens/ledger.png)

## 评审流程

| 阶段 | 评审对象 | 典型配置 |
| --- | --- | --- |
| 提交评审 | 推送到分支的提交 | 只检查最新提交，向作者提示代码质量问题 |
| PR 评审 | 拉取请求中的变更 | 检查架构约束和测试覆盖，在支持的平台更新汇总评论 |
| 合并前评审 | 当前合并候选快照 | 对发布分支要求人工复核，记录审批人与例外原因 |

- **智能体**可分别选择模型和评审指令。代码质量、架构规范和单元测试模板可分析变更内容。安全、依赖和许可证模板读取与仓库及提交匹配的已有报告。
- **评审记录**按提交 SHA 和快照关联。重新评审会保留历史结果，并在支持回写的平台更新原有 PR 汇总评论。
- **个人空间**可直接接入仓库。**团队空间**可分配成员角色、仓库权限和审批职责。**平台管理员**负责服务运维、模型和套餐管理，无法通过管理账号查看仓库评审详情。

> [!IMPORTANT]
> 当前采用**仅报告模式**。ReviewHub 的评审结论不会自动阻止或执行合并。需要强制检查时，请在 Git 托管平台单独配置并验证分支保护，尤其要核实同一提交指向不同目标分支时的行为。详见[保护分支验证记录](docs/forge.md#保护分支原生证据)。

## 快速开始

本机演示需要 Git、Docker Engine、支持 BuildKit 的 Docker Compose 插件、Bash、OpenSSL、curl 和 jq。首次启动会下载镜像和依赖，并在容器中构建前后端，无需在宿主机安装 Rust 或 Node.js。

```bash
git clone https://github.com/xxhzm/ReviewHub.git
cd ReviewHub
bash scripts/demo.sh
```

脚本首次运行会生成独立的 `.env.demo`，启动服务和两个 Worker，随后检查服务状态。再次运行会复用已有配置。

| 服务 | 默认地址 | 用途 |
| --- | --- | --- |
| ReviewHub | [127.0.0.1:18080](http://127.0.0.1:18080) | 注册账号、接入仓库、查看评审结果 |
| Mailpit | [127.0.0.1:18025](http://127.0.0.1:18025) | 查收本机注册验证码 |
| Gitea | [127.0.0.1:13000](http://127.0.0.1:13000) | 创建测试仓库，推送提交和发起 PR |

> [!NOTE]
> 演示模型固定返回带有演示标记的 `PASS`，仅用于验证流程。它不会分析代码质量。请使用测试仓库和临时凭据，不要录入生产密钥或发起真实支付。

### 完成第一次评审

1. 在 ReviewHub 用测试邮箱注册，到 Mailpit 读取 8 位验证码。以下示例使用团队模式，登录后请创建并切换到团队空间。个人开发者也可以[直接使用个人空间](docs/deployment.md#个人开发者)。
2. 在 Gitea 创建作者和机器人两个测试账号。用作者账号初始化仓库，授予机器人管理该测试仓库的权限，并为机器人生成专用令牌。
3. 在 ReviewHub 打开「接入仓库」，选择 Gitea 和团队模式。实例地址填写容器内部地址 `http://gitea:3000`。通过权限检查后，只启用「代码质量」，将 Commit 设为「仅提示」、PR 设为「必须通过」，然后安装钩子。
4. 用作者账号向新分支推送一次文本变更并创建 PR。按提交 SHA 在「评审记录」中查看报告，在「回写日志」和 Gitea 的 PR 页面核对评论与检查结果。

[手动演示指南](docs/demo-flow.md#手动演示)提供令牌权限、推送命令和预期结果。也可以在项目根目录运行 `python3 scripts/verify-demo.py`，用独立的临时环境自动验证提交、PR 和回写，结束后自动清理。

<details>
<summary>调整端口、查看状态与停止演示</summary>

如默认端口已被占用，首次启动前运行 `bash scripts/init-demo.sh`，在 `.env.demo` 中修改 `WEB_PORT`、`PUBLIC_BASE_URL`、`GITEA_PORT` 和 `MAILPIT_PORT`。已有该文件时直接编辑即可。

```bash
docker compose -p reviewhub-demo --env-file .env.demo -f compose.yaml -f deploy/demo.yaml --profile demo ps -a
docker compose -p reviewhub-demo --env-file .env.demo -f compose.yaml -f deploy/demo.yaml --profile demo down
```

以上停止命令保留命名卷。首次初始化平台管理员的命令见[演示环境管理](docs/deployment.md#演示环境管理)。

</details>

## 平台支持

| 接入方式 | 评审与回写 | 验证范围 |
| --- | --- | --- |
| Gitea | 提交、PR、评论和检查 | [Gitea 1.25.3 端到端验证](docs/demo-flow.md) |
| GitHub、GitHub Enterprise Server、GitLab | 提交、PR 或 MR、评论和检查 | [接口契约验证](docs/forge.md)，需在目标实例核对授权和版本 |
| Forgejo | 提交、PR、评论和检查 | 适配器验证，真实 OAuth 待验证 |
| Gogs | Push 触发提交评审，在 ReviewHub 查看报告 | [Gogs 0.13.3 私有仓库验证](docs/gogs.md) |
| 通用 Git 网桥 | 通过只读镜像检测分支变化，生成提交报告 | [只读网桥验证](docs/bridge-verification.md) |

使用 Gitee、Bitbucket、Azure DevOps、Codeup、CODING 或 Gerrit 时，可在允许镜像的前提下接入[通用 Git 网桥](docs/git-bridge.md)。网桥不处理原生 PR、评论或检查。详见[平台能力清单](docs/git-platforms.md)。

## 私有化部署与模型接入

生产部署使用 [`.env.example`](.env.example) 和 [`compose.yaml`](compose.yaml)，与本机演示环境隔离。请按[部署指南](docs/deployment.md)配置 HTTPS、邮件、数据库、密钥和 Git 实例白名单，再初始化平台管理员。

接入真实 AI 评审时，先为 API 和 Worker 配置相同的受信 OpenAI 兼容模型网关。管理员可提供平台模型，个人和获准的团队也可使用自带模型。发送私有仓库上下文前，须同时开启部署级和模型级授权。建议先用样本变更试运行，再将智能体发布到仓库策略。

短信登录、GitHub 快捷登录、SaaS 和支付宝收款默认关闭。启用 SaaS 后，个人可购买个人套餐或按量使用平台模型，企业可按仓库和成员规模选购套餐。详见[服务开通与计费](docs/deployment.md#可选服务)。

## 开发文档

后端使用 Rust、Axum、PostgreSQL 和 Redis，前端使用 Vue 3、TypeScript 与 Element Plus。API 接收 Git 事件，Worker 异步执行评审和回写。PostgreSQL 保存评审快照与任务状态，Redis Streams 负责分发任务。

| 主题 | 参考资料 |
| --- | --- |
| 代码与接口 | [Rust 工作区](backend/Cargo.toml) · [前端开发](docs/frontend.md) · [OpenAPI](docs/openapi.json) |
| 仓库与评审 | [Git 授权与回调](docs/forge.md) · [评审与审批](docs/reviews.md) · [身份与权限](docs/foundation.md) |
| 平台管理 | [登录渠道](docs/quick-ui.md) · [个人与企业服务](docs/saas-ui.md) · [模型计费](docs/model-billing.md) · [支付与对账](docs/alipay.md) |
| 运维与验证 | [备份与恢复](docs/reviewhub.md) · [全量测试](docs/testing.md) · [验收记录](docs/progress.md) · [技术决策](docs/decisions.md) |

按[测试环境要求](docs/testing.md#环境)准备工具后，在仓库根目录执行 `bash scripts/test-all.sh`。提交问题时请附上部署方式、Git 平台版本及复现步骤，并移除令牌、密钥和私有代码。

## 开源许可

ReviewHub 采用 [MIT 许可证](LICENSE)。第三方依赖遵循各自的许可证。

Copyright © 2026 [山东省云鹊网络科技有限公司](https://yunque.cc/)
