<script setup lang="ts">
import DataColumn from '../components/DataColumn.vue';
import { ElTable } from 'element-plus';
import { ref } from 'vue';
import { useRoute } from 'vue-router';
import { api, time, format, useAction } from '../api';
import { useStore } from '../store';
import Listing from '../components/Listing.vue';
const s = useStore(),
  audit = useRoute().path === '/audit',
  scope = ref(''),
  { act, busy } = useAction();
function read(id: string, refresh: () => void) {
  act(async () => {
    await api('/notifications/' + id + '/read', 'POST');
    refresh();
  });
}
</script>
<template>
  <Listing
    :path="audit ? '/audit-events' : '/notifications'"
    :params="{ space_id: scope ? s.sid : null, repo_id: scope === 'repo' ? s.rid : null }"
    search="按操作名筛选"
    sort
    :poll="!audit"
    :hint="audit ? '当前范围内暂无授权审计记录。' : '暂时没有通知。'"
  >
    <template #tools>
      <el-select v-model="scope" aria-label="事件范围">
        <el-option value="" label="全部授权范围" />
        <el-option value="space" v-if="!audit || s.manage || s.space?.role === 'reviewer'" label="当前空间" />
        <el-option value="repo" v-if="s.repo && (!audit || s.can('audit'))" label="当前仓库" />
      </el-select>
    </template>
    <template #default="{ items, refresh }">
      <el-table class="records" :data="items" row-key="id">
        <DataColumn label="时间" min-width="158" v-slot="{ row: r }">
          {{ time(r.created_at) }}
        </DataColumn>

        <DataColumn label="操作" min-width="176" v-slot="{ row: r }">
          <b>{{ r.action }}</b>
          <p class="mono">{{ r.trace_id || r.event_id }}</p>
        </DataColumn>

        <DataColumn label="空间 / 仓库" min-width="168" v-slot="{ row: r }">
          <div class="wrap">
            {{ s.spaces.find((a) => a.id === r.space_id)?.name || r.space_id }}
            <p>{{ s.repos.find((a) => a.id === r.repo_id)?.path || r.repo_id }}</p>
          </div>
        </DataColumn>

        <template v-if="audit">
          <DataColumn label="操作者" min-width="130" v-slot="{ row: r }">
            <div :title="r.user_id">{{ r.user_id?.slice(0, 8) || '系统' }}</div>
          </DataColumn>

          <DataColumn label="脱敏明细" min-width="188" v-slot="{ row: r }">
            <div class="wrap">
              <el-collapse class="disclosure"
                ><el-collapse-item name="details"
                  ><template #title>查看明细</template>
                  <pre>{{ format(r.detail) }}</pre>
                </el-collapse-item></el-collapse
              >
            </div>
          </DataColumn>
        </template>

        <DataColumn v-else label="阅读状态" min-width="130" v-slot="{ row: r }">
          <span v-if="r.read_at">已读 · {{ time(r.read_at) }}</span
          ><el-button v-else class="link" :disabled="busy" @click="read(r.id, refresh)" link type="primary"
            >标为已读</el-button
          >
        </DataColumn>
      </el-table>
    </template>
  </Listing>
</template>
