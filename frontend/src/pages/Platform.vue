<script setup lang="ts">
import DataColumn from '../components/DataColumn.vue';
import { ElTable } from 'element-plus';
import {
  Users,
  Building2,
  BookMarked,
  Activity,
  RefreshCw,
  ChevronRight,
  Bot,
  Layers,
  Wallet,
  Settings2,
  Cloud,
  ClipboardList,
} from '@lucide/vue';
import { api, useLoad, type Row } from '../api';
import State from '../components/State.vue';

interface Totals {
  accounts: number;
  teams: number;
  companies: number;
  applications: number;
  repositories: number;
  reviews_24h: number;
  models: number;
  plans: number;
  personal_plans: number;
  saas: boolean;
}
const { data, error, loading, load } = useLoad(async () => {
  const [totals, metrics, health, orders] = await Promise.all([
    api<Totals>('/system/overview'),
    api('/metrics'),
    fetch('/health/ready', { cache: 'no-store' }).then((r) => r.json() as Promise<Row>),
    api<{ total: number }>('/system/orders?status=review&page_size=1'),
  ]);
  return {
    updated: new Date().toLocaleTimeString('zh-CN', { hour12: false }),
    stats: [
      { name: '有效账号', value: totals.accounts, icon: Users },
      { name: '团队空间', value: totals.teams, icon: Building2 },
      { name: '已接入仓库', value: totals.repositories, icon: BookMarked },
      { name: '近 24 小时评审任务', value: totals.reviews_24h, icon: Activity },
    ],
    services: [
      { name: '服务就绪', ok: health.ready },
      { name: 'PostgreSQL', ok: health.postgres },
      { name: 'Redis', ok: health.redis },
      { name: '数据库迁移', ok: health.migrations },
    ],
    metrics,
    entries: [
      {
        name: '企业审核',
        value: totals.applications + ' 家待审核',
        icon: ClipboardList,
        to: '/system/companies',
      },
      { name: '订单管理', value: orders.total + ' 笔待核对', icon: Wallet, to: '/system/orders' },
      { name: 'SaaS 管理', value: totals.saas ? '已启用' : '未启用', icon: Cloud, to: '/system/saas' },
      {
        name: '套餐管理',
        value: '已上架 · 个人 ' + totals.personal_plans + ' / 企业 ' + (totals.plans - totals.personal_plans),
        icon: Layers,
        to: '/system/plans',
      },
      { name: '平台模型', value: totals.models + ' 个已启用', icon: Bot, to: '/system/models' },
      { name: '系统运维', value: '注册与登录设置', icon: Settings2, to: '/system' },
    ],
    companies: totals.companies,
  };
}, 60000);
</script>
<template>
  <Teleport defer to="#actions"
    ><el-button :disabled="loading" @click="load()"><RefreshCw />刷新概览</el-button></Teleport
  >
  <State :loading="loading" :error="error" @retry="load()">
    <div class="overview stack" v-if="data">
      <div class="bar">
        <span>全平台统计 · 已入驻企业 {{ data.companies }} 家</span><small>更新于 {{ data.updated }}</small>
      </div>
      <div class="totals">
        <el-card v-for="stat in data.stats" :key="stat.name" class="panel" shadow="never">
          <span>{{ stat.name }}</span><strong>{{ stat.value.toLocaleString('zh-CN') }}</strong
          ><component :is="stat.icon" />
        </el-card>
      </div>
      <div class="columns">
        <el-card class="panel" shadow="never">
          <h2>平台业务</h2>
          <div class="entries">
            <router-link v-for="entry in data.entries" :key="entry.to" :to="entry.to">
              <component :is="entry.icon" /><span
                >{{ entry.name }}<small>{{ entry.value }}</small></span
              ><ChevronRight />
            </router-link>
          </div>
        </el-card>
        <el-card class="panel" shadow="never">
          <div class="bar">
            <h2>运行状态</h2>
            <router-link to="/system">查看运维详情</router-link>
          </div>
          <div class="service" v-for="item in data.services" :key="item.name">
            {{ item.name }}<span :class="{ down: !item.ok }">{{ item.ok ? '正常' : '异常' }}</span>
          </div>
          <p>
            数据库 {{ (data.metrics.postgres_bytes / 1048576).toFixed(1) }} MiB · 空闲连接
            {{ data.metrics.pool_idle }} / {{ data.metrics.pool_size }}
          </p>
        </el-card>
      </div>
      <el-card class="panel" shadow="never">
        <h2>未完成任务</h2>
        <div class="scroll" v-if="data.metrics.queue.length">
          <el-table class="records" :data="data.metrics.queue">
            <DataColumn label="队列" min-width="135" v-slot="{ row: q }">
              {{ q.kind }}
            </DataColumn>

            <DataColumn label="状态" min-width="110" v-slot="{ row: q }">
              {{ q.status }}
            </DataColumn>

            <DataColumn label="任务数" min-width="130" v-slot="{ row: q }">
              {{ q.count }}
            </DataColumn>

            <DataColumn label="最长等待" min-width="130" v-slot="{ row: q }">
              {{ q.oldest_seconds }} 秒
            </DataColumn>
          </el-table>
        </div>
        <p v-else class="clear">当前无未完成任务</p>
      </el-card>
    </div>
  </State>
</template>
<style scoped>
.overview {
  max-width: 1800px;
  margin: auto;
}
.overview .panel {
  margin: 0;
}
.totals,
.columns,
.entries {
  display: grid;
  gap: 16px;
  grid-template-columns: repeat(4, minmax(0, 1fr));
}
.totals .panel {
  position: relative;
  font-size: 13px;
  color: var(--sub);
}
.totals strong {
  display: block;
  margin-top: 5px;
  font-size: 27px;
  color: var(--ink);
  line-height: 1.25;
}
.totals svg {
  position: absolute;
  right: 18px;
  top: calc(50% - 21px);
  width: 42px;
  height: 42px;
  padding: 10px;
  border-radius: 10px;
  background: var(--pale);
  color: var(--accent);
}
.totals .panel:nth-child(2) svg {
  color: #119783;
  background: #e5f7f4;
}
.totals .panel:nth-child(3) svg {
  color: #7752cf;
  background: #f2edff;
}
.totals .panel:nth-child(4) svg {
  color: #c97c18;
  background: #fff4df;
}
.columns {
  grid-template-columns: minmax(0, 1.55fr) minmax(0, 1fr);
}
.entries {
  margin-top: 18px;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: 12px;
}
.entries a {
  display: flex;
  align-items: center;
  gap: 12px;
  padding: 13px 16px;
  border: 1px solid var(--line);
  border-radius: 7px;
  font-weight: 600;
  color: var(--ink);
}
.entries a:hover {
  background: var(--canvas);
  text-decoration: none;
  border-color: #bfd1ff;
}
.entries svg {
  color: var(--accent);
  width: 21px;
  height: 21px;
}
.entries svg:last-child {
  margin-left: auto;
  color: var(--sub);
  width: 16px;
}
.entries small {
  display: block;
  font-weight: 400;
  margin-top: 3px;
}
.service {
  display: flex;
  justify-content: space-between;
  border-bottom: 1px solid var(--line);
  padding-block: 13px;
}
.service span {
  color: #087459;
}
.service span.down {
  color: #bc4237;
}
.service span:before {
  content: '';
  display: inline-block;
  width: 7px;
  height: 7px;
  border-radius: 50%;
  background: currentColor;
  margin-right: 7px;
}
.panel p,
.scroll {
  margin-top: 16px;
}
.clear {
  text-align: center;
  padding: 18px;
}
@media (min-width: 1800px) {
  .entries {
    grid-template-columns: repeat(3, 1fr);
  }
  .entries a {
    padding: 28px 20px;
  }
}
@media (max-width: 1180px) {
  .columns {
    grid-template-columns: 100%;
  }
  .totals svg {
    width: 29px;
    height: 29px;
    padding: 5px;
    top: auto;
    bottom: 18px;
    right: 14px;
  }
}
@media (max-width: 760px) {
  .totals {
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 10px;
  }
  .totals strong {
    font-size: 22px;
  }
  .entries a {
    padding: 12px;
    gap: 8px;
  }
  .entries svg:last-child {
    display: none;
  }
  .entries small {
    font-size: 12px;
  }
}
@media (max-width: 420px) {
  .entries a {
    flex-direction: column;
    align-items: flex-start;
  }
  .totals svg {
    display: none;
  }
  .totals .panel {
    font-size: 12px;
    padding: 12px;
  }
}
</style>
