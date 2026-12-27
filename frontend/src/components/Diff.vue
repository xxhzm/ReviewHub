<script setup lang="ts">
import DataColumn from './DataColumn.vue';
import { ElTable } from 'element-plus';
import { computed } from 'vue';
import { format } from '../api';
const props = defineProps<{ before: unknown; after: unknown }>();
function flatten(v: unknown, key = '', result: Record<string, string> = {}) {
  if (v !== null && typeof v === 'object' && Object.keys(v).length) {
    for (const [k, val] of Object.entries(v)) flatten(val, key ? key + '.' + k : k, result);
  } else result[key] = format(v);
  return result;
}
const changes = computed(() => {
  const a = flatten(props.before),
    b = flatten(props.after);
  return [...new Set([...Object.keys(a), ...Object.keys(b)])]
    .filter((k) => a[k] !== b[k])
    .map((k) => ({ key: k, a: a[k], b: b[k] }));
});
</script>
<template>
  <div class="scroll" v-if="changes.length">
    <el-table class="records" :data="changes" row-key="key">
      <DataColumn label="字段" min-width="130" v-slot="{ row: d }">
        <div class="wrap mono">{{ d.key }}</div>
      </DataColumn>

      <DataColumn label="原值" min-width="130" v-slot="{ row: d }">
        <div class="wrap danger">{{ d.a ?? '—' }}</div>
      </DataColumn>

      <DataColumn label="新值" min-width="130" v-slot="{ row: d }">
        <div class="wrap selected">{{ d.b ?? '—' }}</div>
      </DataColumn>
    </el-table>
  </div>
  <p v-else>内容一致，没有差异。</p>
</template>
