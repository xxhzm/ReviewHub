import { Bot, Boxes, Building2, GitBranch, Cloud, Server, Monitor } from '@lucide/vue';
export const publisher = '山东省云鹊网络科技有限公司';
export const products = [
  {
    key: 'engine',
    kicker: 'ReviewHub Engine',
    specs: [
      { label: '评审阶段', value: '提交、拉取请求、合并前评审，实际合并由 Git 平台控制' },
      { label: '原生回写', value: 'PR 汇总评论自动去重更新、状态检查与独立回写日志' },
      { label: '例外审批', value: '评论指令 /reviewhub request，独立审批人签批，合并后自动核销' },
      { label: '可靠性保障', value: '多 Worker 横向扩展、租约超时接管、死信队列与全链路耗时观测' },
    ],
    icon: Boxes,
    title: '三阶段策略引擎',
    subtitle: '按分支配置评审规则',
    description:
      '按来源分支与目标分支设置不同规则。日常开发分支只提示问题，发布分支可以要求人工复核。保存前可预览哪些规则会生效。',
    items: ['规则预览', '策略版本', '快照审计'],
  },
  {
    key: 'agents',
    kicker: 'ReviewHub Agents',
    specs: [
      { label: '内置维度', value: '代码质量、架构规范、单元测试、代码安全、依赖风险、开源协议' },
      { label: '模型路由', value: '平台多模型池（OpenAI 兼容）+ 自带模型（BYOK）' },
      { label: '静态报告模式', value: '安全、依赖、协议类智能体支持仅读静态报告，零模型调用成本' },
      { label: '计费透明', value: '个人可购买套餐或按量付费，企业可按仓库数量和成员席位选择套餐' },
    ],
    icon: Bot,
    title: '多智能体协作',
    subtitle: '为不同任务选择模型',
    description:
      '为代码质量、架构规范和单元测试选择合适的模型，也可让智能体读取已有的安全、依赖和开源协议报告。发布前可用样本试跑并对比版本。',
    items: ['内置模板', '自带模型', '试运行'],
  },
  {
    key: 'enterprise',
    kicker: 'ReviewHub Cloud',
    specs: [
      { label: '企业与配额', value: '入驻申请审核、暂停恢复、仓库上限与成员席位独立调控' },
      { label: '自助收款对账', value: '支付宝电脑网站购买套餐、续费与预充值，服务端验签查单发权' },
      { label: '快捷登录渠道', value: '邮箱密码、阿里云短信验证码、GitHub 登录与 Git 实例 OAuth 独立开关' },
      { label: '安全默认策略', value: '所有外部支付与快捷渠道默认关闭，按需在管理后台逐项启用' },
    ],
    icon: Building2,
    title: '企业空间管理',
    subtitle: '集中管理团队与用量',
    description:
      '按空间分配仓库和成员席位，分别管理团队成员与仓库权限。企业管理员可查看套餐、用量和账单明细。',
    items: ['团队权限', '配额管理', '账单明细'],
  },
  {
    key: 'bridge',
    kicker: 'ReviewHub Bridge & Self-Host',
    specs: [
      { label: '原生直连平台', value: 'GitHub、GitHub Enterprise、GitLab、Gitea、Forgejo、Gogs' },
      { label: '通用只读网桥', value: '通过只读镜像同步允许镜像的其他 Git 仓库' },
      { label: '安全白名单', value: 'FORGE_ALLOWED_URLS 与 MODEL_ALLOWED_URLS 精确匹配，禁止重定向泄密' },
      { label: '容器加固', value: 'read_only: true、cap_drop: ALL、无特权用户运行与加密备份恢复' },
    ],
    icon: GitBranch,
    title: 'Git 接入与网桥',
    subtitle: '连接云端与自建仓库',
    description:
      '可以直接连接支持的 Git 平台，也可通过只读网桥同步其他仓库。网桥仅触发提交评审，评审报告保存在 ReviewHub 中。',
    items: ['原生直连', '只读镜像', '事件验签'],
  },
] as const;
export const platforms = [
  {
    id: 'github',
    name: 'GitHub',
    summary: 'GitHub.com 与企业自建版',
    hint: '连接 GitHub.com 或企业实例，授权专用机器人读取代码和拉取请求、管理仓库钩子并回写评论和提交状态。',
  },
  {
    id: 'gitlab',
    name: 'GitLab',
    summary: '推送与合并请求评审',
    hint: '填写 GitLab 实例根地址。机器人需要项目 Maintainer 角色及相应 API 权限，以安装项目钩子并回写合并请求。',
  },
  {
    id: 'gitea',
    name: 'Gitea',
    summary: '提交评审与 PR 汇总',
    hint: '为测试仓库准备有管理权限的机器人账号，授予读取用户、访问仓库、钩子和评论所需的权限。',
  },
  {
    id: 'forgejo',
    name: 'Forgejo',
    summary: '提交评审与 PR 汇总',
    hint: '选择 Forgejo 适配器，填入自建实例根地址。确认机器人可读取 PR、管理钩子、更新评论与提交状态。',
  },
  {
    id: 'gogs',
    name: 'Gogs',
    summary: '通过推送触发提交评审',
    hint: '使用专用机器人连接 Gogs 实例，确认其有权限读取仓库并安装 Push 钩子。',
  },
  {
    id: 'bridge',
    name: '通用 Git 网桥',
    summary: '只读同步其他 Git 仓库',
    hint: '请管理员为允许镜像的仓库配置只读网桥。网桥定时同步分支并发送签名事件，在 Git 实例中填写网桥地址和专用令牌。',
  },
];
export const deliveries = [
  {
    key: 'enterprise',
    icon: Cloud,
    title: '云端 SaaS',
    desc: '个人注册即可评审，企业可统一管理团队成员和用量。',
    action: '查看云端方案',
  },
  {
    key: 'prod',
    icon: Server,
    title: '私有化部署',
    desc: '在自己的服务器上运行服务，按需扩展评审进程并管理备份。',
    action: '查看部署命令',
  },
  {
    key: 'demo',
    icon: Monitor,
    title: '本机演示',
    desc: '使用示例仓库和模拟模型，在本机走完一次评审流程。',
    action: '获取演示命令',
  },
] as const;
export type DetailKey = (typeof deliveries)[number]['key'];

export const detailSpecs: Record<
  DetailKey,
  {
    kicker: string;
    title: string;
    summary: string;
    specs: readonly { label: string; value: string }[];
    code?: string;
    primaryLabel: string;
    primaryTo: string;
  }
> = {
  enterprise: {
    kicker: 'ReviewHub Cloud',
    title: '个人使用与企业协作',
    summary: '个人仓库和团队项目各自独立。切换空间即可管理不同项目的评审策略、模型和账单。',
    specs: [
      { label: '个人开发', value: '注册后直接接入仓库，可购买个人套餐、按量付费或配置自己的密钥。' },
      { label: '启用企业版', value: '由系统管理员启用企业服务，再申请开通企业空间。' },
      { label: '企业套餐', value: '根据仓库数、成员席位和模型用量选择可用套餐。' },
    ],
    primaryLabel: '前往企业中心',
    primaryTo: '/company',
  },

  prod: {
    kicker: 'Linux 私有化部署',
    title: '生产级 Docker Compose 部署命令',
    summary:
      '适用于企业自有服务器与内网隔离环境，支持横向扩展多 Worker，配套健康探针、加密备份与受控恢复脚本。',
    specs: [
      { label: '运行依赖', value: 'Docker Engine + Compose 插件（无需宿主机安装 Rust 或 Node）' },
      { label: '健康检查', value: '/health/live 进程探针 · /health/ready 全栈就绪探针' },
    ],
    code: `# 1. 生成最小权限配置并填写受信地址、白名单与密钥
umask 077 && cp .env.example .env

# 2. 校验编排、构建镜像并启动多 Worker 集群
docker compose config --quiet
docker compose up -d --build
docker compose up -d --scale worker=2

# 3. 初始化首位系统管理员并运行冒烟检查
docker compose exec -T api reviewhub init-admin owner@company.com < /run/secrets/init_pass
bash scripts/smoke.sh http://127.0.0.1:8080`,
    primaryLabel: '进入系统运维',
    primaryTo: '/system',
  },
  demo: {
    kicker: '本机一键演示',
    title: '启动本机演示环境',
    summary:
      '自动创建隔离网络与独立演示数据，内置双 Worker、Gitea 测试仓库、Mailpit 邮件收件箱与模拟模型服务。',
    specs: [
      { label: '默认访问地址', value: 'ReviewHub http://127.0.0.1:18080 · Gitea :13000 · Mailpit :18025' },
      { label: '安全隔离', value: '演示网络全隔离，真实支付宝支付与短信发送保持关闭' },
    ],
    code: `# 一键启动全套本机演示环境并执行冒烟验收
bash scripts/demo.sh

# 查看服务运行状态
docker compose -p reviewhub-demo --env-file .env.demo \\
  -f compose.yaml -f deploy/demo.yaml --profile demo ps -a`,
    primaryLabel: '立即进入工作台',
    primaryTo: '/dashboard',
  },
};
