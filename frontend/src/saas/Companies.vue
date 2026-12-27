<script setup lang="ts">
import DataColumn from '../components/DataColumn.vue';
import { ElTable, ElDatePicker } from 'element-plus';
import { ref } from 'vue';
import { api, all, time, useAction, type Row } from '../api';
import { companyStatus, fees, money, type Rights, type Plan } from '../saas';
import Listing from '../components/Listing.vue';
import Ledger from './Ledger.vue';
import RightsForm from './RightsForm.vue';
const { act, busy } = useAction(),
  list = ref<InstanceType<typeof Listing>>();
const company = ref<Row>(),
  action = ref(''),
  reason = ref(''),
  plans = ref<Plan[]>([]),
  plan = ref(''),
  rights = ref<Rights>(),
  expiry = ref('');
const transitions: Record<string, string> = {
  通过审核: 'active',
  驳回申请: 'rejected',
  暂停企业: 'suspended',
  恢复企业: 'active',
};
function localDate(value?: string) {
  if (!value) return '';
  const date = new Date(value);
  return new Date(date.getTime() - date.getTimezoneOffset() * 60000).toISOString().slice(0, 16);
}
function edit(c: Row, op: string) {
  act(async () => {
    if (op === '授予套餐') plans.value = await all<Plan>('/plans', { audience: 'enterprise' });
    action.value = op;
    company.value = c;
    reason.value = '';
    plan.value = '';
    expiry.value = localDate(c.expires_at);
    rights.value = {
      repo_limit: c.repo_limit,
      member_limit: c.member_limit,
      billing_mode: c.billing_mode,
      allow_byok: c.allow_byok,
    };
  });
}
function submit() {
  const c = company.value!,
    op = action.value;
  const changes: Row = { version: c.version };
  if (op === '授予套餐') changes.plan_id = plan.value;
  else if (op === '调整权益') {
    Object.assign(changes, rights.value);
    if (expiry.value !== localDate(c.expires_at))
      changes.expires_at = expiry.value ? new Date(expiry.value).toISOString() : null;
  } else {
    changes.status = transitions[op];
    changes.reason = reason.value.trim();
  }
  act(
    async () => {
      await api('/system/companies/' + c.space_id, 'PUT', changes);
      company.value = undefined;
      list.value?.reload();
    },
    '企业信息已更新',
    '确认对「' + c.company_name + '」执行「' + op + '」？操作将立即生效。',
  );
}
</script>
<template>
  <Listing
    ref="list"
    path="/system/companies"
    search="搜索企业、团队或空间编号"
    :statuses="Object.keys(companyStatus)"
    :status-labels="companyStatus"
    hint="暂无团队空间。"
  >
    <template #default="{ items }">
      <el-table class="records" :data="items" row-key="space_id">
        <DataColumn label="企业 / 团队" min-width="185" v-slot="{ row: c }">
          <div class="wrap">
            <b>{{ c.company_name || '尚未申请' }}</b>
            <p>{{ c.space_name }}</p>
            <el-collapse class="disclosure"
              ><el-collapse-item name="details"
                ><template #title>企业资料</template>
                <p>空间编号 {{ c.space_id }}</p>
                <p>联系方式 {{ c.contact || '—' }}</p>
                <p>审核说明 {{ c.reason || '—' }}</p>
                <p>更新于 {{ time(c.updated_at) }}</p>
              </el-collapse-item></el-collapse
            >
          </div>
        </DataColumn>

        <DataColumn label="入驻状态" min-width="102" v-slot="{ row: c }">
          <el-tag
            class="badge"
            :data-kind="c.status === 'suspended' ? 'PAUSED' : c.status.toUpperCase()"
            :disable-transitions="true"
          >
            {{ companyStatus[c.status] }}
          </el-tag>
        </DataColumn>

        <DataColumn label="套餐 / 到期时间" min-width="160" v-slot="{ row: c }">
          {{ c.plan_name || (c.expires_at ? '单独授权' : '—') }}
          <p>{{ time(c.expires_at) }}</p>
          <p v-if="c.expires_at">{{ fees(c.billing_mode) }} · {{ c.allow_byok ? '可自带' : '仅平台' }}</p>
        </DataColumn>

        <DataColumn label="仓库与席位" min-width="142" v-slot="{ row: c }">
          仓库 {{ c.repo_count }} / {{ c.repo_limit }}
          <p>席位 {{ c.member_count }} / {{ c.member_limit }}</p>
        </DataColumn>

        <DataColumn label="余额" min-width="94" v-slot="{ row: c }">
          {{ money(c.balance_fen) }}
        </DataColumn>

        <DataColumn label="操作" min-width="224" v-slot="{ row: c }">
          <template v-if="c.status === 'pending'">
            <el-button class="link" @click="edit(c, '通过审核')" link type="primary">通过审核</el-button>
            <el-button class="link" @click="edit(c, '驳回申请')" link type="danger"
              >驳回申请</el-button
            > </template
          ><template v-else-if="['active', 'suspended'].includes(c.status)">
            <el-button class="link" @click="edit(c, '授予套餐')" link type="primary">授予套餐</el-button>
            <el-button class="link" @click="edit(c, '调整权益')" link type="primary">调整权益</el-button>
            <br />
            <el-button class="link" @click="edit(c, '账单流水')" link type="primary">账单流水</el-button>
            <el-button
              v-if="c.status === 'active'"
              class="link"
              @click="edit(c, '暂停企业')"
              link
              type="danger"
            >
              暂停企业
            </el-button>
            <el-button v-else class="link" @click="edit(c, '恢复企业')" link type="primary"
              >恢复企业</el-button
            > </template
          ><span v-else>等待申请</span>
        </DataColumn>
      </el-table>
    </template>
  </Listing>
  <el-dialog
    :model-value="!!company"
    @close="company = undefined"
    :title="action"
    :width="action === '账单流水' ? '920px' : '560px'"
  >
    <div v-if="company" class="stack">
      <div>
        <h3>{{ company.company_name }}</h3>
        <p>{{ company.space_name }} · {{ company.contact }}</p>
      </div>
      <Ledger v-if="action === '账单流水'" :sid="company.space_id" />
      <el-form v-else class="stack" @submit.prevent="submit">
        <template v-if="action === '授予套餐'">
          <div class="field">
            选择上架套餐
            <el-select v-model="plan" aria-label="选择上架套餐">
              <el-option value="" :label="plans.length ? '请选择套餐' : '请先上架套餐'" />
              <el-option
                v-for="p in plans"
                :key="p.id"
                :value="p.id"
                :label="
                  p.name +
                  ' · ' +
                  p.days +
                  ' 天 · ' +
                  p.repo_limit +
                  ' 仓库 / ' +
                  p.member_limit +
                  ' 席 · ' +
                  fees(p.billing_mode) +
                  (p.allow_byok ? ' · 可自带' : '')
                "
              />
            </el-select>
          </div>
          <el-alert class="notice" :closable="false" show-icon type="warning">
            直接授权不产生支付订单。同套餐有效期顺延，切换套餐会覆盖原权益并从现在重新计时。
          </el-alert>
        </template>
        <template v-else-if="action === '调整权益' && rights">
          <label>
            到期时间（本地时区）
            <el-date-picker
              type="datetime"
              v-model="expiry"
              value-format="YYYY-MM-DDTHH:mm"
              format="YYYY-MM-DD HH:mm"
              placeholder="选择到期时间"
              value-on-clear=""
            />
          </label>
          <RightsForm v-model="rights" />
          <el-alert class="notice" :closable="false" show-icon type="warning">
            留空到期时间会取消有效期，企业将无法使用权益。缩减配额不会删除已有数据。余额保持不变。
          </el-alert>
        </template>
        <template v-else>
          <p v-if="action === '通过审核'">通过后企业可购买套餐。管理员也可在审核后授予套餐或单独设置权益。</p>
          <p v-if="action === '暂停企业'">暂停后将限制新增仓库、成员、模型调用与购买。保留历史资料。</p>
          <label>
            审核说明
            <el-input
              v-model="reason"
              maxlength="500"
              :required="['暂停企业', '驳回申请'].includes(action)"
              placeholder="企业所有者和管理员可见"
              type="textarea"
              :rows="3"
            />
          </label>
        </template>
        <el-button :disabled="busy || (action === '授予套餐' && !plan)" native-type="submit" type="primary">{{
          action
        }}</el-button>
      </el-form>
    </div>
  </el-dialog>
</template>
