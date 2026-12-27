<script setup lang="ts">
import DataColumn from '../components/DataColumn.vue';
import { ElTable } from 'element-plus';
import { ref } from 'vue';
import { Plus } from '@lucide/vue';
import { api, useAction, type Row } from '../api';
import { money, yuan, parseFen } from '../saas';
import Listing from '../components/Listing.vue';
const list = ref<InstanceType<typeof Listing>>(),
  form = ref<Row>(),
  key = ref(''),
  { act, busy } = useAction();
function edit(m?: Row) {
  key.value = '';
  form.value = {
    id: m?.id,
    version: m?.version,
    name: m?.name || '',
    model: m?.model || '',
    base_url: m?.base_url || '',
    price: m ? yuan(m.unit_price_fen) : '',
    allow_private: m?.allow_private ?? false,
    enabled: m?.enabled ?? false,
    is_default: m?.is_default ?? false,
  };
}
function save() {
  act(
    async () => {
      const { id, price, ...fields } = form.value!;
      const body = { ...fields, unit_price_fen: parseFen(price), api_key: key.value.trim() || undefined };
      key.value = '';
      await api('/system/platform-models' + (id ? '/' + id : ''), id ? 'PUT' : 'POST', body);
      form.value = undefined;
      list.value?.reload();
    },
    '平台模型已保存',
    form.value?.allow_private ? '确认允许此网关接收私有上下文？请先核对网关和授权。' : '',
  );
}
</script>
<template>
  <Listing ref="list" path="/system/platform-models" hint="暂无平台模型。请添加可信网关并指定默认模型。">
    <template #tools>
      <el-button @click="edit()" type="primary">
        <Plus />
        新增平台模型
      </el-button>
    </template>
    <template #default="{ items }">
      <el-table class="records" :data="items" row-key="id">
        <DataColumn label="模型 / 标识" min-width="165" v-slot="{ row: m }">
          <div class="wrap">
            <b>{{ m.name }}</b>
            <p>{{ m.model }}</p>
          </div>
        </DataColumn>

        <DataColumn label="网关 / 凭据" min-width="215" v-slot="{ row: m }">
          <div class="wrap">
            {{ m.base_url }}
            <p>{{ m.configured ? '已配置密钥' : '未配置密钥' }}</p>
          </div>
        </DataColumn>

        <DataColumn label="单价 / 评审项" min-width="123" v-slot="{ row: m }">
          {{ money(m.unit_price_fen) }}
        </DataColumn>

        <DataColumn label="私有上下文" min-width="98" v-slot="{ row: m }">
          {{ m.allow_private ? '允许' : '禁止' }}
        </DataColumn>

        <DataColumn label="状态" min-width="110" v-slot="{ row: m }">
          {{ m.enabled ? '启用' : '停用' }}
          <el-tag v-if="m.is_default" class="badge" data-kind="PASS" :disable-transitions="true">默认</el-tag>
        </DataColumn>

        <DataColumn label="操作" min-width="160" v-slot="{ row: m }">
          <el-button class="link" @click="edit(m)" link type="primary">编辑模型</el-button>
        </DataColumn>
      </el-table>
    </template>
  </Listing>
  <el-dialog
    :model-value="!!form"
    @close="
      form = undefined;
      key = '';
    "
    :title="form?.id ? '编辑平台模型' : '新增平台模型'"
  >
    <el-form v-if="form" class="stack" @submit.prevent="save">
      <div class="grid">
        <label>
          展示名称
          <el-input maxlength="80" required v-model.trim="form.name" />
        </label>
        <label>
          模型标识
          <el-input maxlength="128" required v-model.trim="form.model" />
        </label>
      </div>
      <label>
        模型网关地址
        <el-input
          type="url"
          required
          maxlength="1024"
          v-model.trim="form.base_url"
          placeholder="https://example.com/v1"
        />
      </label>
      <p>请填写部署允许的完整根地址。更换网关时须重新提供该地址的凭据。</p>
      <label>
        API 密钥
        <el-input
          type="password"
          autocomplete="new-password"
          v-model="key"
          placeholder="仅写入，修改时留空保留"
        />
      </label>
      <label>
        按量单价（元 / 成功评审项）
        <el-input required inputmode="decimal" v-model="form.price" maxlength="10" />
      </label>
      <div class="row">
        <el-checkbox v-model="form.enabled" @change="!form.enabled && (form.is_default = false)">
          启用模型</el-checkbox
        >
        <el-checkbox v-model="form.is_default" :disabled="!form.enabled"> 设为默认</el-checkbox>
        <el-checkbox v-model="form.allow_private"> 允许私有上下文</el-checkbox>
      </div>
      <p>设为默认会替换原默认项。未指定模型的智能体将跟随平台默认项。停用可能导致已绑定的评审无法运行。</p>
      <el-button :disabled="busy" native-type="submit" type="primary">保存模型</el-button>
    </el-form>
  </el-dialog>
</template>
