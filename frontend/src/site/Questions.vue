<script setup lang="ts">
import { computed, ref } from 'vue';
import { Search } from '@lucide/vue';
const props = defineProps<{ searchable?: boolean }>();
const term = ref('');
const questions = [
  [
    '个人开发者需要申请企业入驻吗？',
    '不需要。注册后进入个人空间，即可接入自己的 Git 仓库、配置智能体和评审策略。使用平台模型可购买个人套餐或按量付费，也可以配置自己的模型密钥。',
  ],
  [
    '接入一个仓库需要哪些步骤？',
    '登录工作台，选择“接入仓库”，填写 Git 实例地址和机器人令牌。选好仓库后验证权限、确认评审策略，再推送一次提交检查事件是否送达。',
  ],
  [
    '可以使用自己的模型吗？',
    '可以。管理员配置允许访问的模型地址后，个人或已获授权的团队可在资源管理中添加模型连接，再为智能体选择对应模型。请确认模型服务符合团队的代码保密要求。',
  ],
  [
    '代码评审会自动阻止合并吗？',
    '当前版本提供评审报告、状态和人工复核记录。实际合并权限由 Git 平台控制，请在对应仓库中配置并核验分支保护规则。',
  ],
  [
    '私有化部署需要哪些服务？',
    '部署需要 Docker Engine 和 Compose。应用使用 PostgreSQL 存储业务数据，使用 Redis 管理任务队列。使用外部模型时，相关代码片段会发送至配置的模型服务。',
  ],
];

const moreQuestions = [
  [
    '没有收到评审结果，先检查哪里？',
    '在“钩子与事件”查看最近一次投递是否通过验签，再核对来源分支和文件路径是否命中策略。若已创建任务，可以用提交 SHA 查询“评审记录”。',
  ],
  [
    '为什么工作台有报告，Git 平台没有评论？',
    'Gogs 和通用 Git 网桥只生成本地报告。其他平台请到“回写日志”查看投递结果，再检查机器人是否有评论和提交状态的写入权限。',
  ],
  [
    '提交更新后，还能使用之前的复核结论吗？',
    '复核与当前快照关联。来源分支有新提交或目标分支变化时，请在当前快照中核对评审与复核状态。',
  ],
  [
    '本机演示的验证码在哪里查看？',
    '默认使用 Mailpit 收取测试邮件。在运行演示服务的机器上打开 http://127.0.0.1:18025，选择注册邮箱收到的最新邮件。',
  ],
  [
    '如何选择个人模式和团队模式？',
    '个人空间使用机器人令牌即可接入，无需创建团队。团队空间中的个人模式需要在同一 Git 实例绑定身份并验证仓库所有权。团队协作请选择团队模式。Gogs 和通用 Git 网桥仅支持团队模式。',
  ],
  [
    '使用自己的模型时，代码会发送到哪里？',
    '评审用到的代码片段会发送到相应智能体配置的模型服务。使用前请核对服务地址和团队的数据使用要求。',
  ],
];
const matches = computed(() =>
  props.searchable
    ? [...questions, ...moreQuestions].filter((row) =>
        row.join(' ').toLowerCase().includes(term.value.trim().toLowerCase()),
      )
    : questions,
);
</script>
<template>
  <div class="answers">
    <el-input
      v-if="searchable"
      class="find"
      v-model="term"
      :prefix-icon="Search"
      type="search"
      aria-label="搜索常见问题"
      placeholder="搜索问题或关键词"
    />
    <p v-if="!matches.length" role="status">
      没有找到相关问题。<el-button class="link" @click="term = ''" link type="primary">清空搜索</el-button>
    </p>
    <el-collapse v-else class="faq">
      <el-collapse-item
        v-for="[question, answer] in matches"
        :key="question"
        :name="question"
        :title="question"
      >
        <p>{{ answer }}</p>
      </el-collapse-item>
    </el-collapse>
  </div>
</template>
<style scoped>
.faq {
  border-top: none;
  --el-collapse-border-color: var(--line);
  --el-collapse-header-bg-color: transparent;
  --el-collapse-content-bg-color: transparent;
  --el-collapse-header-text-color: var(--ink);
  --el-collapse-header-font-size: var(--site-font);
}
.faq :deep(.el-collapse-item__header) {
  min-height: 68px;
  line-height: 1.7;
  text-align: left;
  padding: 12px 0;
  font-size: 1.0625rem;
}
.faq :deep(.el-collapse-item__header:is(.is-active, :hover)) {
  color: var(--accent);
}
.faq :deep(.el-collapse-item__content) {
  padding: 0 20px 20px 0;
}
@media (max-width: 760px) {
  .faq :deep(.el-collapse-item__header) {
    font-size: 15px;
    min-height: 56px;
  }
}
.answers {
  max-width: 880px;
  margin: auto;
}

.find {
  --el-input-height: 48px;
  margin-bottom: 22px;
  font-size: 15px;
}
.find :deep(.el-input__prefix) {
  color: var(--accent);
}
</style>
