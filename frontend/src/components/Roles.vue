<script setup lang="ts">
import DataColumn from './DataColumn.vue';
import { ElTable } from 'element-plus';
import { ref } from 'vue';
import { api, label, useAction, useLoad, type Row } from '../api';
import { useStore } from '../store';
import State from './State.vue';
const s = useStore(),
  permissions: Record<string, string> = {
    view: '查看',
    manage: '管理',
    connect: '接入',
    invite: '授权',
    request: '申请',
    approve: '审批',
    merge: '合并',
    audit: '审计',
    owner: '所有权',
  };
const editable = s.can('owner') && s.repo?.mode === 'team';
const roles = ref<Row[]>([]),
  { busy, act } = useAction();
const { loading, error, load, data } = useLoad(async () => {
  const v = await api(s.base + '/roles');
  roles.value = v.items;
  return v;
});
function save(row: Row) {
  act(
    async () => {
      await api(s.base + '/roles', 'PUT', {
        version: data.value?.version,
        role: row.role,
        permissions: row.permissions,
      });
      await load();
      await s.refresh();
    },
    '角色矩阵已更新',
    '确认更新' + label(row.role) + '的权限？该角色所有成员都会受影响，其他行未保存的更改将重置。',
  );
}
</script>
<template>
  <el-card class="panel stack" shadow="never">
    <p>每次保存一个角色。仅团队仓库所有者可调整，查看权限和所有权固定。</p>
    <State :error="error" :loading="loading" @retry="load()">
      <div class="scroll">
        <el-table class="records" :data="roles" row-key="role">
          <DataColumn label="角色" min-width="100" v-slot="{ row: r }">
            {{ label(r.role) }}
          </DataColumn>

          <DataColumn
            v-for="(name, key) in permissions"
            :key="key"
            :label="name"
            min-width="86"
            v-slot="{ row: r }"
          >
            <el-checkbox-group v-model="r.permissions"
              ><el-checkbox
                :aria-label="label(r.role) + ' ' + name"
                :disabled="
                  !editable ||
                  r.role === 'owner' ||
                  key === 'owner' ||
                  key === 'view' ||
                  (key === 'invite' && r.role !== 'admin')
                "
                :value="key"
            /></el-checkbox-group>
          </DataColumn>

          <DataColumn v-if="editable" label="操作" min-width="100" v-slot="{ row: r }">
            <el-button
              class="link"
              :disabled="busy"
              v-if="r.role !== 'owner'"
              @click="save(r)"
              link
              type="primary"
            >
              保存本行
            </el-button>
          </DataColumn>
        </el-table>
      </div>
    </State>
  </el-card>
</template>
