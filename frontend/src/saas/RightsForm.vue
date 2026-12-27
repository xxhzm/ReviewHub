<script setup lang="ts">
import type { Rights } from '../saas';
const rights = defineModel<Rights>({ required: true });
</script>
<template>
  <div class="grid">
    <label>
      仓库上限
      <el-input type="number" min="0" max="1000000" required v-model.number="rights.repo_limit" />
    </label>
    <label>
      成员上限（含所有者）
      <el-input type="number" min="1" max="1000000" required v-model.number="rights.member_limit" />
    </label>
    <div class="field">
      平台模型计费
      <el-select v-model="rights.billing_mode" aria-label="平台模型计费">
        <el-option value="fixed" label="固定费用（套餐内含）" />
        <el-option value="metered" label="按量计费（预充值）" />
      </el-select>
    </div>
    <el-checkbox v-model="rights.allow_byok"> 允许企业自带模型</el-checkbox>
  </div>
</template>
