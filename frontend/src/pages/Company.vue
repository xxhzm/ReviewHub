<script setup lang="ts">
import { computed, inject, ref } from 'vue';
import { RefreshCw, UserRound } from '@lucide/vue';
import { api, time, useAction, useLoad } from '../api';
import { useStore } from '../store';
import { companyStatus, fees, money } from '../saas';
import State from '../components/State.vue';
import Checkout from '../saas/Checkout.vue';
import Orders from '../saas/Orders.vue';
import Ledger from '../saas/Ledger.vue';
const s = useStore(),
  createTeam = inject<() => void>('createTeam')!;
const { busy, act } = useAction(),
  name = ref(''),
  contact = ref(''),
  owner = computed(() => s.space?.role === 'owner');
const {
  data: c,
  loading,
  error,
  load,
} = useLoad(async () => {
  const data = await s.refreshCompany();
  name.value = data.company_name || '';
  contact.value = owner.value ? data.contact || '' : '';
  return data;
});
const tab = ref('orders'),
  orders = ref<InstanceType<typeof Orders>>(),
  enabled = ref(false),
  sandbox = ref(false);
function payment(active: boolean, test: boolean) {
  enabled.value = active;
  sandbox.value = test;
}
function apply() {
  const company = c.value!;
  act(async () => {
    await api('/companies/' + company.space_id + '/apply', 'POST', {
      company_name: name.value.trim(),
      contact: contact.value.trim(),
      version: company.version,
    });
    await load();
  }, '已提交入驻申请');
}
const hints: Record<string, string> = {
  pending: '申请已提交，请等待平台审核。可使用「刷新进度」查询最新结果。',
  rejected: '请按照审核意见修改资料后重新提交。',
  draft: '请由团队所有者填写企业资料并提交审核。',
  suspended: '企业已暂停，请联系平台管理员。原有资料和历史报告仍可查看。',
  active: '审核已通过。',
};
</script>
<template>
  <Teleport defer to="#actions">
    <el-button :disabled="busy || loading" @click="load()">
      <RefreshCw />
      {{ s.personal ? '刷新用量' : '刷新进度' }}
    </el-button>
  </Teleport>
  <State :loading="loading" :error="error" @retry="load()">
    <State v-if="!c?.managed" empty hint="当前空间采用自托管模式，未开放企业入驻。" />
    <div v-else class="stack">
      <el-card class="panel stack" v-if="c.status === 'personal'" shadow="never">
        <div class="bar">
          <div>
            <h2 class="row"><UserRound />个人空间</h2>
            <p>已接入 {{ c.repo_count }} 个仓库 · 仅自己可访问</p>
          </div>
          <div>
            <small>个人余额</small>
            <h2>{{ money(c.balance_fen) }}</h2>
          </div>
        </div>
        <div class="grid">
          <div class="stack">
            <h3>{{ c.plan_active ? c.plan_name : '平台模型 · 按量计费' }}</h3>
            <p v-if="c.plan_active">
              个人套餐有效至 {{ time(c.expires_at) }}。使用平台模型不扣余额，到期后恢复按量计费。
            </p>
            <p v-else>
              <span v-if="c.expires_at">「{{ c.plan_name }}」已于 {{ time(c.expires_at) }} 到期。</span
              >按成功的评审项从个人余额扣费，试运行也会计费。可购买个人套餐。
            </p>
            <router-link to="/resources"
              >{{ c.plan_active ? '查看可用模型' : '查看模型和单价' }} →</router-link
            >
          </div>
          <div class="stack">
            <h3>自带模型</h3>
            <p>使用自己的模型密钥，由模型服务商收费，无需充值平台余额。</p>
            <router-link to="/resources">配置自带模型 →</router-link>
          </div>
        </div>
      </el-card>
      <el-card v-else class="panel stack" shadow="never">
        <div class="bar">
          <div>
            <small>{{ c.space_name }} · 团队空间</small>
            <h2>{{ c.company_name || '申请企业入驻' }}</h2>
          </div>
          <el-tag
            class="badge"
            :data-kind="c.status === 'suspended' ? 'PAUSED' : c.status.toUpperCase()"
            :disable-transitions="true"
          >
            {{ companyStatus[c.status] }}
          </el-tag>
        </div>
        <el-alert
          v-if="c.status !== 'active' || (s.manage && c.reason)"
          :type="['rejected', 'suspended'].includes(c.status) ? 'warning' : 'info'"
          role="note"
          class="notice"
          show-icon
          :closable="false"
          ><template #title
            ><div>
              {{ hints[c.status] }}
              <div v-if="s.manage && c.reason">平台说明 · {{ c.reason }}</div>
            </div></template
          ></el-alert
        >
        <template v-if="['draft', 'rejected'].includes(c.status)">
          <p v-if="!c.saas_enabled">平台暂未开放入驻。</p>
          <el-form v-else-if="owner" class="stack" @submit.prevent="apply">
            <div class="grid">
              <label>
                公司全称
                <el-input maxlength="100" required v-model="name" placeholder="与企业登记名称一致" />
              </label>
              <label>
                联系人及联系方式
                <el-input maxlength="150" required v-model="contact" placeholder="姓名、邮箱或电话" />
              </label>
            </div>
            <div class="row">
              <el-button
                :disabled="busy || !name.trim() || !contact.trim()"
                native-type="submit"
                type="primary"
              >
                提交入驻申请
              </el-button>
              <small>请核对当前空间。提交后，审核期间无法修改。</small>
            </div>
          </el-form>
        </template>
        <p v-else-if="s.manage && c.contact">联系信息 · {{ c.contact }}</p>
        <template v-if="['active', 'suspended'].includes(c.status)">
          <div class="bar">
            <div>
              <h3>
                {{ c.plan_name || (c.expires_at ? '单独授权' : '尚未开通套餐') }} ·
                {{
                  c.entitled
                    ? '权益生效中'
                    : c.status === 'suspended'
                      ? '已暂停'
                      : c.expires_at
                        ? '已到期'
                        : '待开通'
                }}
              </h3>
              <p v-if="c.expires_at">到期时间 {{ time(c.expires_at) }}</p>
            </div>
            <div v-if="s.manage && c.balance_fen != null">
              <small>账户余额</small>
              <h2>{{ money(c.balance_fen) }}</h2>
            </div>
          </div>
          <div class="grid">
            <div
              v-for="item in [
                { name: '仓库', used: c.repo_count, max: c.repo_limit },
                { name: '成员席位', used: c.member_count, max: c.member_limit },
              ]"
              :key="item.name"
            >
              <div class="bar">
                <span>{{ item.name }}</span>
                <b>{{ item.used }} / {{ item.max }}</b>
              </div>
              <el-progress
                :aria-label="item.name"
                :percentage="Math.min(100, Math.round((item.used * 100) / (item.max || 1)))"
                :show-text="false"
                :stroke-width="8"
              />
            </div>
          </div>
          <div class="bar" v-if="c.entitled">
            <span>
              平台模型 · {{ fees(c.billing_mode) }}　自带模型 · {{ c.allow_byok ? '允许' : '未授权' }}
            </span>
            <router-link to="/resources">查看可用模型 →</router-link>
          </div>
          <el-alert
            v-else-if="c.status === 'active'"
            class="notice"
            :closable="false"
            show-icon
            type="warning"
          >
            权益未生效，暂不可接入仓库、添加成员或调用模型。请由所有者购买套餐或联系平台授权。
          </el-alert>
        </template>
      </el-card>
      <template v-if="s.manage && ['active', 'suspended', 'personal'].includes(c.status)">
        <el-tabs v-model="tab" class="tabs">
          <el-tab-pane name="orders" label="订单与查账" />
          <el-tab-pane name="ledger" label="账单流水" />
          <el-tab-pane
            v-if="owner && ['active', 'personal'].includes(c.status)"
            name="buy"
            label="购买与续费"
          />
          <el-tab-pane v-if="owner && s.personal" name="topup" label="余额充值" />
        </el-tabs>
        <Orders
          v-show="tab === 'orders'"
          :sid="c.space_id"
          ref="orders"
          @payment="payment"
          @sync="load(true)"
        />
        <Ledger v-if="tab === 'ledger'" :sid="c.space_id" />
        <Checkout
          v-if="
            owner &&
            (tab === 'buy' || (s.personal && tab === 'topup')) &&
            ['active', 'personal'].includes(c.status)
          "
          :key="tab"
          :topup-only="tab === 'topup'"
          :company="c"
          :enabled="enabled"
          :sandbox="sandbox"
          @ordered="orders?.reload()"
        />
      </template>
      <el-card v-if="s.personal" class="panel bar" shadow="never">
        <div>
          <h3>需要多人协作？</h3>
          <p>可另建团队并申请企业服务。个人仓库和余额将保留在当前空间。</p>
        </div>
        <el-button @click="createTeam">创建企业团队</el-button>
      </el-card>
    </div>
  </State>
</template>
<style scoped>
.tabs {
  margin: 0;
}
</style>
