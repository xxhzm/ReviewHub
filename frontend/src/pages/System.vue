<script setup lang="ts">
import DataColumn from '../components/DataColumn.vue';
import { ElTable } from 'element-plus';
import {
  Activity,
  Database,
  Layers,
  DatabaseBackup,
  RefreshCw,
  Server,
  ShieldCheck,
  ListChecks,
  CircleCheck,
  ChevronRight,
  Info,
} from '@lucide/vue';
import { computed, ref } from 'vue';
import { api, useLoad, useAction, type Row } from '../api';
import State from '../components/State.vue';
import QuickSettings from '../components/QuickSettings.vue';
const mode = ref(''),
  retentionDays = ref<number | ''>(''),
  { act, busy } = useAction();
const { data, error, loading, load } = useLoad(async () => {
  const [settings, metrics, health] = await Promise.all([
    api('/system/settings'),
    api('/metrics'),
    fetch('/health/ready', { cache: 'no-store' }).then((r) => r.json() as Promise<Row>),
  ]);
  mode.value = settings.registration_mode;
  retentionDays.value = settings.identity_retention_days;
  return {
    settings,
    metrics,
    updated: new Date().toLocaleTimeString('zh-CN', { hour12: false }),
    services: [
      { label: '服务就绪', icon: Activity, ok: health.ready, failure: '未就绪', tone: 'green' },
      { label: 'PostgreSQL', icon: Database, ok: health.postgres, tone: 'blue' },
      { label: 'Redis', icon: Layers, ok: health.redis, tone: 'orange' },
      {
        label: '数据库迁移',
        icon: DatabaseBackup,
        ok: health.migrations,
        success: '已完成',
        failure: '待检查',
        tone: 'violet',
      },
    ],
    runtime: [
      { label: '邮件发送', value: settings.smtp_configured ? '已配置' : '未配置' },
      { label: '执行并发', value: settings.worker_concurrency },
      { label: '任务超时', value: settings.task_timeout_seconds + ' 秒' },
      { label: '数据库容量', value: (metrics.postgres_bytes / 1048576).toFixed(1) + ' MiB' },
      { label: '空闲连接 / 总连接', value: metrics.pool_idle + ' / ' + metrics.pool_size },
    ],
    pending: metrics.queue.reduce((total: number, task: Row) => total + task.count, 0),
  };
});
const showQueue = ref(false);
const streams = { events: '事件', reviews: '评审', writebacks: '回写', dead: '死信' };
const validDays = computed(() => {
  const days = retentionDays.value;
  return typeof days === 'number' && Number.isInteger(days) && days >= 1 && days <= 365;
});
const changed = computed(
  () =>
    mode.value !== data.value?.settings.registration_mode ||
    retentionDays.value !== data.value?.settings.identity_retention_days,
);
function save() {
  const settings = data.value?.settings;
  if (!settings || !validDays.value || !changed.value) return;
  const changes: Row = { version: settings.version };
  const summary: string[] = [];
  if (mode.value !== settings.registration_mode) {
    changes.registration_mode = mode.value;
    summary.push('全站注册策略改为' + (mode.value === 'invite' ? '仅限邀请' : '开放注册'));
  }
  if (retentionDays.value !== settings.identity_retention_days) {
    changes.identity_retention_days = retentionDays.value;
    summary.push(`过期临时身份数据的保留期改为 ${retentionDays.value} 天`);
  }
  const warning =
    Number(retentionDays.value) < settings.identity_retention_days
      ? '缩短保留期后，超期数据将从下一轮清理开始分批删除，无法撤销。'
      : '';
  act(
    async () => {
      await api('/system/settings', 'PUT', changes);
      await load();
    },
    '系统设置已更新',
    `确认将${summary.join('，')}？${warning}`,
  );
}
</script>
<template>
  <Teleport defer to="#actions">
    <small class="updated" v-if="data">更新于 {{ data.updated }}</small>
    <el-button :disabled="busy || loading" @click="load()"><RefreshCw />刷新状态</el-button>
  </Teleport>
  <State :error="error" :loading="loading" @retry="load()">
    <div class="system" v-if="data">
      <el-card class="panel health" shadow="never" aria-label="服务健康状态">
        <div
          v-for="service in data.services"
          :key="service.label"
          class="service"
          :class="{ down: !service.ok }"
        >
          <span class="symbol" :class="service.tone"><component :is="service.icon" /></span>
          <div>
            <small>{{ service.label }}</small>
            <strong>{{ service.ok ? service.success || '正常' : service.failure || '异常' }}</strong>
          </div>
        </div>
      </el-card>
      <div class="sections">
        <el-card class="panel settings" shadow="never">
          <h2><ShieldCheck />注册与数据保留</h2>
          <el-form @submit.prevent="save" novalidate>
            <div class="option">
              <div>
                <h3>注册策略</h3>
                <p>{{ mode === 'invite' ? '仅允许收到邀请的用户注册。' : '允许新用户自行注册账号。' }}</p>
              </div>
              <el-select v-model="mode" :disabled="busy" aria-label="注册策略">
                <el-option value="invite" label="仅限邀请" />
                <el-option value="open" label="开放注册" />
              </el-select>
            </div>
            <div class="option">
              <div>
                <h3>临时身份数据保留期</h3>
                <p>从过期时起保留 1 至 365 天。</p>
              </div>
              <el-input
                v-model.number="retentionDays"
                type="number"
                min="1"
                max="365"
                step="1"
                required
                :disabled="busy"
                :aria-invalid="!validDays"
                aria-label="临时身份数据过期后保留天数"
                aria-describedby="retention-scope"
              >
                <template #suffix>天</template>
              </el-input>
            </div>
            <p v-if="!validDays" role="alert" class="danger">请输入 1 到 365 之间的整数。</p>
            <p id="retention-scope">
              <Info />每分钟分批清理超期的邮箱验证码、登录会话和 OAuth
              临时授权，不延长有效期。用户、绑定关系、仓库事件、报告、审批和审计记录均保留。
            </p>
            <div class="save">
              <el-button :disabled="busy || !changed || !validDays" native-type="submit" type="primary"
                >保存系统设置</el-button
              >
            </div>
          </el-form>
        </el-card>
        <QuickSettings :invite-only="data.settings.registration_mode === 'invite'" />
        <el-card class="panel environment" shadow="never">
          <div class="bar">
            <h2><Server />运行环境</h2>
            <el-tag effect="light" type="info">部署环境 · {{ data.settings.profile }}</el-tag>
          </div>
          <dl class="runtime">
            <template v-for="row in data.runtime" :key="row.label">
              <dt>{{ row.label }}</dt>
              <dd>{{ row.value }}</dd>
            </template>
          </dl>
          <p>执行并发与任务超时由部署环境配置。</p>
        </el-card>
        <el-card class="panel tasks" shadow="never">
          <div class="bar">
            <h2><ListChecks />任务队列</h2>
            <el-button v-if="data.pending" type="primary" link @click="showQueue = true"
              >未完成任务 {{ data.pending }} 项<ChevronRight
            /></el-button>
            <span class="idle" v-else><CircleCheck />暂无未完成任务</span>
          </div>
          <h3>Redis 流长度</h3>
          <div class="streams" v-if="data.metrics.streams">
            <div v-for="(label, key) in streams" :key="key">
              <span
                >{{ label }} <small>{{ key }}</small></span
              >
              <strong>{{ data.metrics.streams[key] ?? '—' }}</strong>
            </div>
          </div>
          <p v-else>暂时无法获取流长度，请刷新状态重试。</p>
        </el-card>
      </div>
      <el-dialog v-model="showQueue" title="未完成任务" width="720px">
        <el-table class="records" :data="data.metrics.queue">
          <DataColumn label="类型" min-width="125" v-slot="{ row: q }">{{ q.kind }}</DataColumn>
          <DataColumn label="状态" min-width="110" v-slot="{ row: q }">{{ q.status }}</DataColumn>
          <DataColumn label="数量" min-width="100" v-slot="{ row: q }">{{ q.count }}</DataColumn>
          <DataColumn label="最早任务年龄" min-width="130" v-slot="{ row: q }"
            >{{ q.oldest_seconds }} 秒</DataColumn
          >
        </el-table>
      </el-dialog>
    </div>
  </State>
</template>
<style scoped>
.system {
  --gap: 18px;
  --pad: clamp(20px, 1.6vw, 28px);
  container-type: inline-size;
  font-variant-numeric: tabular-nums;
}
.updated {
  margin-right: 6px;
}
.system .panel {
  margin: 0;
  padding: var(--pad);
}
.system h2 {
  font-size: 16px;
}
.system h2 svg {
  width: 19px;
  height: 19px;
}
.system .health {
  display: grid;
  grid-template-columns: repeat(4, minmax(0, 1fr));
  padding: 22px 0;
}
.service {
  display: flex;
  gap: 14px;
  align-items: center;
  padding-left: clamp(20px, 3cqw, 52px);
}
.service + .service {
  border-left: 1px solid var(--line);
}
.symbol {
  display: grid;
  place-items: center;
  width: 44px;
  height: 44px;
  border-radius: 12px;
  flex: none;
}
.symbol svg {
  width: 23px;
  height: 23px;
}
.green {
  color: #009873;
  background: #e2f8f1;
}
.blue {
  color: var(--accent);
  background: var(--pale);
}
.orange {
  color: #e86c27;
  background: #fff0e5;
}
.violet {
  color: #7952da;
  background: #f1ecff;
}
.service strong {
  display: flex;
  align-items: center;
  gap: 8px;
  margin-top: 2px;
  color: var(--ink);
  font-size: 17px;
  font-weight: 600;
}
.service strong::before {
  content: '';
  width: 7px;
  height: 7px;
  border-radius: 50%;
  background: var(--el-color-success);
}
.down strong,
.down .symbol {
  color: var(--el-color-danger);
}
.down .symbol {
  background: #ffedec;
}
.down strong::before {
  background: currentColor;
}
.sections {
  display: grid;
  grid-template-columns: minmax(0, 1.45fr) minmax(345px, 1fr);
  grid-template-areas: 'settings env' 'login tasks';
  gap: var(--gap);
  margin-top: var(--gap);
}
.settings {
  grid-area: settings;
}
.environment {
  grid-area: env;
}
.tasks {
  grid-area: tasks;
}
.quick-settings {
  grid-area: login;
}
.option {
  display: grid;
  grid-template-columns: 1fr min(36%, 240px);
  gap: 12px;
  align-items: center;
  padding: 16px 0;
}
.option + .option {
  border-top: 1px solid var(--line);
}
.option h3 {
  font-size: 14px;
  font-weight: 500;
}
.option p {
  margin: 2px 0 0;
}
#retention-scope {
  display: flex;
  gap: 8px;
  padding: 11px 14px;
  border-radius: 6px;
  background: #f5f8fd;
  color: #546887;
  margin: 0;
}
#retention-scope svg {
  margin-top: 2px;
  color: #6786b7;
}
.save {
  display: flex;
  justify-content: flex-end;
  margin-top: 18px;
}
.runtime {
  display: grid;
  flex: 1;
  grid-template-columns: 1fr auto;
  margin: 10px 0 0;
  align-items: center;
  gap: 0;
}
.runtime dt,
.runtime dd {
  display: flex;
  align-items: center;
  height: 100%;
  padding: 9px 0;
  border-bottom: 1px solid #eef2f8;
  font-size: 14px;
}
.runtime dt {
  color: var(--sub);
}
.runtime dd {
  color: var(--ink);
  font-weight: 500;
  justify-content: flex-end;
  margin: 0;
}
.environment p {
  margin: 16px 0 0;
}
.idle {
  display: flex;
  gap: 6px;
  align-items: center;
  color: #08795f;
  font-size: 13px;
}
.tasks h3 {
  font-size: 13px;
  font-weight: 400;
  color: var(--sub);
  margin: 18px 0 10px;
}
.streams {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: 10px;
  flex: 1;
}
.streams > div {
  background: #f5f8fd;
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 10px 14px;
  gap: 6px;
  border-radius: 6px;
}
.streams small {
  margin-left: 4px;
  font-size: 12px;
}
.streams strong {
  color: var(--ink);
  font-size: 17px;
  font-weight: 600;
}
@container (min-width: 1500px) {
  .settings .el-form {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    column-gap: 28px;
    flex: 1;
    align-content: space-between;
  }
  .option {
    grid-template-columns: 1fr;
    gap: 12px;
    padding: 20px 0;
    border: none;
  }
  .option + .option {
    border: none;
  }
  .settings form > :is(p, .save) {
    grid-column: 1 / -1;
  }
}
@container (max-width: 920px) {
  .sections {
    grid-template-columns: 1fr 1fr;
    grid-template-areas: 'settings settings' 'login login' 'env tasks';
  }
  .streams > div {
    flex-wrap: wrap;
    padding: 8px 10px;
  }
  .streams small {
    display: block;
    margin: 0;
  }
  .service {
    padding-left: 16px;
    gap: 10px;
  }
  .symbol {
    width: 36px;
    height: 36px;
    border-radius: 10px;
  }
  .symbol svg {
    width: 20px;
    height: 20px;
  }
}
@container (max-width: 690px) {
  .sections {
    grid-template-columns: minmax(0, 1fr);
    grid-template-areas: 'settings' 'login' 'env' 'tasks';
  }
  .system .health {
    grid-template-columns: repeat(2, minmax(0, 1fr));
    row-gap: 16px;
    padding: 16px 0;
  }
  .service:nth-child(odd) {
    border-left: none;
  }
  .service strong {
    font-size: 15px;
    margin-top: 0;
  }
  .service small {
    font-size: 12px;
  }
}
@container (max-width: 480px) {
  .system .panel {
    padding: 16px;
  }
  .system .health {
    padding-inline: 0;
  }
  .option {
    grid-template-columns: minmax(0, 1fr);
    gap: 8px;
    padding: 13px 0;
  }
  .save .el-button {
    width: 100%;
  }
  #retention-scope {
    font-size: 12px;
    padding: 10px;
  }
}
@container (max-width: 335px) {
  .symbol {
    display: none;
  }
}
@media (max-width: 560px) {
  .updated {
    display: none;
  }
  .system {
    --gap: 12px;
  }
}
</style>
