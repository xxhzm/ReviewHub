<script setup lang="ts">
import DataColumn from '../components/DataColumn.vue';
import { ElTable } from 'element-plus';
import { ref } from 'vue';
import Stages from '../components/Stages.vue';
import { useRouter } from 'vue-router';
import { Plus } from '@lucide/vue';
import { useStore } from '../store';
import { time, label, useAction, type Row } from '../api';
import Listing from '../components/Listing.vue';
import Badge from '../components/Badge.vue';
const s = useStore(),
  router = useRouter(),
  { act } = useAction();
const expanded = ref('');
function visit(r: Row, path: string) {
  act(async () => {
    await s.refresh(s.sid, r.id);
    if (s.rid !== r.id) throw new Error('仓库授权已变化');
    await router.push(path);
  });
}
</script>
<template>
  <Teleport defer to="#actions">
    <el-button to="/instances" tag="router-link">Git 实例</el-button>
    <el-button v-if="s.canConnect" type="primary" to="/connect" tag="router-link">
      <Plus />
      接入仓库
    </el-button>
  </Teleport>
  <Listing
    path="/repos"
    :params="{ space_id: s.sid }"
    search="搜索仓库路径"
    :statuses="['active', 'pending', 'paused', 'detached']"
    hint="暂无可见仓库。请接入仓库或联系仓库管理员授权。"
  >
    <template #default="{ items }">
      <el-table class="records" :data="items" row-key="id">
        <DataColumn label="仓库 / 平台" min-width="168" v-slot="{ row: r }">
          <el-button class="link" @click="visit(r, '/runs')" link type="primary">{{ r.path }}</el-button>
          <p>{{ s.provider(r.provider)?.label || r.provider }} · {{ r.base_url }}</p>
        </DataColumn>

        <DataColumn label="模式" min-width="80" v-slot="{ row: r }">
          {{ s.personal ? '个人空间' : label(r.mode) }}
          <p v-if="s.provider(r.provider)?.remote_status === false">仅本地报告</p>
        </DataColumn>

        <DataColumn label="默认分支" min-width="95" v-slot="{ row: r }">
          <code>{{ r.default_branch }}</code>
        </DataColumn>

        <DataColumn label="连接健康" min-width="158" v-slot="{ row: r }">
          <div class="wrap">
            <Badge :value="r.status" />
            <p>{{ r.last_error || (r.verified_at ? '已有验签记录' : '尚未验签') }}</p>
          </div>
        </DataColumn>

        <DataColumn label="智能体" min-width="130" v-slot="{ row: r }">
          <el-button
            class="link"
            :aria-expanded="expanded === r.id"
            @click="expanded = expanded === r.id ? '' : r.id"
            link
            type="primary"
          >
            {{ expanded === r.id ? '收起' : '查看阶段' }} </el-button><Stages
            :commit-only="!s.provider(r.provider)?.pull_requests"
            v-if="expanded === r.id"
            :repo-id="r.id"
            :space-id="s.sid"
          />
        </DataColumn>

        <DataColumn label="最后事件" min-width="155" v-slot="{ row: r }">
          {{ time(r.last_event_at) }}
        </DataColumn>

        <DataColumn label="管理" min-width="170" v-slot="{ row: r }">
          <el-button class="link" @click="visit(r, '/policy')" link type="primary">阶段策略</el-button
          ><el-button class="link" @click="visit(r, '/events')" link type="primary">钩子与设置</el-button>
        </DataColumn>
      </el-table>
    </template>
  </Listing>
</template>
