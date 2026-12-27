<script setup lang="ts">
import { computed, ref } from 'vue';
import {
  GitCommitHorizontal,
  GitPullRequest,
  GitMerge,
  CircleCheck,
  CodeXml,
  Bot,
  GitBranch,
} from '@lucide/vue';
defineProps<{ expanded?: boolean }>();
const stages = [
  {
    icon: GitCommitHorizontal,
    label: '提交评审',
    name: 'Commit',
    next: '先复现重试场景，再按订单号验证重复请求只产生一笔扣款。提交修复后，按新的提交标识查看后续报告。',
    title: '推送代码，及时发现问题',
    desc: '开发者推送支付模块的改动后，ReviewHub 按分支策略检查这次提交，发现重试时可能重复扣款。',
    points: ['接收并验证 Git 平台的推送事件', '按分支和文件路径匹配评审规则', '把问题定位到具体的代码行'],
    path: 'src/billing/reconcile.rs',
    ref: '878a67da',
    lines: ['fn settle(order: Order) {', '    debit(order.amount);', '}'],
    verdict: '存在重复扣款风险',
    detail: '第 43 行直接执行扣款。建议在同一事务中先核对订单结算状态，再扣款并更新状态。',
  },
  {
    icon: GitPullRequest,
    label: '拉取请求评审',
    name: 'Pull Request',
    next: '在同一订单上同时发起两次请求，核对余额变化和流水条数。把测试结果附在 PR 中，供复核人确认。',
    title: '汇总意见，回到原来的 PR',
    desc: '开发者补充了结算判断。多个智能体并行检查本次修改，团队可以直接在拉取请求中查看汇总意见。',
    points: ['分别检查代码质量、架构与测试', '更新已有评论，减少重复消息', '把待确认的问题交给人工复核'],
    path: 'PR #184',
    ref: 'fix/payment-retry',
    rows: [
      ['代码质量', '通过'],
      ['架构规范', '通过'],
      ['单元测试', '待复核'],
    ],
    verdict: '建议补充并发重试测试',
    detail: '请确认两次相同的请求同时到达时，余额只会扣减一次。',
  },
  {
    icon: GitMerge,
    label: '合并前评审',
    name: 'Pre-Merge',
    next: '核对源提交 3bf0c7a2 和目标分支 main。若合并前又有提交，先切换到最新快照，重新核对结论与复核记录。',
    title: '合并之前，再核对一次变更',
    desc: '测试补齐后，团队在合并前核对目标分支、提交版本和复核记录，确认评审结论对应当前代码。',
    points: ['检查当前快照对应的评审结果', '记录人工复核和例外审批意见', '在原 Git 平台完成最终合并'],
    path: 'PR #184 → main',
    ref: '3bf0c7a2',
    rows: [
      ['提交评审', '通过'],
      ['拉取请求评审', '通过'],
      ['人工复核', '已确认'],
    ],
    verdict: '当前快照已通过评审',
    detail: '此结果仅作报告。是否允许合并，由 Git 平台的分支保护规则决定。',
  },
];
const stageIndex = ref(0);
const stage = computed(() => stages[stageIndex.value]);
</script>
<template>
  <div class="choices" role="group" aria-label="选择评审阶段">
    <el-button
      v-for="(item, i) in stages"
      :key="item.name"
      :aria-pressed="stageIndex === i"
      @click="stageIndex = i"
    >
      <component :is="item.icon" />{{ item.label }}
    </el-button>
  </div>
  <div class="example split" aria-live="polite">
    <div>
      <span class="eyebrow">{{ stage.name }}</span>
      <h3>{{ stage.title }}</h3>
      <p>{{ stage.desc }}</p>
      <ul>
        <li v-for="point in stage.points" :key="point"><CircleCheck />{{ point }}</li>
      </ul>
    </div>
    <div class="sample">
      <div class="file">
        <CodeXml />{{ stage.path }}<code>{{ stage.ref }}</code>
      </div>
      <div class="snippet" v-if="stage.lines">
        <code v-for="(line, i) in stage.lines" :key="i"
          ><span>{{ 42 + i }}</span
          >{{ line }}</code
        >
      </div>
      <div v-else class="review-rows">
        <div v-for="[label, result] in stage.rows" :key="label">
          {{ label }}<span :class="{ pending: result === '待复核' }">{{ result }}</span>
        </div>
      </div>
      <div class="verdict">
        <strong><Bot />{{ stage.verdict }}</strong>
        <p>{{ stage.detail }}</p>
      </div>
    </div>
  </div>
  <div v-if="expanded" class="takeaway" aria-live="polite">
    <h2>如何处理这条意见</h2>
    <p>{{ stage.next }}</p>
    <router-link class="more" to="/workflow">查看完整评审流程 <GitBranch /></router-link>
  </div>
</template>

<style scoped>
.example {
  background: white;
  padding: 56px 5.4%;
  min-height: 28em;
  border-radius: 0 0 5px 5px;
}
.example ul {
  padding: 0;
  list-style: none;
  margin: 24px 0 0;
  color: var(--copy);
  font-size: var(--site-action);
}
.example li,
.file,
.verdict strong {
  display: flex;
  align-items: center;
  gap: 10px;
}
.example li + li {
  margin-top: 13px;
}
.example li svg {
  color: white;
  fill: var(--accent);
  width: 22px;
  height: 22px;
}
.sample {
  border: 1px solid var(--line);
  border-radius: 6px;
  font-size: var(--site-small);
  overflow: hidden;
  box-shadow: 0 10px 32px #344e940c;
}
.file {
  padding: 14px 20px;
  background: var(--surface);
  font-weight: 600;
}
.file code {
  margin-left: auto;
  color: var(--quiet);
}
.snippet,
.review-rows {
  padding: 15px 0;
}
.snippet code,
.review-rows div {
  display: flex;
  gap: 16px;
  white-space: pre-wrap;
  line-height: 2.35em;
  padding: 0 20px;
}
.snippet code {
  font-size: var(--site-caption);
}
.snippet code span {
  color: var(--quiet);
}
.snippet code:nth-child(2) {
  background: #fff6e6;
  color: #9a5314;
}
.review-rows div {
  justify-content: space-between;
}
.review-rows span {
  color: #087456;
}
.review-rows .pending {
  color: #9a5314;
}
.verdict {
  margin: 0 16px 16px;
  padding: 16px 18px;
  background: var(--pale);
  border-radius: 4px;
}
.verdict strong {
  color: var(--accent);
}
.verdict p {
  font-size: var(--site-small);
  margin-top: 6px;
  min-height: 3.7em;
}

@media (min-width: 1440px) {
  .verdict svg,
  .file svg,
  .example li svg {
    width: 1.35em;
    height: 1.35em;
  }
  .file code {
    font-size: 0.86em;
  }
  .example {
    padding-block: 3.5em;
  }
  .example li + li {
    margin-top: 0.86em;
  }
  .file,
  .snippet,
  .review-rows {
    padding-block: 1em;
  }
  .verdict {
    padding: 1.2em;
    margin: 0 1.2em 1.2em;
  }
}
@media (max-width: 980px) {
  .example {
    padding: 36px 4%;
  }
}
@media (max-width: 760px) {
  .example {
    padding: 24px 5%;
  }
  .example li {
    font-size: 14px;
  }
  .file,
  .snippet code,
  .review-rows div {
    padding-inline: 12px;
    gap: 8px;
    font-size: 12px;
  }
  .verdict {
    margin: 0 10px 10px;
    padding: 12px;
  }
}

.takeaway {
  margin-top: 20px;
  background: #fff;
  padding: 36px 5.4%;
  border-left: 3px solid var(--accent);
}
.example .eyebrow + h3 {
  font-size: clamp(20px, 2vw, 24px);
  line-height: 1.5;
  margin: 10px 0 16px;
}
</style>
