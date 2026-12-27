<script setup lang="ts">
import DataColumn from '../components/DataColumn.vue';
import { ElTable } from 'element-plus';
import Listing from '../components/Listing.vue';
import { time } from '../api';
import { money } from '../saas';
defineProps<{ sid: string }>();
const kinds: Record<string, string> = {
  topup: '预充值',
  model: '平台模型扣费',
  release: '退回余额',
  fixed: '套餐内调用',
  byok: '自带模型',
  package: '套餐生效',
};
</script>
<template>
  <Listing :path="'/companies/' + sid + '/ledger'" hint="暂无账单流水。">
    <template #tools><small>实付金额请查看订单。余额变动以人民币计。</small></template>
    <template #default="{ items }">
      <el-table class="records" :data="items" row-key="id">
        <DataColumn label="入账时间" min-width="160" v-slot="{ row: r }">
          {{ time(r.created_at) }}
        </DataColumn>

        <DataColumn label="类型" min-width="125" v-slot="{ row: r }">
          {{ kinds[r.kind] }}
          <p v-if="r.detail?.trial">试运行</p>
          <p v-if="r.detail?.source === 'admin'">平台授权</p>
          <p v-else-if="r.detail?.source === 'alipay'">支付宝</p>
        </DataColumn>

        <DataColumn label="余额变动" min-width="130" v-slot="{ row: r }">
          <div :class="{ selected: r.amount_fen > 0 }">
            {{ r.amount_fen > 0 ? '+' : '' }}{{ money(r.amount_fen) }}
          </div>
        </DataColumn>

        <DataColumn label="入账后余额" min-width="130" v-slot="{ row: r }">
          {{ money(r.balance_fen) }}
        </DataColumn>

        <DataColumn label="关联编号" min-width="200" v-slot="{ row: r }">
          <div class="wrap mono">
            {{ r.reference }}
            <p v-if="r.detail?.model_id">模型 {{ r.detail.model_id }}</p>
            <p v-if="r.detail?.out_trade_no">订单 {{ r.detail.out_trade_no }}</p>
          </div>
        </DataColumn>
      </el-table>
    </template>
  </Listing>
</template>
