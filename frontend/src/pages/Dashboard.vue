<script setup lang="ts">
import DataColumn from '../components/DataColumn.vue';
import { ElTable, ElDatePicker } from 'element-plus';
import { computed, ref } from 'vue';
import {
  Plus,
  GitBranch,
  RefreshCw,
  BookMarked,
  Users,
  Bot,
  ListChecks,
  CircleCheck,
  ShieldAlert,
  MessagesSquare,
  Send,
  ChartColumn,
} from '@lucide/vue';
import { api, qs, time, label, useLoad, type Row } from '../api';
import { useStore } from '../store';
import State from '../components/State.vue';
import Badge from '../components/Badge.vue';
const s = useStore();
function day(d: Date, n: number) {
  const a = new Date(d);
  a.setDate(a.getDate() + n);
  return a;
}
const iso = (d: Date) =>
  [d.getFullYear(), String(d.getMonth() + 1).padStart(2, '0'), String(d.getDate()).padStart(2, '0')].join(
    '-',
  );
const start = ref(iso(day(new Date(), -6))),
  end = ref(iso(new Date())),
  current = ref(!!s.rid),
  metric = ref('runs');
const { data, error, loading, load } = useLoad(async () => {
  const from = new Date(start.value + 'T00:00:00'),
    to = day(new Date(end.value + 'T00:00:00'), 1);
  if (!(from < to)) throw new Error('请检查起止日期');
  const scope = { space_id: s.sid, repo_id: current.value ? s.rid : null };
  const get = (a: Date, b: Date) =>
    api('/dashboard' + qs({ ...scope, from: a.toISOString(), to: b.toISOString() }));
  const summary = await get(from, to);
  const recent =
    current.value && s.rid
      ? (await api(s.base + '/runs' + qs({ page_size: 6, from: from.toISOString(), to: to.toISOString() })))
          .items
      : [];
  const groups: Promise<Row>[] = [];
  if (summary.runs) {
    const days = Math.max(1, Math.round((+to - +from) / 86400000)),
      size = Math.ceil(days / 7);
    for (let n = 0; n < days; n += size) {
      const a = day(from, n),
        b = day(from, Math.min(n + size, days));
      groups.push(get(a, b).then((v) => ({ ...v, date: iso(a).slice(5), end: iso(day(b, -1)).slice(5) })));
    }
  }
  return { summary, recent, trend: await Promise.all(groups) };
});
const max = computed(() =>
  Math.max(1, ...(data.value?.trend || []).map((x) => Number(x[metric.value] ?? 0))),
);
const timings = [
  { key: 'queue_wait_ms', name: '队列等待', count: 'queue_samples', unit: '项评审' },
  { key: 'review_duration_ms', name: '评审耗时', count: 'review_samples', unit: '项评审' },
  { key: 'model_duration_ms', name: '模型调用耗时', count: 'model_calls', unit: '次调用' },
];
function duration(ms?: number | null) {
  if (ms == null) return '—';
  return ms < 1000 ? ms + ' 毫秒' : (ms / 1000).toLocaleString('zh-CN') + ' 秒';
}
const missingFees = computed(() => {
  const summary = data.value?.summary;
  return (summary?.model_calls ?? 0) - (summary?.priced_calls ?? 0);
});
const metricIcons = {
  runs: ListChecks,
  pass_rate: CircleCheck,
  blocked: ShieldAlert,
  pending_reviews: MessagesSquare,
  writeback_errors: Send,
};
const metrics = {
  runs: '评审总数',
  pass_rate: '通过率',
  blocked: '本地阻断快照',
  pending_reviews: '待复核',
  writeback_errors: '回写失败',
};
</script>
<template>
  <Teleport defer to="#actions">
    <el-button v-if="s.canConnect" type="primary" to="/connect" tag="router-link">
      <Plus />
      接入仓库
    </el-button>
  </Teleport>
  <div class="stack dashboard">
    <el-form class="row filters" @submit.prevent="load()">
      <el-select aria-label="统计范围" v-model="current" @change="load()">
        <el-option :value="false" label="空间内全部仓库" />
        <el-option :value="true" v-if="s.rid" :label="s.repo?.path" />
      </el-select>
      <el-button aria-label="刷新统计" title="刷新统计" native-type="submit"><RefreshCw /></el-button>
      <div class="row">
        <el-date-picker
          type="date"
          aria-label="开始日期"
          required
          v-model="start"
          @change="load()"
          :clearable="false"
          value-format="YYYY-MM-DD"
        />
        至
        <el-date-picker
          type="date"
          aria-label="结束日期"
          required
          v-model="end"
          @change="load()"
          :clearable="false"
          value-format="YYYY-MM-DD"
        />
      </div>
    </el-form>
    <State :loading="loading" :error="error" @retry="load()">
      <template v-if="data">
        <section class="stats" aria-label="评审统计">
          <el-card v-for="(name, key) in metrics" :key="key" class="panel" :data-metric="key" shadow="never">
            <component :is="metricIcons[key]" aria-hidden="true" />
            <p>{{ name }}</p>
            <strong>
              {{
                key === 'pass_rate' ? (data.summary.runs ? data.summary[key] + '%' : '—') : data.summary[key]
              }}
            </strong>
          </el-card>
        </section>
        <el-card class="panel stack guide" v-if="!s.repos.length" shadow="never">
          <h2>开始第一次评审</h2>
          <div class="grid">
            <div class="stack">
              <BookMarked />
              <h3>接入 Git 仓库</h3>
              <p>选择平台、检查权限并安装 Webhook。推送提交即可触发评审，支持 PR 的平台还可评审拉取请求。</p>
              <router-link v-if="s.canConnect" to="/connect">配置仓库 →</router-link>
              <p v-else>请联系管理员授予仓库访问权限。</p>
            </div>
            <div class="stack" v-if="s.personal">
              <Bot />
              <h3>选择评审模型</h3>
              <p>
                {{
                  s.company?.managed
                    ? '可购买个人套餐、按量付费或自带模型。个人仓库和账单独立管理。'
                    : '使用部署默认模型，或在资源管理中添加自己的模型，再为智能体选择版本。'
                }}
              </p>
              <router-link to="/resources">配置模型 →</router-link>
            </div>
            <div class="stack" v-else>
              <Users />
              <h3>分配成员权限</h3>
              <p>团队邀请和仓库授权分开管理。收到邀请后，请使用邮件中的链接加入。</p>
              <router-link to="/members">成员与角色 →</router-link>
            </div>
          </div>
        </el-card>
        <div class="trend-region">
          <el-card class="panel stack trends" shadow="never">
            <div class="bar">
              <h2><ChartColumn />评审与用量趋势</h2>
              <el-select v-model="metric" aria-label="趋势指标">
                <el-option value="runs" label="评审次数" />
                <el-option value="tokens" label="令牌用量" />
                <el-option
                  v-for="item in timings"
                  :key="item.key"
                  :value="item.key"
                  :label="item.name + '（毫秒） '"
                />
                <el-option value="duration_ms" label="末次评审耗时（毫秒）" />
              </el-select>
            </div>
            <div class="chart" v-if="data.trend.length">
              <div v-for="point in data.trend" :key="point.date" :title="point.date + ' 至 ' + point.end">
                <strong>{{ point[metric] ?? '—' }}</strong>
                <i :style="{ '--fraction': (point[metric] ?? 0) / max }" />
                <small>{{ point.date }}</small>
              </div>
            </div>
            <p v-else class="empty-trend">
              所选时段没有评审数据。{{
                s.repo ? '请检查钩子投递或调整日期。' : '接入仓库后，这里会展示实际用量。'
              }}
            </p>
            <div class="usage">
              <div v-for="item in timings" :key="item.key">
                <p>{{ item.name }}</p>
                <strong>{{ duration(data.summary[item.key]) }}</strong>
                <small>{{ data.summary[item.count] ?? 0 }} {{ item.unit }}</small>
              </div>
              <div v-if="!s.company || s.company.managed">
                <p>模型费用</p>
                <router-link v-if="s.manage" to="/company"
                  >{{ s.personal ? '查看个人账单' : '查看企业账单' }} →</router-link
                >
                <small v-else>请向团队管理员查询账单</small>
              </div>
              <div v-else>
                <p>模型费用</p>
                <strong v-if="!data.summary.model_costs?.length">未提供</strong>
                <strong v-for="cost in data.summary.model_costs" :key="cost.currency">
                  {{ cost.currency }} {{ cost.amount }}
                </strong>
                <small v-if="missingFees">{{ missingFees }} 次调用未提供费用</small>
                <small v-else-if="data.summary.priced_calls">
                  {{ data.summary.priced_calls }} 次调用已提供费用
                </small>
                <small v-else-if="!data.summary.unmetered_runs && data.summary.review_samples">
                  未调用模型
                </small>
              </div>
            </div>
            <p>各项均为累计值，评审耗时包含模型调用和重试。破折号表示没有记录。</p>
            <p v-if="data.summary.unmetered_runs">
              {{ data.summary.unmetered_runs }} 项评审缺少模型用量记录，未计入模型耗时和费用。
            </p>
            <div class="row muted">
              <span>令牌 {{ data.summary.tokens.toLocaleString() }}</span>
              ·
              <span>通过 {{ data.summary.passed }} 项</span>
            </div>
          </el-card>
        </div>
        <el-card class="panel recent" v-if="current && s.rid" shadow="never">
          <div class="bar">
            <h2 class="row">
              <GitBranch />
              最近评审
            </h2>
            <router-link to="/runs">全部记录 →</router-link>
          </div>
          <div class="scroll" v-if="data.recent.length">
            <el-table class="records" :data="data.recent" row-key="id">
              <DataColumn label="智能体" min-width="130" v-slot="{ row: r }">
                <router-link :to="'/runs/' + r.id">{{ r.agent_name }}</router-link>
              </DataColumn>

              <DataColumn label="阶段" min-width="74" v-slot="{ row: r }">
                {{ label(r.stage) }}
              </DataColumn>

              <DataColumn label="提交" min-width="99" v-slot="{ row: r }">
                <code>{{ r.sha?.slice(0, 8) }}</code>
              </DataColumn>

              <DataColumn label="执行" min-width="104" v-slot="{ row: r }">
                <Badge :value="r.status" />
              </DataColumn>

              <DataColumn label="结论" min-width="104" v-slot="{ row: r }">
                <Badge :value="r.decision" />
              </DataColumn>

              <DataColumn label="排队" min-width="70" v-slot="{ row: r }">
                {{ duration(r.usage?.queue_wait_ms) }}
              </DataColumn>

              <DataColumn label="评审耗时" min-width="92" v-slot="{ row: r }">
                {{
                  duration(
                    r.usage?.review_duration_ms === undefined ? r.duration_ms : r.usage.review_duration_ms,
                  )
                }}
              </DataColumn>

              <DataColumn label="模型耗时" min-width="92" v-slot="{ row: r }">
                {{ duration(r.usage?.model_duration_ms) }}
              </DataColumn>

              <DataColumn label="时间" min-width="155" v-slot="{ row: r }">
                {{ time(r.created_at) }}
              </DataColumn>
            </el-table>
          </div>
          <p v-else>
            暂无记录。
            <router-link to="/events">查看钩子与事件</router-link>
          </p>
        </el-card>
      </template>
    </State>
  </div>
</template>
<style scoped>
form > .el-select {
  max-width: min(85%, 400px);
}
form > button {
  order: 1;
}
@media (max-width: 630px) {
  form > button {
    order: 0;
  }
  form > .row {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto minmax(0, 1fr);
    width: 100%;
  }
  form :deep(.el-input__wrapper) {
    padding-inline: 5px;
  }
}

.filters {
  gap: 12px;
}
.filters button {
  padding-inline: 10px;
}
.stats {
  display: grid;
  grid-template-columns: repeat(5, minmax(0, 1fr));
  gap: 14px;
}
.stats .panel {
  --tint: var(--accent);
  position: relative;
  padding: 16px 18px;
  margin: 0;
}
.stats [data-metric='pass_rate'] {
  --tint: #0b927f;
}
.stats [data-metric='blocked'] {
  --tint: #e68b24;
}
.stats [data-metric='pending_reviews'] {
  --tint: #775bd3;
}
.stats [data-metric='writeback_errors'] {
  --tint: #dc5862;
}
.stats svg {
  position: absolute;
  right: 16px;
  top: 50%;
  transform: translateY(-50%);
  height: 40px;
  width: 40px;
  padding: 9px;
  background: color-mix(in srgb, var(--tint) 9%, white);
  color: var(--tint);
  border-radius: 10px;
}
.stats p {
  margin: 0 0 6px;
}
.stats strong {
  display: block;
  width: calc(100% - 42px);
  color: var(--ink);
  font-size: clamp(22px, 1.85vw, 28px);
  line-height: 1.35;
  font-variant-numeric: tabular-nums;
}
.guide .grid > div {
  padding: 20px;
  background: linear-gradient(110deg, #f1f6ff, #f9fbff);
  border-radius: 6px;
  gap: 7px;
}
.guide h3 {
  font-size: 16px;
}
.guide a {
  margin-top: auto;
}
.empty-trend {
  background: var(--canvas);
  text-align: center;
  padding: 22px 12px;
  margin: 0;
  border-radius: 5px;
}
@media (max-width: 1190px) {
  .stats {
    gap: 10px;
  }
  .stats .panel {
    padding: 14px;
  }
  .stats svg {
    width: 24px;
    height: 24px;
    padding: 4px;
    right: 10px;
    top: 23px;
    border-radius: 5px;
  }
  .stats strong {
    width: 100%;
  }
}
@media (max-width: 980px) {
  .stats .panel {
    padding: 12px 10px;
  }
  .stats svg {
    position: static;
    transform: none;
    float: right;
  }
}
@media (max-width: 760px) {
  .stats {
    grid-template-columns: repeat(6, minmax(0, 1fr));
  }
  .stats .panel {
    grid-column: span 2;
  }
  .stats .panel:nth-child(-n + 2) {
    grid-column: span 3;
  }
  .stats .panel:nth-child(n + 3) svg {
    display: none;
  }
  .stats p {
    font-size: 12px;
  }
  .filters {
    gap: 8px;
  }
}
@media (max-width: 380px) {
  .stats {
    gap: 6px;
  }
  .stats .panel {
    padding: 10px 5px;
  }
  .stats p {
    font-size: 11px;
  }
}
.usage {
  display: grid;
  grid-template-columns: repeat(4, minmax(0, 1fr));
  gap: 16px;
  padding-top: 14px;
  border-top: 1px solid var(--line);
}
@media (max-width: 1080px) {
  .usage {
    grid-template-columns: repeat(2, minmax(0, 1fr));
  }
}
.usage strong {
  display: block;
  padding: 4px 0;
  font-size: 18px;
  font-variant-numeric: tabular-nums;
  overflow-wrap: anywhere;
}
.grid svg {
  width: 23px;
  height: 23px;
  color: var(--accent);
}
.chart {
  display: flex;
  justify-content: space-around;
  --plot-height: 112px;
  --date-height: 17px;
  min-height: calc(var(--plot-height) + var(--date-height) + 41px);
  align-items: flex-end;
  background: repeating-linear-gradient(to top, var(--line) 0 1px, transparent 1px 33.1%) left bottom
    calc(var(--date-height) + 5px) / 100% var(--plot-height) no-repeat;
  overflow: auto;
}
.chart div {
  min-width: 38px;
  flex: 1;
  display: grid;
  place-items: center;
  gap: 5px;
  font-size: 12px;
}
.chart i {
  height: calc(var(--fraction) * var(--plot-height));
  background: linear-gradient(#4179fa, #8bb5ff);
  width: 38%;
  max-width: 50px;
  border-radius: 4px 4px 0 0;
}
.chart small {
  white-space: nowrap;
  line-height: var(--date-height);
  font-size: 11px;
}

@media (max-width: 360px) {
  .chart div {
    min-width: 35px;
  }
}

@media (min-width: 1600px) {
  .stats {
    gap: 1.1rem;
  }
  .stats .panel {
    padding: 1.25rem 1.5rem;
  }
  .stats strong {
    font-size: 2rem;
  }
  .stats svg {
    width: 3.1rem;
    height: 3.1rem;
    right: 1.5rem;
    padding: 0.7rem;
  }
  .usage strong {
    font-size: 1.28rem;
  }
  .chart {
    --plot-height: 10rem;
    --date-height: 1.4rem;
  }
  .chart div {
    font-size: 0.9rem;
  }
  .chart i {
    max-width: 4rem;
  }
  .chart small {
    font-size: 0.8rem;
  }
  .guide h3 {
    font-size: 1.14rem;
  }
  .guide .grid > div {
    padding: 1.5rem;
    gap: 0.65rem;
  }
  .guide .grid svg {
    width: 1.7rem;
    height: 1.7rem;
  }
  .dashboard:has(.guide) {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
  }
  .filters,
  .stats {
    grid-column: 1 / -1;
  }
  .guide .grid {
    flex: 1;
  }
  .empty-trend {
    padding: 1.6rem 1rem;
  }
  .trend-region {
    container-type: inline-size;
    display: grid;
    grid-template-columns: minmax(0, 1fr);
  }

  /* Let the chart respond to its own column, including the all-repositories view. */
  @container (min-width: 1100px) {
    .trends {
      display: grid;
      grid-template-columns: minmax(0, 3fr) minmax(0, 2fr);
      align-items: center;
      row-gap: 0.85rem;
    }
    .trends .bar {
      grid-column: 1 / -1;
    }
    .trends > p:not(.empty-trend) {
      grid-column: 1;
    }
    .trends .muted {
      grid-column: 2;
      grid-row: 3;
    }
    .usage {
      grid-template-columns: repeat(2, minmax(0, 1fr));
      border-top: none;
      border-left: 1px solid var(--line);
      padding: 0 0 0 2rem;
    }
  }
}
@media (min-width: 2120px) {
  .dashboard:has(.recent .scroll) {
    display: grid;
    grid-template-columns: minmax(0, 2fr) minmax(0, 3fr);
  }
  .chart {
    --plot-height: 12rem;
  }
  .recent .bar {
    min-height: 2.57rem;
  }
  .recent .scroll {
    margin-top: 1.2rem;
  }
  .recent :deep(td.el-table__cell) {
    padding-block: 1.25rem;
  }
}
</style>
