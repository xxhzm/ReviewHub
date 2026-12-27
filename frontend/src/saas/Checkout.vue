<script setup lang="ts">
import { ref, onScopeDispose } from 'vue';
import { api, all, useAction, useLoad, message } from '../api';
import { ElMessage } from 'element-plus';
import { useStore } from '../store';
import {
  audienceOf,
  subscribed,
  checkoutUrl,
  fees,
  money,
  parseFen,
  renewable,
  type Company,
  type Plan,
} from '../saas';
import State from '../components/State.vue';
const props = defineProps<{ company: Company; enabled: boolean; sandbox: boolean; topupOnly?: boolean }>();
const emit = defineEmits(['ordered']);
const s = useStore(),
  { busy, act } = useAction();
const {
  data: plans,
  loading,
  error,
  load,
} = useLoad(async () =>
  props.topupOnly ? [] : all<Plan>('/plans', { audience: audienceOf(props.company) }),
);
const topup = ref('');
let disposed = false;
onScopeDispose(() => {
  disposed = true;
});
function buy(plan?: Plan) {
  const c = props.company;
  const sandbox = props.sandbox;
  let amount: number;
  try {
    amount = plan ? plan.price_fen : parseFen(topup.value);
    if (!Number.isSafeInteger(amount) || amount < 1 || amount > 100000000)
      throw new Error('套餐金额无效，请刷新套餐列表。');
  } catch (e) {
    ElMessage.error(message(e));
    return;
  }
  const description =
    (plan ? (subscribed(c) ? '续费' : '购买') + plan.name + '（' + plan.days + ' 天）' : '充值') +
    '，金额 ' +
    money(amount);
  act(
    async () => {
      if (!props.enabled || sandbox !== props.sandbox || c.space_id !== s.sid || s.space?.role !== 'owner')
        throw new Error('支付状态已变化，请刷新。');
      const item = plan
        ? { kind: 'package', plan_id: plan.id, plan_version: plan.version }
        : { kind: 'topup', amount_fen: amount };
      // Keep only the retry identifier across refreshes. Never persist the signed URL.
      const key = ['reviewhub-order', s.user?.id, c.space_id, sandbox, JSON.stringify(item)].join(':');
      const request_id = sessionStorage.getItem(key) || crypto.randomUUID();
      sessionStorage.setItem(key, request_id);
      const { order, pay_url } = await api('/companies/' + c.space_id + '/orders', 'POST', {
        ...item,
        request_id,
      });
      if (disposed || c.space_id !== s.sid) return;
      emit('ordered');
      if (order?.space_id !== c.space_id || order?.kind !== item.kind || order?.amount_fen !== amount)
        throw new Error('订单信息不一致，已停止付款，请核对订单。');
      if (order.status !== 'pending') {
        sessionStorage.removeItem(key);
        throw new Error('订单状态已变化，请核对最新账单。');
      }
      const href = checkoutUrl(pay_url, sandbox);
      sessionStorage.removeItem(key);
      location.assign(href);
    },
    '',
    (sandbox ? '【沙箱】' : '') +
      '为「' +
      (c.status === 'personal' ? '个人空间' : c.company_name) +
      '」' +
      description +
      '。确认创建订单并前往支付宝？',
  );
}
</script>
<template>
  <div class="stack checkout">
    <el-alert class="notice" v-if="!enabled" :closable="false" show-icon type="warning">
      {{
        company.status === 'personal'
          ? '暂未开放在线支付。你可以在资源管理中配置自带模型。'
          : '暂未开放在线支付，可联系平台管理员分配权益。'
      }}
    </el-alert>
    <el-alert class="notice" v-else-if="sandbox" :closable="false" show-icon type="warning"
      >当前为支付宝沙箱环境，订单仅用于演示。</el-alert
    >
    <el-form
      v-if="
        topupOnly || (company.status !== 'personal' && company.entitled && company.billing_mode === 'metered')
      "
      class="panel stack"
      @submit.prevent="buy()"
    >
      <h2>按量充值</h2>
      <div class="row">
        <label class="grow">
          充值金额（元）
          <el-input v-model="topup" inputmode="decimal" required maxlength="10" placeholder="例如 100.00" />
        </label>
        <el-button :disabled="!enabled || busy" native-type="submit" type="primary">支付宝充值</el-button>
      </div>
      <p v-if="company.plan_active && topupOnly">
        套餐有效期内无需充值。新充入的余额可在套餐到期后按量使用。
      </p>
      <p v-else>按成功的智能体评审项计费，单价随所选平台模型而定。自带模型不扣平台余额。</p>
    </el-form>
    <template v-if="!topupOnly">
      <div>
        <h2>{{ company.status === 'personal' ? '个人套餐' : '购买与续费' }}</h2>
        <p v-if="company.status === 'personal'">
          有效期内使用平台模型不扣个人余额。仅可续费当前套餐，到期后恢复按量计费，不自动续费。
        </p>
        <p v-else>一次支付，不自动续费。有效期内仅可顺延相同权益的原套餐，变更方案请联系平台管理员。</p>
      </div>
      <State :loading="loading" :error="error" @retry="load()" :empty="!plans?.length" hint="暂无上架套餐。">
        <div class="offers">
          <el-card v-for="plan in plans" :key="plan.id" class="panel stack" shadow="never">
            <h3>{{ plan.name }}</h3>
            <div class="price">
              <strong>{{ money(plan.price_fen) }}</strong>
              / {{ plan.days }} 天
            </div>
            <dl>
              <template v-if="plan.audience === 'personal'"
                ><dt>适用范围</dt>
                <dd>个人空间</dd></template
              >
              <template v-else
                ><dt>仓库</dt>
                <dd>{{ plan.repo_limit }} 个</dd>
                <dt>成员</dt>
                <dd>{{ plan.member_limit }} 席</dd></template
              >
              <dt>平台模型</dt>
              <dd>{{ fees(plan.billing_mode) }}</dd>
              <dt>自带模型</dt>
              <dd>{{ plan.allow_byok ? '允许' : '不包含' }}</dd>
            </dl>
            <p class="grow">{{ plan.description }}</p>
            <el-button
              :disabled="busy || !enabled || !renewable(company, plan)"
              @click="buy(plan)"
              type="primary"
            >
              {{
                renewable(company, plan)
                  ? subscribed(company)
                    ? '续费套餐'
                    : '购买套餐'
                  : '有效期内不可更换'
              }}
            </el-button>
          </el-card>
        </div>
      </State>
    </template>
  </div>
</template>
<style scoped>
.checkout {
  container-type: inline-size;
}
.offers {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(min(100%, 260px), 1fr));
  gap: 16px;
}
.offers .panel {
  min-width: 0;
  overflow-wrap: anywhere;
  margin: 0;
}
@container (min-width: 710px) {
  .offers .panel:only-child {
    grid-column: 1 / -1;
    display: grid;
    grid-template-columns: minmax(0, 1fr) minmax(170px, 0.65fr) max-content;
    grid-template-rows: auto auto;
    align-items: center;
    gap: 8px 32px;
  }
  .panel:only-child h3 {
    align-self: end;
  }
  .panel:only-child p {
    grid-area: 2/1;
    align-self: start;
  }
  .panel:only-child dl {
    grid-area: 1/2/3/3;
    border-left: 1px solid var(--line);
    padding-left: 24px;
  }
  .panel:only-child .price {
    grid-area: 1/3;
    align-self: end;
    text-align: center;
  }
  .panel:only-child button {
    grid-area: 2/3;
    align-self: start;
    min-width: 148px;
  }
}
strong {
  font-size: 24px;
  font-variant-numeric: tabular-nums;
  color: var(--accent);
}
form .row {
  align-items: flex-end;
}
</style>
