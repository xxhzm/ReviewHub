<script setup lang="ts">
import { ArrowRight } from '@lucide/vue';
const steps = [
  [
    '接收 Git 事件',
    '推送代码或更新拉取请求后，ReviewHub 验证投递签名并记录事件。没有触发任务时，先在“钩子与事件”核对投递时间和跳过原因。',
  ],
  [
    '匹配分支策略',
    '根据来源分支、目标分支和变更路径匹配评审规则。在“三阶段策略”里预览此次提交会触发哪些检查。',
  ],
  [
    '智能体并行评审',
    '各智能体按配置检查代码或读取现有报告。打开“评审记录”，按同一提交 SHA 对比各项检查的结果。',
  ],
  [
    '汇总评审结果',
    '把当前快照下的评审结论汇总，标出需要人工判断的问题。有未解决的问题时，复核人可以查看原始报告和变更内容。',
  ],
  [
    '回写或人工复核',
    '在支持回写的平台查看评论和状态，或在工作台完成复核。提交发生变化后，重新核对当前快照，最终在 Git 平台执行合并。',
  ],
];
</script>
<template>
  <div class="wrap inner workflow">
    <article class="sheet">
      <h2>一条变更的处理过程</h2>
      <ol class="guide-steps">
        <li v-for="[title, text] in steps" :key="title">
          <h3>{{ title }}</h3>
          <p>{{ text }}</p>
        </li>
      </ol>
    </article>
    <section class="sheet">
      <h2>合并前核对</h2>
      <p>
        确认源提交、目标分支和复核记录都对应当前变更。ReviewHub 提供评审报告，合并权限由 Git
        平台的分支保护规则控制。
      </p>
      <router-link class="more" to="/examples">查看重复扣款案例<ArrowRight /></router-link>
    </section>
  </div>
</template>
<style scoped>
.workflow {
  display: grid;
  grid-template-columns: 2fr 1fr;
  gap: 24px;
  align-items: start;
}
.workflow section {
  background: linear-gradient(135deg, #fff, #e4eeff);
  border-top: 3px solid var(--accent);
}
@media (max-width: 850px) {
  .workflow {
    grid-template-columns: 100%;
  }
}
</style>
