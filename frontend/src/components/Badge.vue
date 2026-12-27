<script setup lang="ts">
import { label } from '../api';
defineProps<{ value?: string | null }>();
</script>
<template>
  <el-tag class="badge" :data-kind="value?.toUpperCase()" :disable-transitions="true">{{
    label(value || '')
  }}</el-tag>
</template>
