<script setup lang="ts">
import { computed, ref, watch } from 'vue';
import { Plus } from '@lucide/vue';
import { api, all, label, time, useLoad, useAction, type Row } from '../api';
import { clone, commitOnly, versions, type Policy } from '../policy';
import { useStore } from '../store';
import Matrix from '../components/Matrix.vue';
import Diff from '../components/Diff.vue';
import State from '../components/State.vue';
import Listing from '../components/Listing.vue';
import Protection from '../components/Protection.vue';
const s = useStore(),
  base = s.base + '/policies',
  editable = s.can('manage') && s.profile?.enabled,
  onlyCommits = !s.profile?.pull_requests;
const sources = computed(() =>
  s.repos.filter((r) => r.id !== s.rid && (!onlyCommits || s.provider(r.provider)?.pull_requests === false)),
);
const config = ref<Policy>(),
  preview = ref<Row>(),
  source = ref(''),
  target = ref(s.repo?.default_branch || ''),
  copyFrom = ref(''),
  branch = ref(-1),
  history = ref(false);
const { busy, act } = useAction();
const { loading, error, data, load } = useLoad(async () => {
  const [original, options, members, roles] = await Promise.all([
    api(base),
    versions(s.sid),
    all(s.base + '/members'),
    api(s.base + '/roles'),
  ]);
  config.value = clone(original.config);
  if (onlyCommits) commitOnly(config.value!);
  branch.value = -1;
  preview.value = undefined;
  return {
    original,
    options,
    members: members.filter(
      (m) => m.active && roles.items.some((a: Row) => a.role === m.role && a.permissions.includes('approve')),
    ),
  };
});
const selected = computed(() => config.value?.branches[branch.value]);
const dirty = computed(() => JSON.stringify(config.value) !== JSON.stringify(data.value?.original.config));
watch([config, source, target], () => (preview.value = undefined), { deep: true });
function add() {
  const c = config.value!;
  c.branches.push({ source: '*', target: target.value || '*', priority: 1, bindings: clone(c.bindings) });
  branch.value = c.branches.length - 1;
}
function remove() {
  act(
    async () => {
      config.value!.branches.splice(branch.value, 1);
      branch.value = -1;
    },
    '',
    '从当前草稿移除此分支规则？',
  );
}
function payload() {
  const c = clone(config.value!);
  if (c.mentions)
    c.mentions = Object.fromEntries(
      Object.entries(c.mentions).filter(([id, name]) => name && c.approvers.includes(id)),
    );
  return { config: c, source: source.value, target: target.value, version: data.value!.original.version };
}
function check() {
  act(async () => {
    const body = payload();
    const result = await api(base + '/preview', 'POST', body);
    if (JSON.stringify(body) === JSON.stringify(payload())) preview.value = result;
  });
}
function persist(copy = false) {
  const body = payload();
  act(
    async () => {
      if (copy) await api(base + '/copy', 'POST', { source_repo_id: copyFrom.value, version: body.version });
      else await api(base, 'PUT', { version: body.version, config: body.config });
      await load();
    },
    '策略已更新',
    onlyCommits
      ? copy
        ? '复制将覆盖默认和分支规则并清除草稿，保留本仓库的复核人。确认继续？'
        : '保存后按新版本评审提交，确认继续？'
      : copy
        ? '复制将覆盖当前默认和分支规则并清除草稿。保留本仓库的审批人和例外配置。确认继续？'
        : '保存将生成新版本并使旧快照和审批失效，确认继续？',
  );
}
function alias(id: string, value: string) {
  const c = config.value!;
  c.mentions ??= {};
  c.mentions[id] = value;
}
</script>
<template>
  <Teleport defer to="#actions">
    <el-button @click="history = !history">{{ history ? '返回配置' : '策略历史' }}</el-button>
    <el-button @click="act(() => load(), '', dirty ? '重新加载会丢弃草稿，确认继续？' : '')"
      >重新加载</el-button
    >
  </Teleport>
  <State :error="error" :loading="loading" @retry="load()">
    <div class="stack" v-if="data && config" v-show="!history">
      <Protection :commit-only="onlyCommits" />
      <el-card class="panel stack" shadow="never">
        <div class="bar">
          <h2>
            {{ s.repo?.path }} · {{ s.personal ? '个人空间' : label(s.repo?.mode) + '模式' }} · v{{
              data.original.version
            }}
          </h2>
          <el-tag v-if="!editable" class="badge" :disable-transitions="true">仅查看</el-tag>
          <div class="row" v-if="editable && sources.length">
            <el-select aria-label="来源仓库" v-model="copyFrom">
              <el-option value="" label="从其他仓库复制" />
              <el-option v-for="r in sources" :key="r.id" :value="r.id" :label="r.path" />
            </el-select>
            <el-button :disabled="!copyFrom || busy" @click="persist(true)">复制策略</el-button>
          </div>
        </div>
        <div class="grid">
          <div class="field">
            推送评审范围
            <el-select :disabled="!editable" v-model="config.commit_mode" aria-label="推送评审范围">
              <el-option value="each" label="逐个新增提交" />
              <el-option value="push" label="整次 Push" />
              <el-option value="latest" label="仅最新提交" />
            </el-select>
          </div>
          <div class="field">
            {{ onlyCommits ? '指定复核人' : '指定审批人' }}
            <el-select
              :disabled="!editable"
              multiple
              filterable
              v-model="config.approvers"
              placeholder="默认由有审批权限的成员复核"
              :aria-label="onlyCommits ? '指定复核人' : '指定审批人'"
            >
              <el-option v-for="m in data.members" :label="m.email" :value="m.user_id" :key="m.user_id" />
            </el-select>
          </div>
        </div>
        <el-checkbox
          v-if="!s.personal && !onlyCommits && s.repo?.mode === 'team'"
          v-model="config.exceptions"
          :disabled="!editable"
        >
          允许 PR 例外申请（需指定审批人）</el-checkbox
        >
        <div v-if="!onlyCommits && config.exceptions" class="grid">
          <label v-for="id in config.approvers" :key="id">
            {{ data.members.find((m) => m.user_id === id)?.email || id }} 的 Git 提及名
            <el-input
              :disabled="!editable"
              maxlength="64"
              :model-value="config.mentions?.[id]"
              placeholder="可选，仅用于通知"
              @input="alias(id, $event)"
            />
          </label>
        </div>
      </el-card>
      <el-card class="panel stack" shadow="never">
        <div class="bar">
          <h2>阶段矩阵</h2>
          <div class="row">
            <el-select aria-label="分支规则" v-model="branch">
              <el-option :value="-1" label="默认规则" />
              <el-option
                v-for="(b, i) in config.branches"
                :key="i"
                :value="i"
                :label="b.source + ' → ' + b.target + ' · ' + b.priority"
              />
            </el-select>
            <el-button v-if="editable" @click="add">
              <Plus />
              分支规则
            </el-button>
          </div>
        </div>
        <div v-if="selected" class="row">
          <label>
            来源分支
            <el-input v-model="selected.source" :disabled="!editable" />
          </label>
          <label>
            目标分支
            <el-input v-model="selected.target" :disabled="!editable" />
          </label>
          <label>
            优先级
            <el-input type="number" v-model.number="selected.priority" :disabled="!editable" />
          </label>
          <el-button v-if="editable" @click="remove" type="danger">移除规则</el-button>
        </div>
        <p>分支支持末尾通配符 *。先匹配精确分支，再比较优先级。智能体固定到所选版本。</p>
        <Matrix
          :commit-only="onlyCommits"
          :rows="selected?.bindings || config.bindings"
          :versions="data.options"
          :readonly="!editable"
        />
      </el-card>
      <el-card class="panel stack" v-if="editable" shadow="never">
        <h2>预览与保存</h2>
        <el-form class="row" @submit.prevent="check">
          <label class="grow">
            来源分支
            <el-input required v-model="source" placeholder="输入分支名" />
          </label>
          <span>→</span>
          <label class="grow">
            目标分支
            <el-input required v-model="target" />
          </label>
          <el-button :disabled="busy" native-type="submit">预览匹配</el-button>
        </el-form>
        <template v-if="preview">
          <el-alert class="notice" :closable="false" show-icon type="info"
            >命中 {{ preview.reason }} · {{ preview.bindings.length }} 个绑定</el-alert
          >
          <Matrix :commit-only="onlyCommits" :rows="preview.bindings" :versions="data.options" readonly />
        </template>
        <h3>相对 v{{ data.original.version }} 的变更</h3>
        <Diff :before="data.original.config" :after="config" />
        <div class="row">
          <el-button :disabled="!dirty || busy" @click="persist()" type="primary">保存新版本</el-button>
        </div>
      </el-card>
    </div>
    <Listing
      v-if="history"
      :path="base + '/history'"
      sort
      search="搜索策略历史"
      hint="当前使用内置默认配置，尚无已保存版本。"
    >
      <template #default="{ items }">
        <el-collapse v-for="v in items" :key="v.id" class="disclosure"
          ><el-collapse-item name="details"
            ><template #title>v{{ v.version }} · {{ time(v.created_at) }} · 与当前配置对比</template>
            <Diff :before="v.config" :after="config" /> </el-collapse-item
        ></el-collapse>
      </template>
    </Listing>
  </State>
</template>
