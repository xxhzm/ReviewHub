<script setup lang="ts">
import DataColumn from '../components/DataColumn.vue';
import { ElTable } from 'element-plus';
import { ref, computed } from 'vue';
import { useRoute } from 'vue-router';
import { api, format, label, time, useAction, gitLink, type Row } from '../api';
import { useStore } from '../store';
import Listing from '../components/Listing.vue';
import Badge from '../components/Badge.vue';
import Protection from '../components/Protection.vue';
const s = useStore(),
  path = useRoute().path;
const runs = path === '/runs',
  writes = path === '/writebacks',
  manual = path === '/manual',
  exceptions = path === '/exceptions';
const localOnly = s.profile?.remote_status === false;
const url = s.base + (manual ? '/manual-reviews' : path);
const statuses = runs
  ? ['PENDING', 'DONE', 'SKIPPED', 'SUPERSEDED']
  : writes
    ? localOnly
      ? ['LOCAL_ONLY', 'SUPERSEDED']
      : ['PENDING', 'SENT', 'ERROR', 'SUPERSEDED']
    : manual
      ? ['PENDING', 'APPROVED', 'REJECTED', 'EXPIRED']
      : ['PENDING', 'APPROVED', 'REJECTED', 'WITHDRAWN', 'REVOKED', 'EXPIRED', 'USED'];
const hints: Record<string, string> = {
  '/runs': !s.profile?.pull_requests
    ? '推送提交后，这里将显示自动评审。'
    : '推送提交或更新 PR 后，这里将显示自动评审。',
  '/writebacks': localOnly
    ? '暂无本地报告。请先确认推送是否已触发评审。'
    : '暂无回写记录。请先确认评审是否已触发。',
  '/manual': '暂无人工复核事项。需要人工判断的结果会出现在这里。',
  '/exceptions': '暂无申请。团队仓库的 PR 作者可从被阻断的评审详情中申请例外。',
};
const selected = ref<Row>(),
  opinion = ref(''),
  list = ref<InstanceType<typeof Listing>>(),
  { busy, act } = useAction();
const actions = computed(() => {
  const a = selected.value,
    uid = s.user!.id;
  if (!a || s.repo?.status !== 'active' || (a.expires_at && Date.parse(a.expires_at) <= Date.now()))
    return [];
  if (exceptions && a.applicant_id === uid)
    return a.status === 'PENDING' && s.can('request') ? ['withdraw'] : [];
  if (!s.can('approve') || ((!manual || a.approvers?.length) && !a.approvers?.includes(uid))) return [];
  return a.status === 'PENDING'
    ? ['approve', 'reject']
    : exceptions && a.status === 'APPROVED'
      ? ['revoke']
      : [];
});
const labels: Record<string, string> = {
  approve: '批准',
  reject: '拒绝',
  withdraw: '撤回',
  revoke: '撤销批准',
};
function decide(action: string) {
  const row = selected.value!,
    comment = opinion.value.trim();
  const body = manual
    ? { decision: action, version: row.version, opinion: comment }
    : { version: row.version, opinion: comment, head: row.head };
  act(
    async () => {
      await api(
        manual ? '/manual-reviews/' + row.id + '/decide' : '/exceptions/' + row.id + '/' + action,
        'POST',
        body,
      );
      selected.value = undefined;
      list.value?.reload();
    },
    '处理完成',
    '确认' + labels[action] + '该' + (manual ? '复核事项' : '例外申请') + '？操作会记录到审计日志。',
  );
}
function retry(row: Row) {
  act(
    async () => {
      await api('/writebacks/' + row.id + '/retry', 'POST', {});
      list.value?.reload();
    },
    '已安排重试',
    '确认重新投递该评论或检查？',
  );
}
</script>
<template>
  <div class="stack">
    <el-alert class="notice" v-if="localOnly && (writes || runs)" :closable="false" show-icon type="info">
      仅本地报告，结果保存在 ReviewHub，不向 Git 平台投递评论或检查。
    </el-alert>
    <Protection v-if="exceptions" />
    <el-collapse v-if="exceptions" class="disclosure panel"
      ><el-collapse-item name="details"
        ><template #title>如何在 PR 中申请或审批</template>
        <p>
          在已启用例外并完成 Git 绑定的团队仓库中，每条新增评论只写一个动作。申请人必须是当前 PR
          作者。指定审批人可以批准、拒绝或撤销，申请人可以撤回。
        </p>
        <pre>
/reviewhub request
原因：填写本次申请的原因
补救计划：填写责任人和完成时间</pre>
        <p>批准和拒绝时请使用机器人回复的申请编号和当前 SHA，并附上处理意见。</p>
      </el-collapse-item></el-collapse
    >
    <el-alert
      class="notice"
      v-if="!s.can('approve') && (manual || exceptions)"
      :closable="false"
      show-icon
      type="info"
    >
      当前角色没有审批权限。审批还需符合策略指定的负责人范围。
    </el-alert>
    <Listing
      ref="list"
      :path="url"
      :search="
        runs
          ? s.profile?.pull_requests
            ? '搜索 SHA、PR 或智能体'
            : '搜索 SHA 或智能体'
          : writes
            ? localOnly
              ? '搜索目标'
              : '搜索目标或远端编号'
            : '搜索编号、版本或内容'
      "
      :statuses="statuses"
      sort
      poll
      :hint="hints[path]"
    >
      <template #default="{ items }">
        <el-table class="records" v-if="runs" :data="items" row-key="id">
          <DataColumn label="智能体 / 版本" min-width="160" v-slot="{ row: r }">
            <router-link :to="'/runs/' + r.id">{{ r.agent_name }} · v{{ r.agent_version }}</router-link>
            <p>{{ r.current ? '当前快照' : '历史快照' }}</p>
          </DataColumn>

          <DataColumn label="阶段 / 模式" min-width="120" v-slot="{ row: r }">
            {{ label(r.stage) }} · {{ label(r.mode) }}
          </DataColumn>

          <DataColumn
            :label="s.profile?.pull_requests ? 'PR / 提交' : '提交'"
            min-width="130"
            v-slot="{ row: r }"
          >
            <a v-if="gitLink(r, s.repo)" :href="gitLink(r, s.repo)" target="_blank" rel="noopener noreferrer">
              {{ r.number ? '#' + r.number : 'Git' }} ↗ </a
            ><span v-else-if="r.number">#{{ r.number }}</span
            ><code>{{ r.sha?.slice(0, 9) }}</code>
          </DataColumn>

          <DataColumn label="执行状态" min-width="110" v-slot="{ row: r }">
            <Badge :value="r.status" />
          </DataColumn>

          <DataColumn label="原始结论" min-width="105" v-slot="{ row: r }">
            <Badge :value="r.decision" />
          </DataColumn>

          <DataColumn label="时间" min-width="158" v-slot="{ row: r }">
            {{ time(r.created_at) }}
          </DataColumn>
        </el-table>
        <el-table class="records" v-else-if="writes" :data="items" row-key="id">
          <DataColumn :label="localOnly ? '报告目标' : '回写目标'" min-width="130" v-slot="{ row: w }">
            <div class="wrap">
              <code>{{ w.target }}</code>
            </div>
          </DataColumn>

          <DataColumn :label="localOnly ? '报告版本' : '用途 / 版本'" min-width="130" v-slot="{ row: w }">
            <template v-if="!localOnly && w.status !== 'LOCAL_ONLY'">
              {{ w.purpose === 'pending' ? '等待检查' : label(w.purpose) }} ·
            </template>
            v{{ w.version }}
          </DataColumn>

          <DataColumn v-if="!localOnly" label="远端编号" min-width="130" v-slot="{ row: w }">
            {{ w.status === 'LOCAL_ONLY' ? '—' : w.remote_id || '—' }}
          </DataColumn>

          <DataColumn :label="localOnly ? '记录状态' : '投递状态'" min-width="130" v-slot="{ row: w }">
            <div class="wrap">
              <Badge :value="localOnly && w.status === 'SENT' ? 'LOCAL_ONLY' : w.status" />
              <p>{{ w.last_error }}</p>
            </div>
          </DataColumn>

          <DataColumn v-if="!localOnly" label="尝试记录" min-width="130" v-slot="{ row: w }">
            <div class="wrap">
              <el-collapse v-if="w.status !== 'LOCAL_ONLY'" class="disclosure"
                ><el-collapse-item name="details"
                  ><template #title>{{ w.attempts?.length || 0 }} 次</template>
                  <pre>{{ format(w.attempts) }}</pre>
                  <code>{{ w.marker }}</code>
                </el-collapse-item></el-collapse
              >
            </div>
          </DataColumn>

          <DataColumn label="更新时间" min-width="162" v-slot="{ row: w }">
            {{ time(w.updated_at || w.created_at) }}
          </DataColumn>

          <DataColumn v-if="!localOnly" label="操作" min-width="148" v-slot="{ row: w }">
            <el-button
              v-if="w.status === 'ERROR' && s.can('manage')"
              class="link"
              :disabled="busy"
              @click="retry(w)"
              link
              type="primary"
            >
              重试回写 </el-button
            ><span v-else>—</span>
          </DataColumn>
        </el-table>
        <el-table class="records" v-else :data="items" row-key="id">
          <DataColumn
            :label="s.profile?.pull_requests ? 'PR / 版本' : '提交'"
            min-width="130"
            v-slot="{ row: r }"
          >
            {{ manual ? '' : 'EX-' + r.code + ' · ' }}{{ r.number ? '#' + r.number : '提交' }}
            <div class="mono">{{ r.head?.slice(0, 9) }}</div>
          </DataColumn>

          <DataColumn :label="manual ? '评审摘要' : '申请原因'" min-width="130" v-slot="{ row: r }">
            <div class="wrap">{{ r.summary || r.reason }}</div>
          </DataColumn>

          <DataColumn label="状态" min-width="110" v-slot="{ row: r }">
            <Badge :value="r.status" />
          </DataColumn>

          <DataColumn :label="manual ? '复核人' : '申请人'" min-width="130" v-slot="{ row: r }">
            <div :title="r.reviewer_id || r.applicant_id">
              {{ (r.reviewer_id || r.applicant_id)?.slice(0, 8) || '未处理' }}
            </div>
          </DataColumn>

          <DataColumn :label="manual ? '创建时间' : '失效时间'" min-width="130" v-slot="{ row: r }">
            {{ time(r.expires_at || r.created_at) }}
          </DataColumn>

          <DataColumn label="操作" min-width="148" v-slot="{ row: r }">
            <el-button
              class="link"
              @click="
                selected = r;
                opinion = '';
              "
              link
              type="primary"
            >
              查看与处理
            </el-button>
          </DataColumn>
        </el-table>
      </template>
    </Listing>
    <el-dialog
      :model-value="!!selected"
      @close="selected = undefined"
      :title="manual ? '人工复核' : '例外申请 EX-' + selected?.code"
    >
      <div class="stack" v-if="selected">
        <dl>
          <dt>状态</dt>
          <dd><Badge :value="selected.status" /></dd>
          <dt>源提交</dt>
          <dd class="mono">{{ selected.head }}</dd>
          <dt>指定审批人</dt>
          <dd>{{ selected.approvers?.join('、') || '有审批权限的成员' }}</dd>
          <template v-if="manual">
            <dt>原始结论</dt>
            <dd>{{ label(selected.decision) }} · {{ selected.summary }}</dd>
            <dt>证据</dt>
            <dd>
              <pre>{{ format(selected.evidence) }}</pre>
            </dd>
            <dt>报告</dt>
            <dd><router-link :to="'/runs/' + selected.run_id">查看评审详情</router-link></dd>
          </template>
          <template v-else>
            <dt>目标提交</dt>
            <dd class="mono">{{ selected.base }}</dd>
            <dt>申请人</dt>
            <dd>{{ selected.applicant_id }}</dd>
            <dt>原因</dt>
            <dd>{{ selected.reason }}</dd>
            <dt>补救计划</dt>
            <dd>{{ selected.plan }}</dd>
            <dt>失败项</dt>
            <dd>
              <div v-for="id in selected.failures" :key="id">
                <router-link :to="'/runs/' + id">{{ id }}</router-link>
              </div>
            </dd>
            <dt>失效时间</dt>
            <dd>{{ time(selected.expires_at) }}</dd>
          </template>
          <dt>处理人</dt>
          <dd>{{ selected.approver_id || selected.reviewer_id || '—' }}</dd>
          <dt>处理意见</dt>
          <dd>{{ selected.opinion || '—' }}</dd>
        </dl>
        <div v-for="e in selected.events" :key="e.id">
          <Badge :value="e.status" />
          {{ time(e.created_at) }} · {{ e.actor_id || '系统' }} {{ e.opinion }}
          {{ e.comment_id ? '评论 #' + e.comment_id : '' }}
        </div>
        <template v-if="actions.length">
          <label v-if="actions.includes('approve')">
            处理意见
            <el-input v-model="opinion" required type="textarea" :rows="3" />
          </label>
          <div class="row">
            <el-button
              v-for="a in actions"
              :key="a"
              :type="a === 'approve' ? 'primary' : 'danger'"
              :disabled="busy || (['approve', 'reject'].includes(a) && !opinion.trim())"
              @click="decide(a)"
            >
              {{ labels[a] }}
            </el-button>
          </div>
        </template>
        <p v-else>当前状态或权限不允许处理。审批人须满足仓库策略，不能审批自己的例外。</p>
      </div>
    </el-dialog>
  </div>
</template>
