<script setup lang="ts">
import { computed, ref } from 'vue';
import { byok, catalog, modelFee, selection, reportOnly } from '../saas';
import { api, all, kinds, format, label, useAction, useLoad, type Row } from '../api';
import { clone } from '../policy';
import { useStore } from '../store';
import State from './State.vue';
import Badge from './Badge.vue';
const props = defineProps<{ agent: Row }>(),
  emit = defineEmits(['close']);
const s = useStore(),
  { act, busy } = useAction();
const step = ref(0),
  steps = ['基础信息', '模型与指令', '知识与工具', '规则与输出', '试运行', '发布'];
const agent = ref(clone(props.agent));
const name = ref<string>(agent.value.name || ''),
  draft = ref<Row>({
    kind: 'quality',
    description: '',
    instructions: '',
    language: '中文',
    model_id: null,
    platform_model_id: null,
    knowledge_ids: [],
    tool_ids: [],
    paths: [],
    exclude: [],
    max_tokens: 1024,
    timeout_seconds: 30,
    require_evidence: true,
    missing: 'ERROR',
    context: ['diff'],
    rules: [],
    ...agent.value.draft,
  });
const { data, error, load, loading } = useLoad(async () => {
  const paths = ['models', 'knowledge-bases', 'documents', 'tools'];
  const [[models, kb, docs, tools], choices] = await Promise.all([
    Promise.all(paths.map((p) => all('/' + p, { space_id: s.sid }))),
    catalog(s.sid),
  ]);
  return { models, knowledge: [...kb, ...docs], tools, choices };
});
const modelChoice = computed({
  get: () =>
    draft.value.model_id
      ? 'own:' + draft.value.model_id
      : draft.value.platform_model_id
        ? 'platform:' + draft.value.platform_model_id
        : '',
  set: (value: string) => {
    draft.value.model_id = value.startsWith('own:') ? value.slice(4) : null;
    draft.value.platform_model_id = value.startsWith('platform:') ? value.slice(9) : null;
  },
});
const selected = computed(() =>
  data.value ? selection(data.value.choices, data.value.models, draft.value) : undefined,
);
const reports = computed(() => reportOnly(draft.value.kind));
const sample = ref(''),
  sha = ref(''),
  rid = ref(''),
  result = ref<Row>(),
  published = ref<Row>(),
  tested = ref(''),
  saved = ref('');
function serialize() {
  return JSON.stringify({ name: name.value, draft: draft.value });
}
const initial = serialize();
async function save() {
  if (!name.value.trim()) throw new Error('请填写智能体名称');
  const body = { name: name.value.trim(), draft: draft.value };
  agent.value = agent.value.id
    ? await api('/agents/' + agent.value.id + '/draft', 'PATCH', { ...body, version: agent.value.version })
    : await api('/agents', 'POST', { ...body, space_id: s.sid });
  saved.value = serialize();
}
function test() {
  act(async () => {
    if (saved.value !== serialize()) await save();
    result.value = await api(
      '/agents/' + agent.value.id + '/test',
      'POST',
      rid.value ? { repo_id: rid.value, sha: sha.value.trim() } : { sample: sample.value },
    );
    tested.value = saved.value;
  });
}
function publish() {
  act(
    async () => {
      if (saved.value !== serialize()) await save();
      published.value = await api('/agents/' + agent.value.id + '/publish', 'POST', {
        version: agent.value.version,
      });
    },
    '已生成不可变版本',
    '确认发布当前草稿？现有仓库保持原有绑定。',
  );
}
function close() {
  act(
    async () => emit('close'),
    '',
    !published.value && serialize() !== (saved.value || initial) ? '存在未保存的更改，确认离开？' : '',
  );
}
function resourceName(v: Row) {
  return (
    v.name +
    ' · v' +
    v.version +
    ' · ' +
    (v.repo_id ? s.repos.find((r) => r.id === v.repo_id)?.path || v.repo_id : '空间') +
    (v.active ? '' : '（已停用）')
  );
}
</script>
<template>
  <div class="stack">
    <div class="bar">
      <h2>{{ name || '新建智能体' }}</h2>
      <el-button @click="close" :disabled="busy">返回智能体库</el-button>
    </div>
    <el-steps class="steps" :active="step" finish-status="success" align-center
      ><el-step v-for="(n, i) in steps" :key="n" :title="n"
    /></el-steps>
    <State :loading="loading" :error="error" @retry="load()">
      <el-form class="panel stack" v-if="data" :disabled="busy" @submit.prevent>
        <template v-if="step === 0">
          <h2>基础信息</h2>
          <p>当前空间 {{ s.space?.name }} · 空间成员可见 · 负责人 {{ agent.owner_id || s.user?.email }}</p>
          <div class="grid">
            <label>
              智能体名称
              <el-input required v-model="name" placeholder="为评审职责命名" />
            </label>
            <div class="field">
              评审类型
              <el-select v-model="draft.kind" aria-label="评审类型">
                <el-option v-for="(n, k) in kinds" :key="k" :value="k" :label="n" />
              </el-select>
            </div>
          </div>
          <label>
            说明
            <el-input
              v-model="draft.description"
              placeholder="说明适用范围与评审目标"
              type="textarea"
              :rows="3"
            />
          </label>
        </template>
        <template v-else-if="step === 1">
          <h2>模型与指令</h2>
          <div class="grid">
            <div class="field">
              模型版本
              <el-select v-model="modelChoice" aria-label="模型版本">
                <el-option
                  value=""
                  :label="
                    reports
                      ? '不调用模型'
                      : data.choices.managed
                        ? '跟随平台默认模型'
                        : '默认配置（受部署限制）'
                  "
                />
                <optgroup
                  v-if="!reports && data.choices.entitled && data.choices.items.length"
                  label="平台模型"
                >
                  <el-option
                    v-for="m in data.choices.items"
                    :key="m.id"
                    :value="'platform:' + m.id"
                    :label="m.name + ' · ' + m.model + ' · ' + modelFee(data.choices, m)"
                  />
                </optgroup>
                <optgroup
                  v-if="!reports && byok(data.choices) && data.models.length"
                  :label="data.choices.managed ? '自带模型' : '空间模型'"
                >
                  <el-option
                    v-for="v in data.models"
                    :disabled="!v.active"
                    :key="v.id"
                    :value="'own:' + v.id"
                    :label="resourceName(v)"
                  />
                </optgroup>
              </el-select>
            </div>
            <label>
              输出语言
              <el-input v-model="draft.language" />
            </label>
            <label>
              令牌预算（64–4096）
              <el-input type="number" min="64" max="4096" v-model.number="draft.max_tokens" />
            </label>
            <label>
              超时秒数（1–45）
              <el-input type="number" min="1" max="45" v-model.number="draft.timeout_seconds" />
            </label>
          </div>
          <p v-if="!reports && data.choices.managed">
            自带模型 ·
            {{
              byok(data.choices) ? '已授权，费用由模型服务商收取' : '未授权'
            }}。私有上下文还需满足部署和仓库授权。
          </p>
          <label>
            评审指令
            <el-input :rows="6" v-model="draft.instructions" type="textarea" />
          </label>
          <p v-pre>仅允许 {{ sha }} 和 {{ language }} 变量。生产环境默认不允许发送私有内容。</p>
          <div class="row">
            上下文来源
            <el-checkbox-group v-model="draft.context"
              ><el-checkbox
                v-for="(n, k) in { diff: '代码变更', reports: '已有报告', knowledge: '知识片段' }"
                :key="k"
                :value="k"
              >
                {{ n }}</el-checkbox
              ></el-checkbox-group
            >
          </div>
        </template>
        <template v-else-if="step === 2">
          <h2>知识与工具</h2>
          <p>只读引用现有版本。受限资源只能在指定仓库中使用。模型地址由部署管理，内网使用请先核对网关。</p>
          <div class="field">
            知识库与文档
            <el-select
              v-model="draft.knowledge_ids"
              multiple
              filterable
              placeholder="选择固定版本"
              aria-label="知识库与文档"
            >
              <el-option
                v-for="v in data.knowledge"
                :label="resourceName(v)"
                :disabled="!v.active"
                :value="v.id"
                :key="v.id"
              />
            </el-select>
          </div>
          <div class="field">
            工具报告
            <el-select
              v-model="draft.tool_ids"
              multiple
              filterable
              placeholder="选择已授权报告"
              aria-label="工具报告"
            >
              <el-option
                v-for="v in data.tools"
                :label="resourceName(v)"
                :disabled="!v.active"
                :value="v.id"
                :key="v.id"
              />
            </el-select>
          </div>
          <router-link to="/resources" target="_blank">在新窗口管理资源 ↗</router-link>
          <el-button @click="load()">刷新可选版本</el-button>
        </template>
        <template v-else-if="step === 3">
          <h2>规则与输出</h2>
          <div class="grid">
            <div class="field">
              适用路径
              <el-select
                multiple
                filterable
                allow-create
                default-first-option
                v-model="draft.paths"
                placeholder="输入路径或通配符后回车"
                aria-label="适用路径"
              />
            </div>
            <div class="field">
              排除路径
              <el-select
                multiple
                filterable
                allow-create
                default-first-option
                v-model="draft.exclude"
                placeholder="输入路径或通配符后回车"
                aria-label="排除路径"
              />
            </div>
            <div class="field">
              缺少输入
              <el-select v-model="draft.missing" aria-label="缺少输入">
                <el-option value="ERROR" label="标记异常" />
                <el-option value="REVIEW" label="交人工复核" />
              </el-select>
            </div>
            <el-checkbox v-model="draft.require_evidence"> 要求可定位的证据</el-checkbox>
          </div>
          <p>输出必须包含原始结论、摘要、证据与建议。报告规则按字段值匹配。</p>
          <div class="row" v-for="(r, i) in draft.rules" :key="i">
            <label class="grow">
              报告字段
              <el-input v-model="r.field" />
            </label>
            <label class="grow">
              等于
              <el-input v-model="r.equals" />
            </label>
            <div class="field">
              结论
              <el-select v-model="r.decision" aria-label="结论">
                <el-option v-for="d in ['PASS', 'REVIEW', 'FAIL']" :value="d" :key="d" :label="label(d)" />
              </el-select>
            </div>
            <el-button class="link" @click="draft.rules.splice(i, 1)" link type="danger">移除</el-button>
          </div>
          <el-button
            :disabled="draft.rules.length >= 64"
            @click="draft.rules.push({ field: '', equals: '', decision: 'REVIEW' })"
          >
            添加规则
          </el-button>
        </template>
        <template v-else-if="step === 4">
          <h2>试运行</h2>
          <el-alert class="notice" :closable="false" show-icon type="info"
            >试运行会先保存草稿并调用配置的资源，不会向 Git 写入评论。</el-alert
          >
          <div class="field">
            输入来源
            <el-select v-model="rid" aria-label="输入来源">
              <el-option value="" label="脱敏样本" />
              <el-option v-for="r in s.repos" :value="r.id" :key="r.id" :label="r.path" />
            </el-select>
          </div>
          <label v-if="rid">
            完整提交 SHA
            <el-input v-model="sha" />
          </label>
          <label v-else>
            脱敏样本
            <el-input v-model="sample" :rows="6" type="textarea" />
          </label>
          <el-button
            @click="test"
            :disabled="!!selected?.error || !(rid ? sha.trim() : sample.trim()) || busy"
          >
            执行试运行
          </el-button>
          <template v-if="result">
            <div class="row">
              <Badge :value="result.decision" />
              {{ result.summary }} · {{ result.duration_ms }} ms
            </div>
            <pre>{{ format(result) }}</pre>
          </template>
        </template>
        <template v-else>
          <h2>{{ published ? '版本已发布' : '确认发布' }}</h2>
          <template v-if="!published">
            <el-alert
              class="notice"
              v-if="!result || tested !== serialize()"
              :closable="false"
              show-icon
              type="warning"
            >
              当前草稿尚未完成试运行，可返回上一步验证。
            </el-alert>
            <div v-else class="row">
              最近试运行
              <Badge :value="result.decision" />
              {{ result.summary }}
            </div>
            <pre>{{ format(draft) }}</pre>
            <p>将生成不可变版本。仓库需在三阶段策略中手动切换，保存后才会生效。</p>
          </template>
          <template v-else>
            <el-alert class="notice" :closable="false" show-icon type="info"
              >{{ name }} · v{{ published.version }} 已发布</el-alert
            >
            <h3>引用该智能体的可见仓库</h3>
            <div v-for="id in published.affected_repos" :key="id">
              {{ s.repos.find((r) => r.id === id)?.path || id }}
            </div>
            <p v-if="!published.affected_repos.length">暂无引用，可在仓库策略中添加此版本。</p>
            <router-link v-if="s.can('manage')" to="/policy">配置仓库策略 →</router-link>
          </template>
        </template>
        <el-alert
          v-if="selected && [1, 4, 5].includes(step) && !published"
          :type="!!selected.error ? 'warning' : 'info'"
          role="note"
          class="notice with-actions"
          show-icon
          :closable="false"
          ><template #title
            ><span class="row"
              ><template v-if="selected.error">{{ selected.error }} 请在「模型与指令」检查配置。</template>
              <template v-else>
                {{ selected.description }}
                <span v-if="selected.private != null">
                  · {{ selected.private ? '模型允许私有上下文' : '模型禁止私有上下文' }}
                </span>
                <span
                  v-if="
                    !reports &&
                    data.choices.managed &&
                    data.choices.billing_mode === 'metered' &&
                    !draft.model_id
                  "
                >
                  · 试运行也会计费
                </span>
              </template></span
            ></template
          ></el-alert
        >
      </el-form>
      <div class="bar" v-if="!published">
        <el-button :disabled="busy || step === 0" @click="step--">上一步</el-button>
        <div class="row">
          <el-button :disabled="busy || !name.trim()" @click="act(save, '草稿已保存')">保存草稿</el-button>
          <el-button v-if="step < 5" :disabled="busy || !name.trim()" @click="step++" type="primary">
            下一步
          </el-button>
          <el-button v-else :disabled="busy || !!selected?.error" @click="publish" type="primary">
            确认发布
          </el-button>
        </div>
      </div>
    </State>
  </div>
</template>
