<script setup lang="ts">
import DataColumn from '../components/DataColumn.vue';
import { ElTable } from 'element-plus';
import { ref } from 'vue';
import { Plus, Download, Upload } from '@lucide/vue';
import { api, all, useAction, useLoad, format, kinds, time, type Row } from '../api';
import { catalog, selection } from '../saas';
import { useStore } from '../store';
import Listing from '../components/Listing.vue';
import Diff from '../components/Diff.vue';
import AgentEditor from '../components/AgentEditor.vue';
const s = useStore(),
  editing = ref<Row>(),
  clone = ref<Row>(),
  name = ref(''),
  list = ref<InstanceType<typeof Listing>>();
const { act, busy } = useAction(),
  current = ref<Row>(),
  history = ref<Row[]>([]),
  left = ref<Row>(),
  right = ref<Row>(),
  file = ref<HTMLInputElement>();
const {
  data: models,
  error: modelError,
  load: reloadModels,
} = useLoad(async () => {
  if (!s.company?.managed) return;
  const [choices, resources] = await Promise.all([catalog(s.sid), all('/models', { space_id: s.sid })]);
  return { choices, resources };
});
function modelLabel(draft: Row) {
  if (!models.value) return modelError.value ? '模型信息加载失败' : '加载中…';
  const model = selection(models.value.choices, models.value.resources, draft);
  return model.error || model.description;
}
function copy() {
  act(async () => {
    editing.value = await api('/agents/' + clone.value?.id + '/clone', 'POST', { name: name.value.trim() });
    clone.value = undefined;
  }, '已复制为独立草稿');
}
function toggle(agent: Row) {
  act(
    async () => {
      await api('/agents/' + agent.id + '/draft', 'PATCH', { version: agent.version, active: !agent.active });
      list.value?.reload();
    },
    '状态已更新',
    agent.active ? '停用后将影响已绑定版本和相关审批，确认停用？' : '重新启用会触发策略重新核验，确认继续？',
  );
}
async function versions(agent: Row) {
  const rows = await all('/agents/' + agent.id + '/versions');
  history.value = rows;
  current.value = agent;
  left.value = rows[0];
  right.value = rows[1] || { config: agent.draft };
}
function rollback() {
  const agent = current.value!,
    version = left.value!;
  act(
    async () => {
      const result = await api('/agents/' + agent.id + '/publish', 'POST', {
        version: agent.version,
        rollback_id: version.id,
      });
      await versions({ ...agent, version: result.agent_version, draft: result.config });
      list.value?.reload();
    },
    '已生成新版本',
    '将以 v' + version.version + ' 替换草稿并发布为新版本。仓库仍引用其原有版本，确认回滚？',
  );
}
const fields = [
  'kind',
  'description',
  'instructions',
  'language',
  'paths',
  'exclude',
  'max_tokens',
  'timeout_seconds',
  'require_evidence',
  'missing',
  'context',
  'rules',
];
function portable(config: Row) {
  return Object.fromEntries(fields.filter((k) => Object.hasOwn(config, k)).map((k) => [k, config[k]]));
}
function download(agent: Row) {
  const file = new Blob([format({ name: agent.name, config: portable(agent.draft) })], {
    type: 'application/json',
  });
  const a = document.createElement('a');
  a.href = URL.createObjectURL(file);
  a.download = 'reviewhub-template.json';
  a.click();
  setTimeout(() => URL.revokeObjectURL(a.href), 1000);
}
function upload() {
  act(async () => {
    const input = file.value?.files?.[0];
    if (!input) return;
    file.value!.value = '';
    if (input.size > 100000) throw new Error('模板超过 100 KB');
    let data;
    try {
      data = JSON.parse(await input.text());
    } catch {
      throw new Error('文件不是有效 JSON');
    }
    if (typeof data?.name !== 'string' || !data.config || typeof data.config !== 'object')
      throw new Error('模板缺少名称或配置');
    const config = portable(data.config);
    for (const k of ['paths', 'exclude', 'context', 'rules'])
      if (
        k in config &&
        (!Array.isArray(config[k]) ||
          config[k].some((v: any) => (k === 'rules' ? !v || typeof v !== 'object' : typeof v !== 'string')))
      )
        throw new Error('模板数组字段格式无效');
    editing.value = { name: data.name, draft: config };
  }, '已载入模板，请重新选择资源版本');
}
</script>
<template>
  <AgentEditor
    v-if="editing"
    :agent="editing"
    @close="
      editing = undefined;
      reloadModels();
    "
  />
  <template v-else>
    <Teleport defer to="#actions" v-if="s.manage">
      <input hidden type="file" accept="application/json" ref="file" @change="upload" />
      <el-button @click="file?.click()">
        <Upload />
        导入模板
      </el-button>
      <el-button @click="editing = {}" type="primary">
        <Plus />
        新建智能体
      </el-button>
    </Teleport>
    <Listing
      ref="list"
      path="/agents"
      :params="{ space_id: s.sid }"
      sort
      search="搜索智能体名称或说明"
      hint="暂无智能体。可新建或导入脱敏模板。"
    >
      <template #tools>
        <el-button v-if="modelError" @click="reloadModels()">重试加载模型</el-button>
      </template>
      <template #default="{ items }">
        <el-table class="records" :data="items" row-key="id">
          <DataColumn label="名称 / 描述" min-width="195" v-slot="{ row: a }">
            <div class="wrap">
              <b>{{ a.name }}</b>
              <p>{{ a.draft.description || a.draft.instructions?.slice(0, 75) }}</p>
            </div>
          </DataColumn>

          <DataColumn label="类型" min-width="125" v-slot="{ row: a }">
            {{ a.builtin ? '内置' : '自建' }} · {{ kinds[a.draft.kind] }}
          </DataColumn>

          <DataColumn v-if="s.company?.managed" label="草稿模型 / 费用" min-width="180" v-slot="{ row: a }">
            <div class="wrap">{{ modelLabel(a.draft) }}</div>
          </DataColumn>

          <DataColumn label="状态" min-width="110" v-slot="{ row: a }">
            {{ a.active ? (a.latest_version_id ? '已发布' : '草稿') : '已停用' }}
          </DataColumn>

          <DataColumn label="版本" min-width="130" v-slot="{ row: a }">
            <el-button class="link" @click="act(() => versions(a))" link type="primary">版本对比</el-button>
          </DataColumn>

          <DataColumn label="操作" min-width="210" v-slot="{ row: a }">
            <template v-if="s.manage">
              <el-button class="link" v-if="!a.builtin && a.active" @click="editing = a" link type="primary"
                >编辑</el-button
              >
              <el-button
                class="link"
                @click="
                  clone = a;
                  name = a.name + ' 副本';
                "
                link
                type="primary"
              >
                复制
              </el-button>
              <el-button
                class="link"
                v-if="!a.builtin"
                @click="toggle(a)"
                link
                :type="a.active ? 'danger' : 'primary'"
              >
                {{ a.active ? '停用' : '启用' }}
              </el-button> </template
            ><el-button class="link" @click="download(a)" link type="primary">
              <Download />
              导出
            </el-button>
          </DataColumn>
        </el-table>
      </template>
    </Listing>
    <p>导出包含草稿说明、指令和规则，排除凭据与资源引用。请在共享前自行核对文本。</p>
    <el-dialog :model-value="!!clone" @close="clone = undefined" title="复制智能体">
      <el-form @submit.prevent="copy" class="stack">
        <label>
          副本名称
          <el-input required v-model="name" />
        </label>
        <el-button :disabled="busy" native-type="submit" type="primary">复制草稿</el-button>
      </el-form>
    </el-dialog>
    <el-dialog :model-value="!!current" @close="current = undefined" title="版本对比" width="780px">
      <div v-if="current" class="stack">
        <div class="row">
          <h2>{{ current.name }}</h2>
          <el-button
            v-if="s.manage && left?.id && !current.builtin && current.active"
            @click="rollback"
            :disabled="busy"
          >
            回滚到 v{{ left.version }}
          </el-button>
        </div>
        <template v-if="history.length">
          <div class="grid">
            <div class="field">
              原版本
              <el-select v-model="left" aria-label="原版本">
                <el-option
                  v-for="v in history"
                  :value="v"
                  :key="v.id"
                  :label="'v' + v.version + ' · ' + time(v.created_at)"
                />
              </el-select>
            </div>
            <div class="field">
              对比版本
              <el-select v-model="right" aria-label="对比版本">
                <el-option :value="{ config: current.draft }" label="当前草稿" />
                <el-option
                  v-for="v in history"
                  :value="v"
                  :key="v.id"
                  :label="'v' + v.version + ' · ' + time(v.created_at)"
                />
              </el-select>
            </div>
          </div>
          <Diff :before="left?.config" :after="right?.config" />
          <el-collapse class="disclosure"
            ><el-collapse-item name="details"
              ><template #title>查看原版本</template>
              <pre>{{ format(left?.config) }}</pre>
            </el-collapse-item></el-collapse
          >
        </template>
        <template v-else>
          <p>尚未发布，当前草稿如下。</p>
          <pre>{{ format(current.draft) }}</pre>
        </template>
      </div>
    </el-dialog>
  </template>
</template>
