<script setup lang="ts">
import { CircleCheck, CircleAlert } from '@lucide/vue';
import { format, type Row, type GitProvider } from '../api';
import Protection from './Protection.vue';
defineProps<{ data: Row; profile?: GitProvider }>();
const names = {
  read: '读取仓库',
  hooks: '管理钩子',
  pull_requests: '拉取请求',
  pull_comment: '写评论',
  status: '写检查',
};
</script>
<template>
  <div class="stack">
    <div class="row">
      <span class="row" v-for="(name, key) in names" :key="key">
        <template
          v-if="
            (key === 'status' && !profile?.remote_status) ||
            ((key === 'pull_requests' || key === 'pull_comment') && !profile?.pull_requests)
          "
        >
          {{ name }} · 不适用
        </template>
        <template v-else>
          <CircleCheck v-if="data.permissions?.[key]" class="selected" />
          <CircleAlert v-else class="danger" />
          {{ name }}
        </template>
      </span>
    </div>
    <p>
      <span v-if="profile?.remote_status">写入能力根据平台角色预估，以实际投递为准。</span>
      {{ data.last_error }}
    </p>
    <Protection :commit-only="!profile?.pull_requests" />
    <el-collapse v-if="profile?.pull_requests" class="disclosure"
      ><el-collapse-item name="details"
        ><template #title>分支保护探测结果</template>
        <pre>{{ format(data.protection) }}</pre>
      </el-collapse-item></el-collapse
    >
  </div>
</template>
