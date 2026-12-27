<script setup lang="ts">
import DataColumn from '../components/DataColumn.vue';
import { ElTable } from 'element-plus';
import { ref } from 'vue';
import { Plus } from '@lucide/vue';
import { format, type Row } from '../api';
import { useStore } from '../store';
import Listing from '../components/Listing.vue';
import InstanceForm from '../components/InstanceForm.vue';
const s = useStore(),
  list = ref<InstanceType<typeof Listing>>(),
  editing = ref<Row>(),
  open = ref(false);
function canUpdate(row: Row) {
  return s.provider(row.provider)?.enabled && s.manage && row.owner_id === s.user?.id;
}
function edit(row?: Row) {
  editing.value = row;
  open.value = true;
}
</script>
<template>
  <Teleport defer to="#actions">
    <el-button v-if="s.manage" @click="edit()" type="primary">
      <Plus />
      添加实例
    </el-button>
  </Teleport>
  <Listing
    ref="list"
    path="/git-instances"
    :params="{ space_id: s.sid }"
    search="搜索实例地址"
    hint="暂无实例，请由空间管理员配置访问凭据。"
  >
    <template #default="{ items }">
      <el-table class="records" :data="items" row-key="id">
        <DataColumn label="平台 / 版本" min-width="148" v-slot="{ row: i }">
          {{ s.provider(i.provider)?.label || i.provider }} · {{ i.api_version }}
        </DataColumn>

        <DataColumn label="实例地址与 ID" min-width="130" v-slot="{ row: i }">
          {{ i.base_url }}
          <div class="mono">{{ i.id }}</div>
        </DataColumn>

        <DataColumn label="能力探测" min-width="130" v-slot="{ row: i }">
          <div class="wrap">
            <p v-if="!s.provider(i.provider)?.enabled">平台未启用</p>
            <p v-else-if="!s.provider(i.provider)?.remote_status">仅本地报告</p>
            <el-collapse class="disclosure"
              ><el-collapse-item name="details"
                ><template #title>查看能力</template>
                <pre>{{ format(i.capabilities) }}</pre>
              </el-collapse-item></el-collapse
            >
          </div>
        </DataColumn>

        <DataColumn label="操作" min-width="189" v-slot="{ row: i }">
          <el-button class="link" v-if="canUpdate(i)" @click="edit(i)" link type="primary">更新令牌</el-button
          ><span v-else>只读</span>
        </DataColumn>
      </el-table>
    </template>
  </Listing>
  <el-dialog v-model="open" destroy-on-close :title="editing ? '更新令牌' : '添加 Git 实例'">
    <InstanceForm
      :existing="editing"
      @saved="
        open = false;
        list?.reload();
      "
    />
  </el-dialog>
</template>
