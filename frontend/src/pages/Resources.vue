<script setup lang="ts">
import DataColumn from '../components/DataColumn.vue';
import { ElTable } from 'element-plus';
import { ref, computed } from 'vue';
import { byok, catalog, modelFee } from '../saas';
import { Plus } from '@lucide/vue';
import { api, useAction, useLoad, format, kinds, time, type Row } from '../api';
import { useStore } from '../store';
import Listing from '../components/Listing.vue';
import State from '../components/State.vue';
import { clone } from '../policy';
const tabs: Record<string, string> = {
  models: '模型',
  tools: '只读报告',
  'knowledge-bases': '知识库',
  documents: '规范文档',
};
const s = useStore(),
  tab = ref('models'),
  { act, busy } = useAction(),
  list = ref<InstanceType<typeof Listing>>();
const form = ref<Row>(),
  secret = ref(''),
  entries = ref('');
const {
  data: choices,
  loading: fetching,
  error: catalogError,
  load: reloadCatalog,
} = useLoad(() => catalog(s.sid));
const canAdd = computed(() => tab.value !== 'models' || (choices.value && byok(choices.value)));
const {
  data: repos,
  error,
  loading,
  load,
} = useLoad(async () => {
  const allowed = [];
  if (s.manage)
    for (let n = 0; n < s.repos.length; n += 5) {
      const group = s.repos.slice(n, n + 5);
      const permissions = await Promise.all(
        group.map((r) => api('/repos/' + r.id + '/effective-permissions')),
      );
      allowed.push(...group.filter((_, i) => permissions[i].permissions.includes('manage')));
    }
  return allowed;
});
function edit(row?: Row) {
  secret.value = '';
  entries.value = format(row?.config?.entries || []);
  form.value = {
    name: row?.name || '',
    repo_id: row?.repo_id || '',
    config: row
      ? clone(row.config)
      : tab.value === 'models'
        ? { model: '', allow_private: false }
        : tab.value === 'tools'
          ? { kind: 'license', sha: '' }
          : { text: '' },
  };
}
function save() {
  act(
    async () => {
      const f = form.value!;
      if (tab.value === 'tools') {
        try {
          f.config.entries = JSON.parse(entries.value);
        } catch {
          throw new Error('报告内容不是有效 JSON');
        }
        if (!Array.isArray(f.config.entries) || f.config.entries.length > 500)
          throw new Error('请提供不超过 500 个条目的 JSON 数组');
      }
      const body = {
        space_id: s.sid,
        name: f.name.trim(),
        repo_id: f.repo_id || undefined,
        config:
          tab.value === 'models'
            ? { ...f.config, base_url: f.config.base_url?.trim() || undefined }
            : f.config,
        api_key: secret.value || undefined,
      };
      secret.value = '';
      await api('/' + tab.value, 'POST', body);
      form.value = undefined;
      list.value?.reload();
    },
    '新版本已创建',
    form.value?.config.allow_private ? '仅对可信网关授权。确认允许发送私有仓库上下文？' : '',
  );
}
function action(r: Row, op: string) {
  act(
    async () => {
      const result = await api('/' + tab.value + '/' + r.id + '/' + op, 'POST', {});
      if (op === 'test' && !result.ok) throw new Error('测试失败，请检查资源状态和网关配置。');
      if (op === 'disable') list.value?.reload();
    },
    op === 'disable' ? '已停用' : tab.value === 'models' ? '模型网关连接成功' : '资源状态有效',
    op === 'disable' ? '停用后，引用该版本的评审可能无法执行并导致原有审批失效。确认停用？' : '',
  );
}
</script>
<template>
  <el-tabs v-model="tab" class="tabs">
    <el-tab-pane v-for="(name, key) in tabs" :key="key" :name="key" :label="name" />
  </el-tabs>
  <State v-if="tab === 'models'" :loading="fetching" :error="catalogError" @retry="reloadCatalog()">
    <el-card v-if="choices?.managed" class="panel stack" shadow="never">
      <div class="bar">
        <h2>平台模型</h2>
        <router-link to="/company">{{ s.personal ? '查看个人用量' : '查看企业权益' }} →</router-link>
      </div>
      <el-alert class="notice" v-if="!choices.entitled" :closable="false" show-icon type="warning"
        >当前空间暂无有效权益，暂不可调用模型。</el-alert
      >
      <template v-else>
        <p>
          每个智能体可独立选择模型。按量模式按成功的评审项扣费，试运行也会计费。私有上下文还需满足部署和仓库授权。
        </p>
        <div class="bar" v-for="m in choices.items" :key="m.id">
          <div>
            <b>{{ m.name }}</b>
            <el-tag class="badge" v-if="m.is_default" :disable-transitions="true">默认</el-tag>
            <small>{{ m.model }}</small>
          </div>
          <span>
            {{ modelFee(choices, m) }} · {{ m.allow_private ? '允许私有上下文' : '禁止私有上下文' }}
          </span>
        </div>
        <p v-if="!choices.items.length">暂无可用平台模型，请联系平台管理员。</p>
      </template>
      <h2>{{ s.personal ? '个人自带模型' : '企业自带模型' }}</h2>
      <p>
        {{
          canAdd ? '使用自己的密钥，费用由模型服务商收取，平台不扣费。' : '当前权益不允许新增或使用自带模型。'
        }}
      </p>
    </el-card>
  </State>
  <State :loading="loading" :error="error" @retry="load()">
    <Listing
      :key="tab"
      ref="list"
      :path="'/' + tab"
      :params="{ space_id: s.sid }"
      search="按名称或内容搜索"
      sort
      :hint="'暂无可见' + tabs[tab] + '，请由空间管理员添加。'"
    >
      <template #tools>
        <el-button v-if="s.manage && canAdd" @click="edit()" type="primary">
          <Plus />
          新增{{ tabs[tab] }}
        </el-button>
      </template>
      <template #default="{ items }">
        <el-table class="records" :data="items" row-key="id">
          <DataColumn label="名称 / 版本" min-width="170" v-slot="{ row: r }">
            <div class="wrap">
              <b>{{ r.name }} · v{{ r.version }}</b>
              <el-collapse class="disclosure"
                ><el-collapse-item name="details"
                  ><template #title>查看配置</template>
                  <pre>{{ format(r.config) }}</pre>
                </el-collapse-item></el-collapse
              >
            </div>
          </DataColumn>

          <DataColumn label="可用范围" min-width="152" v-slot="{ row: r }">
            {{ s.repos.find((a) => a.id === r.repo_id)?.path || r.repo_id || '当前空间' }}
          </DataColumn>

          <DataColumn label="状态" min-width="110" v-slot="{ row: r }">
            {{ r.active ? (canAdd ? '可用' : '无使用权益') : '已停用' }}
          </DataColumn>

          <DataColumn label="创建时间" min-width="165" v-slot="{ row: r }">
            {{ time(r.created_at) }}
          </DataColumn>

          <DataColumn label="操作" min-width="148" v-slot="{ row: r }">
            <template v-if="s.manage && (!r.repo_id || repos?.some((repo) => repo.id === r.repo_id))"
              ><el-button v-if="canAdd" class="link" @click="edit(r)" link type="primary"
                >创建新版本</el-button
              ><template v-if="r.active">
                <el-button
                  v-if="canAdd"
                  :disabled="busy"
                  class="link"
                  @click="action(r, 'test')"
                  link
                  type="primary"
                >
                  {{ tab === 'models' ? '测试连接' : '检测状态' }}
                </el-button>
                <el-button class="link" :disabled="busy" @click="action(r, 'disable')" link type="danger"
                  >停用</el-button
                >
              </template></template
            ><template v-else>只读</template>
          </DataColumn>
        </el-table>
      </template>
    </Listing>
  </State>
  <el-dialog
    :model-value="!!form"
    @close="
      form = undefined;
      secret = '';
    "
    :title="'添加' + tabs[tab] + '版本'"
  >
    <el-form class="stack" v-if="form" @submit.prevent="save">
      <label>
        资源名称
        <el-input required v-model="form.name" placeholder="同名保存将生成新版本" />
      </label>
      <div class="field">
        可用范围
        <el-select v-model="form.repo_id" aria-label="可用范围">
          <el-option value="" :label="tab === 'tools' ? '必须指定仓库' : '在当前空间共享'" />
          <el-option v-for="r in repos" :value="r.id" :key="r.id" :label="r.path" />
        </el-select>
      </div>
      <template v-if="tab === 'models'">
        <label>
          模型标识
          <el-input required v-model="form.config.model" maxlength="128" />
        </label>
        <label>
          模型网关地址
          <el-input
            type="url"
            maxlength="1024"
            v-model.trim="form.config.base_url"
            placeholder="留空使用部署网关"
          />
        </label>
        <label>
          API 密钥
          <el-input
            type="password"
            v-model="secret"
            autocomplete="new-password"
            :required="choices?.managed"
            :placeholder="
              choices?.managed ? '每个版本均需提供自己的密钥' : '留空使用部署配置，不沿用旧版本密钥'
            "
          />
        </label>
        <el-checkbox v-model="form.config.allow_private"> 允许发送私有上下文</el-checkbox>
        <p>
          仅限部署允许的可信网关根地址（含
          /v1）。仓库评审需允许发送私有上下文，请先确认网关可信。未勾选时只能使用脱敏样本试运行。
        </p>
      </template>
      <template v-else-if="tab === 'tools'">
        <div class="field">
          报告类型
          <el-select v-model="form.config.kind" aria-label="报告类型">
            <el-option v-for="(name, k) in kinds" :key="k" :value="k" :label="name" />
          </el-select>
        </div>
        <label>
          提交 SHA
          <el-input required v-model="form.config.sha" pattern="[0-9a-fA-F]{40}|[0-9a-fA-F]{64}" />
        </label>
        <label>
          已有报告条目（JSON 数组）
          <el-input :rows="7" v-model="entries" required type="textarea" />
        </label>
        <p>
          仅上传已授权、已脱敏的报告。许可证条目应包含 source、entry、name、version、path、license 和 clause。
        </p>
      </template>
      <label v-else>
        规范正文
        <el-input :rows="9" required v-model="form.config.text" type="textarea" />
      </label>
      <el-button :disabled="busy || (tab === 'tools' && !form.repo_id)" native-type="submit" type="primary"
        >保存版本</el-button
      >
    </el-form>
  </el-dialog>
</template>
