<script setup lang="ts">
import { ElTableColumn } from 'element-plus';
import './records.css';
defineProps<{ label: string; minWidth: string | number }>();
</script>
<template>
  <el-table-column :label="label" :min-width="minWidth">
    <template #default="scope">
      <span v-if="label" class="record-label" :data-label="label" aria-hidden="true" />
      <div class="record-value"><slot v-bind="scope" /></div>
    </template>
  </el-table-column>
</template>
