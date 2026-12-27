# ReviewHub 技术决策

2026-12-27 初始工作目录仅有执行书，未初始化 Git，无另附原型。保留原始文件，采用任务书默认技术选型。环境为 Apple Silicon，Docker Engine 29.2.1、Compose 5.1.0、Node 24.14.0、npm 11.20.0。本机无预装 Rust，使用工作区隔离工具链，版本由 backend/rust-toolchain.toml 指定。仓库锁文件随源码交付。

## 企业与身份

- 同一部署可运行自托管或企业模式。团队空间既有的权限和 UUID 是企业边界。平台管理权限与仓库读取权限独立。新增登录入口由站点独立配置，避免企业接入 Git 时同时改变全站账号策略。
- 席位和仓库在数据库写入时复核。套餐和支付订单保存下单快照。支付宝通知或主动查单验证通过才可入账。模型计费按成功保存的智能体结果核算，预留期间不占用长事务。详见[企业流程](saas-ui.md)和[模型结算](model-billing.md)。
- 自托管升级时不自动开通收费。配置示例和验收金额只用于复现，运营者需要自行设置实际价格和配额。

## 依赖边界

随跨平台需求追加五种直连适配与一种通用接入方式，见[平台矩阵](git-platforms.md)。Gogs 依据 [0.13.3 路由](https://github.com/gogs/gogs/blob/v0.13.3/internal/route/api/v1/api.go) 和[钩子实现](https://github.com/gogs/gogs/blob/v0.13.3/internal/route/api/v1/repo/hook.go)分开处理。无 PR 状态接口的仓库保留提交评审，不发送模拟远端检查。通用网桥将远端同步和本地对象读取分为两个进程，镜像账户与网桥令牌独立。

- Cargo workspace 下的 foundation 负责共享类型、身份、权限、审计及事务内入队。forge 负责 Git 接入、验签与远端 API。reviews 内的纯领域模块只依赖值类型，其应用层负责模型、策略、审批和回写编排。reviewhub 装配路由、迁移、调度和 Worker。保持单个二进制，按进程角色独立扩缩。
- PostgreSQL 为唯一持久事实来源。使用 [行锁与 SKIP LOCKED](https://www.postgresql.org/docs/16/sql-select.html) 分配任务，外部 I/O 移出长事务。Redis 只传最少量索引，消费者用 [XAUTOCLAIM](https://redis.io/docs/latest/commands/xautoclaim/) 回收超时消息，结合 PG 租约代次防止旧结果覆盖。启动依赖按 [Compose 就绪条件](https://docs.docker.com/compose/how-tos/startup-order/) 排序。
- 前端用 Vue 3、TypeScript、Vite、Pinia、Vue Router、Element Plus，同源 Cookie 会话，轮询刷新。只渲染转义后的远端文本。用户合并操作保留在 Git 平台。
- 本机新建隔离实例进行验证，禁止访问或修改用户生产 Git 仓库。先核对 [Gitea 事件](https://docs.gitea.com/usage/repository/webhooks/) 和 [分支保护](https://docs.gitea.com/usage/access-control/protected-branches/)，再按 [GitLab 事件](https://docs.gitlab.com/user/project/integrations/webhook_events/)、[提交](https://docs.gitlab.com/api/commits/)、[评论](https://docs.gitlab.com/api/notes/) 与 [合并结果流水线](https://docs.gitlab.com/ci/pipelines/merged_results_pipelines/) 分开实现。未验证精确候选强制检查时，统一显示“仅报告，未强制保护”。测试替身与真实平台的证据分列。
