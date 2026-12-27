<script setup lang="ts">
import { CircleAlert, LoaderCircle } from '@lucide/vue';
defineProps<{ loading?: boolean; error?: string; empty?: boolean; hint?: string }>();
defineEmits(['retry']);
</script>
<template>
  <div v-if="loading" class="placeholder" role="status">
    <LoaderCircle class="spin" />
    正在加载…
  </div>
  <div v-else-if="error" class="placeholder" role="alert">
    <CircleAlert />
    {{ error }}
    <el-button @click="$emit('retry')">重新加载</el-button>
  </div>
  <el-empty v-else-if="empty" class="placeholder" :image-size="88" :description="hint || '暂无记录'">
    <slot name="extra" />
  </el-empty>
  <slot v-else />
</template>
