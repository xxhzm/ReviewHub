<script setup lang="ts">
defineProps<{ commitOnly?: boolean }>();
</script>
<template>
  <el-alert type="warning" role="note" class="notice" show-icon :closable="false"
    ><template #title>
      <div>
        <b>仅报告，未强制保护</b>
        <div v-if="commitOnly">
          仅评审 Push 中的 Commit。PR 和合并前策略不生效，无法申请例外。请在 Git 平台独立配置合并权限。
        </div>
        <div v-else>
          本地结论不代表原生合并权限。请勿直接将报告状态设为生产必需检查。请在 Git
          平台核验候选绑定、过期限制和绕过权限。按源、目标快照评审，未测试临时合并结果。
        </div>
      </div></template
    ></el-alert
  >
</template>
