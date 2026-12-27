<script setup lang="ts">
import { api, label, useLoad } from '../api';
import { stages, versions, type Policy } from '../policy';
import State from './State.vue';
const props = defineProps<{ repoId: string; spaceId: string; commitOnly?: boolean }>();
const { loading, error, data, load } = useLoad(async () => {
  const [policy, agents] = await Promise.all([
    api<{ config: Policy; version: number }>('/repos/' + props.repoId + '/policies'),
    versions(props.spaceId),
  ]);
  return { policy, names: new Map(agents.map((a) => [a.id, a.name])) };
});
</script>
<template>
  <State :error="error" :loading="loading" @retry="load()">
    <div v-if="data" class="stack stages">
      <b>默认规则 · v{{ data.policy.version }}</b>
      <div v-for="key in commitOnly ? stages.slice(0, 1) : stages" :key="key">
        <b>{{ label(key) }}</b>
        <p
          v-for="b in data.policy.config.bindings.filter((row) => row[key] !== 'off')"
          :key="b.agent_version_id"
        >
          {{ data.names.get(b.agent_version_id) || b.agent_version_id }} · {{ label(b[key]) }}
        </p>
        <p v-if="!data.policy.config.bindings.some((row) => row[key] !== 'off')">未启用</p>
      </div>
      <p>{{ data.policy.config.branches.length }} 条分支规则，具体匹配请查看阶段策略。</p>
    </div>
  </State>
</template>
<style scoped>
.stages {
  padding: 14px 0;
  min-width: 200px;
  gap: 8px;
}
</style>
