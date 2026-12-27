<script setup lang="ts">
import DataColumn from '../components/DataColumn.vue';
import { ElTable } from 'element-plus';
import { computed, ref } from 'vue';
import { useStore } from '../store';
import { reportOnly } from '../saas';
import { api, all, useLoad, useAction, label, type Row } from '../api';
import { commitOnly, initial, versions, type Policy } from '../policy';
import Listing from '../components/Listing.vue';
import InstanceForm from '../components/InstanceForm.vue';
import ProviderInfo from '../components/ProviderInfo.vue';
import Matrix from '../components/Matrix.vue';
import State from '../components/State.vue';
import Checks from '../components/Checks.vue';
import Badge from '../components/Badge.vue';
const s = useStore(),
  startWithReports = ref(false),
  step = ref(0),
  instance = ref<Row>(),
  profile = computed(() => s.provider(instance.value?.provider)),
  choice = ref<Row>(),
  mode = ref('team'),
  form = ref(false),
  check = ref<Row>(),
  config = ref<Policy>(),
  options = ref<Row[]>([]),
  repo = ref<Row>(),
  saved = ref(false);
const { busy, act } = useAction();
const { loading, error, data, load } = useLoad(async () =>
  s.manage ? (await all('/git-instances', { space_id: s.sid })).filter((i) => i.owner_id === s.user?.id) : [],
);
const payload = computed(() => ({
  instance_id: instance.value?.id,
  external_id: choice.value?.external_id,
  mode: profile.value?.personal ? mode.value : 'team',
}));
function pick(i: Row) {
  instance.value = i;
  mode.value = 'team';
  form.value = false;
  choice.value = undefined;
  step.value = 1;
}
function probe() {
  act(async () => {
    check.value = await api('/repos/preflight', 'POST', payload.value);
    options.value = await versions(s.sid);
    // Avoid scheduling a paid default model for a new, unfunded personal wallet.
    const wallet = s.personal && s.company?.managed ? await s.refreshCompany() : undefined;
    startWithReports.value = wallet?.billing_mode === 'metered' && !wallet.balance_fen;
    config.value = initial(
      startWithReports.value ? options.value.filter((r) => reportOnly(r.builtin)) : options.value,
    );
    if (!profile.value?.pull_requests) commitOnly(config.value);
    step.value = 2;
  });
}
function install() {
  act(
    async () => {
      const r = await api('/repos', 'POST', payload.value);
      repo.value = r;
      step.value = 4;
      await s.refresh(s.sid, r.id);
      await putPolicy();
    },
    '',
    !profile.value?.pull_requests
      ? '确认创建或复用 Push 钩子？仅在 ReviewHub 生成提交报告。'
      : '确认接入并创建或复用 Webhook？将订阅推送、PR 和评论等事件，不会修改原生保护规则。',
  );
}
async function putPolicy() {
  if (!repo.value) return;
  await api('/repos/' + repo.value.id + '/policies', 'PUT', { version: 0, config: config.value });
  saved.value = true;
}
</script>
<template>
  <State v-if="!s.manage" empty hint="仅空间管理员可接入仓库。" />
  <State v-else-if="!s.canConnect && !repo" empty hint="当前空间没有可用的仓库额度。" />
  <div v-else class="stack">
    <el-steps class="steps" :active="step" finish-status="success" align-center
      ><el-step
        v-for="(name, n) in ['Git 实例', '选择仓库', '权限检查', '阶段策略', '接入结果']"
        :key="name"
        :title="name"
    /></el-steps>
    <el-card v-if="step === 0" class="panel stack" shadow="never">
      <div class="bar">
        <h2>选择你授权的实例</h2>
        <el-button v-if="data?.length" @click="form = !form">{{ form ? '收起' : '添加实例' }}</el-button>
      </div>
      <State :loading="loading" :error="error" @retry="load()">
        <div class="bar" v-for="i in data" :key="i.id">
          <span>{{ s.provider(i.provider)?.label || i.provider }} · {{ i.base_url }}</span>
          <el-button :disabled="!s.provider(i.provider)?.enabled" @click="pick(i)">选择实例</el-button>
        </div>
      </State>
      <InstanceForm
        v-if="(data && !data.length) || form"
        @saved="
          pick($event);
          load();
        "
      />
    </el-card>
    <ProviderInfo v-if="profile && (step === 1 || !profile.pull_requests)" :profile="profile" />
    <template v-if="step === 1">
      <div class="bar">
        <h2>{{ instance?.base_url }}</h2>
        <div class="field row" v-if="!s.personal">
          项目模式
          <el-select v-model="mode" :disabled="!profile?.personal || busy" aria-label="项目模式">
            <el-option v-if="profile?.personal" value="personal" label="个人" />
            <el-option value="team" label="团队" />
          </el-select>
        </div>
      </div>
      <el-alert
        class="notice"
        v-if="mode === 'team' && s.space?.kind === 'personal'"
        :closable="false"
        show-icon
        type="info"
      >
        仓库将接入个人空间，仅你可以查看和管理。使用机器人令牌完成授权，无需创建团队。
      </el-alert>
      <el-alert v-if="mode === 'personal'" type="info" role="note" class="notice" show-icon :closable="false"
        ><template #title>
          个人模式需先通过 OAuth 验证唯一 Git 所有者。
          <router-link to="/account">绑定账号</router-link></template
        ></el-alert
      >
      <Listing
        :path="'/git-instances/' + instance?.id + '/repos'"
        search="搜索可选仓库"
        hint="暂无可读仓库，请检查授权和仓库配置。"
      >
        <template #default="{ items }">
          <el-table class="records" :data="items" row-key="external_id">
            <DataColumn label="仓库路径" min-width="215" v-slot="{ row: item }">
              {{ item.path }}
            </DataColumn>

            <DataColumn label="默认分支" min-width="95" v-slot="{ row: item }">
              {{ item.default_branch }}
            </DataColumn>

            <DataColumn label="" min-width="130" v-slot="{ row: item }">
              <el-button
                v-if="
                  !s.repos.some((r) => r.external_id === item.external_id && r.instance_id === instance?.id)
                "
                :disabled="busy"
                @click="
                  choice = item;
                  probe();
                "
              >
                验证权限 </el-button
              ><span v-else>已存在</span>
            </DataColumn>
          </el-table>
        </template>
      </Listing>
    </template>
    <el-card v-if="step === 2 && check" class="panel stack" shadow="never">
      <h2>{{ check.path }} · {{ check.ready ? '具备接入条件' : '权限不足，将保持待配置' }}</h2>
      <Checks :profile="profile" :data="check" />
    </el-card>
    <el-card v-if="step === 3 && config" class="panel stack" shadow="never">
      <h2>{{ choice?.path }} · {{ s.personal ? '个人空间' : label(mode) + '模式' }}</h2>
      <p>
        接入时自动创建钩子，随后保存以下策略。
        <span v-if="!s.personal && profile?.pull_requests"
          >团队其他审批人需在接入后授权，再到策略页开启例外。</span
        >
      </p>
      <el-alert class="notice" v-if="startWithReports" :closable="false" show-icon type="info">
        个人余额为零，已默认选择仅读取报告的规则。如需 AI
        评审，可在表格下方添加已绑定自带模型的智能体，或购买个人套餐、充值后使用平台模型。
      </el-alert>
      <el-checkbox
        :model-value="config.approvers.length > 0"
        @change="config.approvers = config.approvers.length ? [] : [s.user!.id]"
      >
        指定我负责人工复核</el-checkbox
      >
      <Matrix :commit-only="!profile?.pull_requests" :rows="config.bindings" :versions="options" />
    </el-card>
    <el-card v-if="step === 4 && repo" class="panel stack" shadow="never">
      <h2>
        {{ repo.path }}
        <Badge :value="repo.status" />
      </h2>
      <div>
        远端钩子 {{ repo.remote_id || '未创建' }} · {{ repo.verified_at ? '已验签' : '尚未验签' }} ·
        {{ saved ? '策略已保存' : '自定义策略未保存，请检查版本冲突' }}
      </div>
      <Checks :profile="profile" :data="repo" />
      <div class="row">
        <el-button v-if="!saved" :disabled="busy" @click="act(putPolicy)">重试保存策略</el-button>
        <router-link v-if="!s.personal" to="/members">授权成员</router-link>
        <router-link to="/policy">{{ s.personal ? '调整评审策略' : '配置复核人' }}</router-link>
        <el-button type="primary" to="/events" tag="router-link">验证投递</el-button>
      </div>
    </el-card>
    <div v-if="step > 0 && step < 4" class="bar">
      <el-button :disabled="busy" @click="step--">上一步</el-button>
      <el-button v-if="step === 2" @click="step++" type="primary">配置策略</el-button>
      <el-button v-if="step === 3" :disabled="busy" @click="install" type="primary">接入并安装钩子</el-button>
    </div>
  </div>
</template>
