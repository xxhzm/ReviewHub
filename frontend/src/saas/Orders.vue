<script setup lang="ts">
import DataColumn from '../components/DataColumn.vue';
import { ElTable } from 'element-plus';
import { ref } from 'vue';
import Listing from '../components/Listing.vue';
import { time, api, useAction, type Row } from '../api';
import { useStore } from '../store';
import { money, orderStatus } from '../saas';
const props = defineProps<{ sid?: string }>();
const emit = defineEmits<{ payment: [enabled: boolean, sandbox: boolean]; sync: [] }>();
const s = useStore(),
  { act, busy } = useAction(),
  filter = ref(''),
  space = ref(''),
  list = ref<InstanceType<typeof Listing>>();
function loaded(data: Row) {
  if (props.sid)
    emit(
      'payment',
      data.payment_enabled === true && typeof data.sandbox === 'boolean',
      data.sandbox === true,
    );
}
function sync(row: Row) {
  act(async () => {
    await api('/companies/' + row.space_id + '/orders/' + row.id + '/sync', 'POST', {});
    list.value?.reload();
    emit('sync');
  }, '已向服务端查单，请核对最新状态');
}
defineExpose({ reload: () => list.value?.reload() });
</script>
<template>
  <Listing
    ref="list"
    :path="sid ? '/companies/' + sid + '/orders' : '/system/orders'"
    :params="{ space_id: space }"
    :statuses="sid ? undefined : Object.keys(orderStatus)"
    :status-labels="orderStatus"
    @loaded="loaded"
    hint="暂无订单。"
  >
    <template #tools>
      <el-form v-if="!sid" class="row" @submit.prevent="space = filter.trim()">
        <el-input class="grow" aria-label="空间编号" placeholder="空间 UUID" v-model="filter" />
        <el-button native-type="submit">筛选</el-button>
        <el-button native-type="button" @click="filter = space = ''">重置</el-button>
      </el-form>
      <small v-else>请以服务端查账结果为准。如支付后仍未到账，请查单或联系平台，避免重复付款。</small>
    </template>
    <template #default="{ items }">
      <el-table class="records" :data="items" row-key="id">
        <DataColumn label="订单 / 商户订单号" min-width="208" v-slot="{ row: r }">
          <div class="wrap">
            <b>{{ r.subject }}</b>
            <p class="mono">{{ r.out_trade_no }}</p>
            <p v-if="!sid">空间 {{ r.space_id }}</p>
          </div>
        </DataColumn>

        <DataColumn label="金额" min-width="95" v-slot="{ row: r }">
          {{ money(r.amount_fen) }}
        </DataColumn>

        <DataColumn label="状态" min-width="110" v-slot="{ row: r }">
          <el-tag
            class="badge"
            :data-kind="r.status === 'paid' ? 'PASS' : r.status === 'closed' ? 'CLOSED' : 'PENDING'"
            :disable-transitions="true"
          >
            {{ orderStatus[r.status] }}
          </el-tag>
        </DataColumn>

        <DataColumn label="创建 / 支付时间" min-width="168" v-slot="{ row: r }">
          {{ time(r.created_at) }}
          <p>{{ time(r.paid_at) }}</p>
        </DataColumn>

        <DataColumn label="支付宝交易号" min-width="130" v-slot="{ row: r }">
          <div class="wrap mono">{{ r.trade_no || '—' }}</div>
        </DataColumn>

        <DataColumn v-if="!sid || s.space?.role === 'owner'" label="操作" min-width="80" v-slot="{ row: r }">
          <el-button
            v-if="r.status === 'pending'"
            :disabled="busy"
            class="link"
            @click="sync(r)"
            link
            type="primary"
          >
            查单 </el-button
          ><span v-else>{{ r.status === 'review' ? '请人工核对' : '—' }}</span>
        </DataColumn>
      </el-table>
    </template>
  </Listing>
</template>
