<script setup lang="ts">
import { ref, watch } from 'vue';
import { RefreshCw, Search } from '@lucide/vue';
import { api, qs, useLoad, label, type Page, type Row } from '../api';
import State from './State.vue';
const props = defineProps<{
  path: string;
  params?: Row;
  hint?: string;
  search?: string;
  statuses?: string[];
  statusLabels?: Record<string, string>;
  poll?: boolean;
  sort?: boolean;
  compact?: boolean;
}>();
const emit = defineEmits<{ loaded: [data: Page] }>();
const page = ref(1),
  q = ref(''),
  status = ref(''),
  order = ref('desc'),
  page_size = 15;
const { data, loading, error, load } = useLoad(
  () =>
    api<Page>(
      props.path +
        qs({
          ...props.params,
          page: page.value,
          page_size,
          q: props.search ? q.value.trim() : props.params?.q,
          status: status.value,
          sort: props.sort ? order.value : null,
        }),
    ),
  props.poll ? 15000 : 0,
);
watch([() => props.path, () => JSON.stringify(props.params), status, order], reset);
function reset() {
  page.value = 1;
  load();
}
watch(data, (v) => {
  if (v) emit('loaded', v);
  if (v && !v.items.length && page.value > 1) {
    page.value = Math.max(1, Math.ceil(v.total / page_size));
    load();
  }
});
defineExpose({ reload: reset });
</script>
<template>
  <el-card class="listing" :class="{ panel: !compact, compact }" shadow="never">
    <div class="bar">
      <el-form v-if="search" class="row search" @submit.prevent="reset">
        <el-input v-model="q" :aria-label="search" :placeholder="search" clearable @clear="reset" />
        <el-button aria-label="搜索" native-type="submit">
          <Search />
        </el-button>
      </el-form>
      <el-select v-if="statuses" v-model="status" aria-label="筛选状态">
        <el-option value="" label="全部状态" />
        <el-option v-for="s in statuses" :key="s" :value="s" :label="statusLabels?.[s] || label(s)" />
      </el-select>
      <el-select v-if="sort" v-model="order" aria-label="时间排序">
        <el-option value="desc" label="最新优先" />
        <el-option value="asc" label="最早优先" />
      </el-select>
      <div class="grow" />
      <slot name="tools" />
      <el-button aria-label="刷新列表" title="刷新列表" @click="load()">
        <RefreshCw />
      </el-button>
    </div>
    <State
      :loading="loading"
      :error="error"
      :empty="!data?.items.length"
      :hint="q || status ? '未找到匹配项，请调整筛选条件' : hint"
      @retry="load()"
    >
      <div class="scroll"><slot :items="data?.items || []" :refresh="reset" /></div>
      <div class="pagination">
        <span>共 {{ data?.total }} 条</span>
        <el-pagination
          size="small"
          layout="prev,pager,next"
          :pager-count="5"
          :current-page="page"
          :total="data?.total"
          :page-size="page_size"
          @current-change="
            (n: number) => {
              page = n;
              load();
            }
          "
        />
      </div>
    </State>
  </el-card>
</template>
