<script setup lang="ts">
import { computed, nextTick, ref, watch } from 'vue';
import { Mail, Smartphone, ExternalLink } from '@lucide/vue';
import { api, ApiError, useAction, type User } from '../api';
import { useStore } from '../store';
import { github, useAuthConfig } from '../quick';
import VerifyContact from './VerifyContact.vue';

const s = useStore();
const { config, error, load, loading } = useAuthConfig();
const { act, busy } = useAction();
const editing = ref<'phone' | 'email'>();
const panel = ref<import('element-plus').CardInstance>();
const needsRefresh = ref(false);
const canUnbind = computed(() => !!(s.user?.email && s.user.has_password));
watch(config, (value) => {
  if (!value?.sms_enabled && editing.value === 'phone') editing.value = undefined;
});
async function edit(method?: 'phone' | 'email') {
  editing.value = method;
  await nextTick();
  (panel.value?.$el as HTMLElement | undefined)
    ?.querySelector<HTMLElement>(method ? 'form input' : 'h2')
    ?.focus();
}
async function refresh() {
  needsRefresh.value = true;
  editing.value = undefined;
  try {
    const user = await api<User>('/me');
    if (s.user?.id === user.id) s.user = user;
    else location.reload();
    needsRefresh.value = false;
  } catch (e) {
    if (e instanceof ApiError && e.status === 401) window.dispatchEvent(new Event('expired'));
    throw e;
  }
}
function unbind(method: 'phone' | 'github') {
  const name = method === 'phone' ? '手机号' : 'GitHub';
  act(
    async () => {
      await api('/me/' + method, 'DELETE');
      await refresh();
    },
    name + '已解绑',
    '确认解绑' + name + '？解绑后将无法用此方式登录，请确保已记住邮箱和密码。',
  );
}
</script>
<template>
  <el-card class="panel stack methods" ref="panel" v-if="s.user" shadow="never">
    <h2 tabindex="-1">登录方式</h2>
    <el-alert
      v-if="needsRefresh"
      role="status"
      type="warning"
      class="notice with-actions"
      show-icon
      :closable="false"
      ><template #title
        ><span class="row">
          正在同步登录方式，若未更新请重试。
          <el-button :disabled="busy" @click="act(refresh)">重新读取账号</el-button></span
        ></template
      ></el-alert
    >
    <template v-else>
      <el-alert v-if="!canUnbind" class="notice" :closable="false" show-icon type="warning">
        {{
          s.user.email
            ? '请退出后通过「忘记密码」设置密码。'
            : '请先绑定邮箱并设置密码，以便在快捷登录关闭时仍能登录。'
        }}
        有邮箱和密码后才能解绑手机号或 GitHub。
      </el-alert>
      <el-alert v-if="error" role="alert" type="error" class="notice with-actions" show-icon :closable="false"
        ><template #title
          ><span class="row">
            快捷登录配置暂不可用。
            <el-button :disabled="loading" @click="load()">重新读取配置</el-button></span
          ></template
        ></el-alert
      >
      <div class="bar method">
        <div>
          <h3 class="row"><Mail />邮箱与密码</h3>
          <p>
            {{
              s.user.email
                ? s.user.has_password
                  ? '已绑定并设置密码'
                  : '已绑定，尚未设置密码'
                : '验证邮箱后，可使用邮箱和密码登录。'
            }}
          </p>
        </div>
        <el-button
          v-if="!s.user.email && editing !== 'email'"
          :disabled="busy || !!editing"
          @click="edit('email')"
        >
          绑定邮箱
        </el-button>
      </div>
      <VerifyContact
        v-if="editing === 'email'"
        purpose="email"
        submit-label="验证并设置密码"
        @complete="act(refresh, '已绑定邮箱并设置密码')"
        @cancel="edit()"
      />
      <div class="bar method" v-if="s.user.phone_masked || config?.sms_enabled">
        <div>
          <h3 class="row"><Smartphone />手机号</h3>
          <p>
            {{ s.user.phone_masked || '绑定后可用短信验证码登录。'
            }}{{ s.user.phone_masked && config && !config.sms_enabled ? ' · 登录已关闭' : '' }}
          </p>
        </div>
        <el-button
          v-if="s.user.phone_masked"
          plain
          :disabled="busy || !!editing || !canUnbind"
          @click="unbind('phone')"
          type="danger"
        >
          解绑手机号
        </el-button>
        <el-button v-else-if="editing !== 'phone'" :disabled="busy || !!editing" @click="edit('phone')">
          绑定手机号
        </el-button>
      </div>
      <VerifyContact
        v-if="editing === 'phone' && config?.sms_enabled"
        purpose="phone"
        submit-label="验证并绑定手机号"
        @complete="act(refresh, '已绑定手机号')"
        @cancel="edit()"
        @refresh="load(true)"
      />
      <div class="bar method" v-if="s.user.github_login || config?.github_enabled">
        <div>
          <h3 class="row"><ExternalLink />GitHub</h3>
          <p>
            {{
              s.user.github_login
                ? '@' + s.user.github_login
                : '仅用于登录。代码托管身份请在「Git 绑定」中设置。'
            }}{{ s.user.github_login && config && !config.github_enabled ? ' · 登录已关闭' : '' }}
          </p>
        </div>
        <el-button
          v-if="s.user.github_login"
          plain
          :disabled="busy || !!editing || !canUnbind"
          @click="unbind('github')"
          type="danger"
        >
          解绑 GitHub
        </el-button>
        <el-button
          v-else
          :disabled="busy || !!editing"
          @click="act(() => github('bind').finally(() => load(true)))"
        >
          绑定 GitHub
        </el-button>
      </div>
    </template>
  </el-card>
</template>
<style scoped>
.methods {
  max-width: 760px;
}
.methods form {
  width: min(100%, 380px);
}
.method {
  border-top: 1px solid var(--line);
  padding-top: 16px;
}
.method p {
  margin: 4px 0 0 27px;
}
</style>
