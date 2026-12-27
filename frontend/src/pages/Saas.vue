<script setup lang="ts">
import { useRoute } from 'vue-router';
import { api, useAction, useLoad } from '../api';

import State from '../components/State.vue';
import Companies from '../saas/Companies.vue';
import Plans from '../saas/Plans.vue';
import Orders from '../saas/Orders.vue';
import Alipay from '../saas/Alipay.vue';
import PlatformModels from '../saas/PlatformModels.vue';
const route = useRoute();
const { busy, act } = useAction();
const { data, loading, error, load } = useLoad(() => api('/system/saas'));
const sections = [
  { path: '/system/companies', label: '企业审核', component: Companies },
  { path: '/system/plans', label: '套餐管理', component: Plans },
  { path: '/system/models', label: '平台模型', component: PlatformModels },
  { path: '/system/orders', label: '订单管理', component: Orders },
  { path: '/system/alipay', label: '支付宝设置', component: Alipay },
];
const selected = sections.find((item) => item.path === route.path);
function toggle() {
  const enabled = !data.value!.enabled,
    version = data.value!.version;
  act(
    async () => {
      await api('/system/saas', 'PUT', { enabled, version });
      await load();
    },
    'SaaS 设置已更新',
    enabled
      ? '确认启用？个人空间可选个人套餐、按量付费或自带模型。团队需开通权益才能新增仓库或调用模型。'
      : '确认关闭入驻和新订单？已提交入驻的企业仍受权益限制。',
  );
}
</script>
<template>
  <div class="stack">
    <State :loading="loading" :error="error" @retry="load()">
      <el-card class="panel bar" v-if="data" shadow="never">
        <div>
          <h2 class="row">
            平台 SaaS
            <el-tag class="badge" :data-kind="data.enabled ? 'PASS' : ''" :disable-transitions="true">
              {{ data.enabled ? '已启用' : '未启用' }}
            </el-tag>
          </h2>
          <p>
            {{
              data.enabled
                ? '个人可直接购买套餐、按量付费或自带模型。团队的仓库、成员和模型用量按企业权益管理。'
                : '建议先配置平台模型和套餐。在线购买需启用支付宝，也可为企业直接授权。'
            }}
          </p>
        </div>
        <el-button
          :disabled="busy"
          :type="data.enabled ? 'danger' : 'primary'"
          :plain="data.enabled"
          @click="toggle"
        >
          {{ data.enabled ? '关闭 SaaS' : '启用 SaaS' }}
        </el-button>
      </el-card>
    </State>
    <component v-if="selected" :is="selected.component" />
    <el-card v-else class="panel stack" shadow="never">
      <h2>平台服务配置</h2>
      <div class="row">
        <el-button v-for="entry in sections" :key="entry.path" :to="entry.path" tag="router-link">{{
          entry.label
        }}</el-button>
      </div>
    </el-card>
  </div>
</template>
