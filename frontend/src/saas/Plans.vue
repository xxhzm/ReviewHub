<script setup lang="ts">
import DataColumn from '../components/DataColumn.vue';
import { ElTable } from 'element-plus';
import { computed, ref } from 'vue';
import { Building2, Plus, UserRound } from '@lucide/vue';
import { api, useAction, type Row } from '../api';
import { money, yuan, fees, parseFen, type Plan, type Rights } from '../saas';
import Listing from '../components/Listing.vue';
import RightsForm from './RightsForm.vue';
const audience = ref<Plan['audience']>('enterprise');
const personal = computed(() => audience.value === 'personal');
const kind = computed(() => (personal.value ? '个人套餐' : '企业套餐'));
const { act, busy } = useAction(),
  list = ref<InstanceType<typeof Listing>>(),
  form = ref<Row & Rights>();
function edit(p?: Row) {
  form.value = {
    audience: audience.value,
    id: p?.id,
    version: p?.version,
    name: p?.name || '',
    description: p?.description || '',
    days: p?.days ?? 30,
    price: p ? yuan(p.price_fen) : '',
    repo_limit: p?.repo_limit ?? (personal.value ? 0 : 5),
    member_limit: p?.member_limit ?? (personal.value ? 1 : 5),
    allow_byok: p?.allow_byok ?? personal.value,
    billing_mode: p?.billing_mode || 'fixed',
    enabled: p?.enabled ?? false,
  };
}
function toggle(p: Row) {
  const action = p.enabled ? '下架' : '上架';
  act(
    async () => {
      await api('/system/plans/' + p.id, 'PUT', { ...p, enabled: !p.enabled });
      list.value?.reload();
    },
    '套餐已' + action,
    '确认' +
      action +
      kind.value +
      '「' +
      p.name +
      '」？' +
      (p.enabled ? '下架后将停止新购和续费，已购权益不受影响。' : '用户将可查看此套餐。'),
  );
}
function save() {
  act(async () => {
    const { id, price, ...body } = form.value!;
    await api('/system/plans' + (id ? '/' + id : ''), id ? 'PUT' : 'POST', {
      ...body,
      price_fen: parseFen(price),
    });
    form.value = undefined;
    list.value?.reload();
  }, '套餐已保存');
}
</script>
<template>
  <el-tabs v-model="audience" class="tabs">
    <el-tab-pane name="enterprise"
      ><template #label
        ><span class="row"><Building2 />企业套餐</span></template
      ></el-tab-pane
    >
    <el-tab-pane name="personal"
      ><template #label
        ><span class="row"><UserRound />个人套餐</span></template
      ></el-tab-pane
    >
  </el-tabs>
  <Listing
    :key="audience"
    :params="{ audience }"
    path="/system/plans"
    ref="list"
    :hint="'暂无' + kind + '，请先新增套餐并上架。'"
  >
    <template #tools>
      <el-button @click="edit()" type="primary">
        <Plus />
        新增套餐
      </el-button>
    </template>
    <template #default="{ items }">
      <el-table class="records" :data="items" row-key="id">
        <DataColumn label="套餐" min-width="212" v-slot="{ row: p }">
          <div class="wrap">
            <b>{{ p.name }}</b>
            <p>{{ p.description }}</p>
          </div>
        </DataColumn>

        <DataColumn label="价格 / 有效期" min-width="148" v-slot="{ row: p }">
          {{ money(p.price_fen) }} / {{ p.days }} 天
        </DataColumn>

        <DataColumn v-if="!personal" label="仓库 / 席位" min-width="105" v-slot="{ row: p }">
          {{ p.repo_limit }} / {{ p.member_limit }}
        </DataColumn>

        <DataColumn label="模型权限" min-width="111" v-slot="{ row: p }">
          {{ fees(p.billing_mode) }}
          <p>{{ p.allow_byok ? '允许自带' : '仅平台模型' }}</p>
        </DataColumn>

        <DataColumn label="状态" min-width="110" v-slot="{ row: p }">
          <el-tag class="badge" :data-kind="p.enabled ? 'ACTIVE' : 'DRAFT'" :disable-transitions="true">{{
            p.enabled ? '已上架' : '未上架'
          }}</el-tag>
        </DataColumn>

        <DataColumn label="操作" min-width="148" v-slot="{ row: p }">
          <div class="row">
            <el-button class="link" :disabled="busy" @click="edit(p)" link type="primary">编辑套餐</el-button
            ><el-button class="link" :disabled="busy" @click="toggle(p)" link type="primary">
              {{ p.enabled ? '下架' : '上架' }}
            </el-button>
          </div>
        </DataColumn>
      </el-table>
    </template>
  </Listing>
  <el-dialog :model-value="!!form" @close="form = undefined" :title="(form?.id ? '编辑' : '新增') + kind">
    <el-form v-if="form" class="stack" @submit.prevent="save">
      <label>
        套餐名称
        <el-input required maxlength="80" v-model.trim="form.name" />
      </label>
      <label>
        套餐说明
        <el-input maxlength="1000" v-model.trim="form.description" type="textarea" :rows="3" />
      </label>
      <div class="grid">
        <label>
          套餐价格（元）
          <el-input
            inputmode="decimal"
            required
            maxlength="10"
            v-model="form.price"
            placeholder="例如 199.00"
          />
        </label>
        <label>
          有效天数
          <el-input type="number" min="1" max="3660" required v-model.number="form.days" />
        </label>
      </div>
      <el-alert v-if="personal" class="notice" :closable="false" show-icon type="info">
        仅供个人空间本人使用。有效期内平台模型费用由套餐覆盖，保留自带模型和个人余额。
      </el-alert>
      <RightsForm v-else v-model="form" />
      <el-checkbox v-model="form.enabled"> 上架销售</el-checkbox>
      <p>修改不影响既有订单。<span v-if="!personal">调整权益后，原套餐在有效期内可能无法自助续费。</span></p>
      <el-button :disabled="busy" native-type="submit" type="primary">保存套餐</el-button>
    </el-form>
  </el-dialog>
</template>
<style scoped>
.tabs {
  margin-bottom: 0;
}
</style>
