<script setup lang="ts">
import { computed, ref, watch } from 'vue';
import { api, useAction, type Row } from '../api';
import { useStore } from '../store';
import ProviderInfo from './ProviderInfo.vue';
const props = defineProps<{ existing?: Row }>();
const emit = defineEmits<{ saved: [instance: Row] }>();
const s = useStore(),
  provider = ref<string>(props.existing?.provider || s.providers.find((p) => p.enabled)?.provider || ''),
  profile = computed(() => s.provider(provider.value)),
  bridge = computed(() => profile.value?.verification === 'bridge'),
  url = ref(props.existing?.base_url || ''),
  token = ref('');
watch(provider, () => {
  url.value = '';
  token.value = '';
});
const { busy, act } = useAction();
function save() {
  act(
    async () => {
      if (!profile.value?.enabled) throw new Error('该平台暂不可用');
      const u = new URL(url.value.trim());
      if (!['http:', 'https:'].includes(u.protocol) || u.password || u.username || u.hash || u.search)
        throw new Error('请输入不含凭据、查询参数或片段的 Git 实例地址。');
      const value = await api('/git-instances', 'POST', {
        space_id: s.sid,
        provider: provider.value,
        base_url: url.value.trim(),
        token: token.value.trim(),
      });
      token.value = '';
      emit('saved', value);
    },
    '实例已授权',
    props.existing ? '更新令牌将影响关联仓库，请确认凭据仍属于同一授权主体。' : '',
  );
}
</script>
<template>
  <el-form @submit.prevent="save" class="stack">
    <div class="field">
      Git 平台
      <el-select v-model="provider" :disabled="busy || !!existing" aria-label="Git 平台">
        <el-option
          v-for="p in s.providers"
          :key="p.provider"
          :value="p.provider"
          :disabled="!p.enabled"
          :label="p.label + (p.enabled ? '' : '（未启用）')"
        />
      </el-select>
    </div>
    <ProviderInfo v-if="profile" :profile="profile" setup />
    <p v-if="!profile?.enabled" role="alert">此平台当前不可用，请联系部署管理员。</p>
    <label>
      {{ bridge ? '网桥根地址' : '实例地址' }}
      <el-input
        required
        v-model="url"
        type="url"
        :placeholder="profile?.placeholder"
        :disabled="!!existing || busy || !profile?.enabled"
      />
    </label>
    <label>
      {{ bridge ? '网桥专属令牌' : provider === 'gogs' ? 'Gogs 访问令牌' : '机器人访问令牌' }}
      <el-input
        :disabled="busy || !profile?.enabled"
        required
        type="password"
        autocomplete="new-password"
        v-model="token"
        maxlength="4096"
      />
    </label>
    <el-button :disabled="busy || !profile?.enabled" native-type="submit" type="primary"
      >验证并授权</el-button
    >
  </el-form>
</template>
