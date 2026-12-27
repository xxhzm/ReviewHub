import { Boxes, CodeXml, Workflow, GitBranch, Cloud, MessagesSquare, Building2 } from '@lucide/vue';
import { publisher } from './catalog';

export const sitePages = [
  {
    path: 'products',
    title: '核心产品',
    intro: '从评审策略到团队权限，了解 ReviewHub 如何配合你的开发流程。',
    icon: Boxes,
    component: () => import('./Products.vue'),
  },
  {
    path: 'examples',
    title: '评审示例',
    intro: '一次支付重试引发了重复扣款。跟随这次代码变更，看看团队如何发现、修复并验证问题。',
    icon: CodeXml,
    component: () => import('./Examples.vue'),
  },
  {
    path: 'workflow',
    title: '评审流程',
    intro: '从推送代码到核对合并结果，了解每一步发生了什么，以及去哪里查看记录。',
    icon: Workflow,
    component: () => import('./Workflow.vue'),
  },
  {
    path: 'integrations',
    title: '接入方式',
    intro: '选择你的 Git 平台，查看可用的评审阶段、授权要求和接入步骤。',
    icon: GitBranch,
    component: () => import('./Integrations.vue'),
  },
  {
    path: 'deployment',
    title: '交付与部署',
    intro: '根据团队规模、数据存放位置和运维条件，选择适合的运行方式。',
    icon: Cloud,
    component: () => import('./Deployment.vue'),
  },
  {
    path: 'faq',
    title: '常见问题',
    intro: '查找仓库接入、模型配置、评审结果和部署相关的解答。',
    icon: MessagesSquare,
    component: () => import('./Faq.vue'),
  },
  {
    path: 'about',
    title: '关于我们',
    intro: 'ReviewHub 是' + publisher + '旗下的 AI 代码评审平台。',
    icon: Building2,
    component: () => import('./About.vue'),
  },
];
