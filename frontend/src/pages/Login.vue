<script setup lang="ts">
import { publisher } from '../site/catalog';
import { computed, nextTick, ref, watch } from 'vue';
import { useRoute } from 'vue-router';
import { ArrowLeft, ArrowRight, GitBranch, Eye, EyeOff, Smartphone, ExternalLink } from '@lucide/vue';
import { api, oauth, message } from '../api';
import { invitation, quickError } from '../store';
import { github, useAuthConfig } from '../quick';
import VerifyContact from '../components/VerifyContact.vue';
const emit = defineEmits(['login']);
const route = useRoute();
const titles = {
  login: '登录工作区',
  register: '创建账号',
  verify: '验证邮箱',
  forgot: '找回密码',
  reset: '重置密码',
  oauth: '使用 Git 登录',
  sms: '短信登录',
};
type Mode = keyof typeof titles;
const mode = ref<Mode>('login'),
  email = ref(''),
  password = ref(''),
  code = ref(''),
  instance = ref(''),
  error = ref(''),
  note = ref(''),
  busy = ref(false),
  show = ref(false);
const { config, loading, error: configError, load } = useAuthConfig();
const invited = computed(() => config.value?.registration_mode === 'open' || !!invitation.value);
const heading = ref<HTMLHeadingElement>();
let appliedInitialMode = false;
watch(config, (value) => {
  if (mode.value === 'sms' && !value?.sms_enabled) switchTo('login', '短信登录暂不可用，请换用其他方式。');
  if (!appliedInitialMode && value) {
    appliedInitialMode = true;
    if (route.query.mode === 'register' && invited.value) mode.value = 'register';
  }
});
function switchTo(next: Mode, info = '') {
  quickError.value = '';
  mode.value = next;
  note.value = info;
  error.value = '';
  code.value = '';
  password.value = '';
  show.value = false;
  nextTick(() => heading.value?.focus());
}
async function githubLogin() {
  if (busy.value || !config.value?.github_enabled) return;
  busy.value = true;
  quickError.value = error.value = note.value = password.value = '';
  try {
    await github('login');
  } catch (e) {
    error.value = message(e);
    load(true);
  } finally {
    busy.value = false;
  }
}
async function submit() {
  if (busy.value) return;
  busy.value = true;
  quickError.value = '';
  error.value = '';
  try {
    if (mode.value === 'oauth') return await oauth(instance.value.trim(), 'login');
    const account = { email: email.value.trim().toLowerCase() };
    const secret = { ...account, password: password.value };
    const n = new TextEncoder().encode(password.value).length;
    if (['register', 'reset'].includes(mode.value) && (n < 12 || n > 256))
      throw new Error('密码长度应为 12 到 256 字节');
    switch (mode.value) {
      case 'login':
        await api('/auth/login', 'POST', secret);
        emit('login');
        break;
      case 'register':
        await api('/auth/register', 'POST', { ...secret, ...invitation.value });
        switchTo('verify', '如邮箱可以注册，你将收到一封邮件。验证码 10 分钟内有效。');
        break;
      case 'verify':
        await api('/auth/verify', 'POST', { ...account, code: code.value });
        switchTo('login', '验证成功，请使用刚设置的密码登录。');
        break;
      case 'forgot':
        await api('/auth/forgot', 'POST', account);
        switchTo('reset', '如邮箱已注册，你将收到重置验证码。');
        break;
      case 'reset':
        await api('/auth/reset', 'POST', { ...secret, code: code.value });
        switchTo('login', '密码已重置，请重新登录。');
    }
  } catch (e) {
    error.value = message(e);
  } finally {
    busy.value = false;
  }
}
</script>
<template>
  <div class="login">
    <div class="login-head">
      <div class="bar">
        <router-link class="brand" to="/"><img src="/brand.svg" alt="" />ReviewHub</router-link>
        <router-link class="back-home" to="/"><ArrowLeft />返回官网首页</router-link>
      </div>
    </div>
    <div class="login-body">
      <section class="art">
        <img src="../assets/code-review.webp" alt="" />
        <h2>让每次变更都有依据</h2>
        <p>从提交到合并，追踪评审结论、人工复核与回写进度。</p>
      </section>
      <el-card class="auth" shadow="never">
        <div class="stack auth-content">
          <div>
            <h1 ref="heading" tabindex="-1">{{ titles[mode] }}</h1>
            <p v-if="invitation">请使用收到团队邀请的邮箱，登录后确认加入。</p>
            <p v-else-if="mode === 'register'">注册后即可使用个人空间。需要协作时，可再创建或加入团队。</p>
            <p v-if="mode === 'sms'">
              {{
                config?.sms_registration
                  ? '未绑定的手机号首次登录将自动创建账号。已有账号请先登录后绑定。'
                  : config?.registration_mode === 'invite'
                    ? '仅限已绑定的手机号登录。新用户请通过邀请邮件注册后绑定。'
                    : '仅限已绑定的手机号登录。新用户请先通过邮箱注册后绑定。'
              }}
            </p>
            <p v-else-if="mode === 'oauth'">输入绑定时的实例 ID，将跳转到 Git 平台授权。</p>
          </div>
          <el-alert v-if="quickError" role="alert" class="notice" :closable="false" show-icon type="error">{{
            quickError
          }}</el-alert>
          <el-alert v-if="note" role="status" class="notice" :closable="false" show-icon type="info">{{
            note
          }}</el-alert>
          <VerifyContact
            v-if="mode === 'sms' && config?.sms_enabled"
            purpose="login"
            :submit-label="config.sms_registration ? '登录或注册' : '验证码登录'"
            @complete="emit('login')"
            @cancel="switchTo('login')"
            @refresh="load(true)"
          />
          <el-form v-else class="stack" @submit.prevent="submit">
            <label v-if="mode === 'oauth'">
              实例 ID
              <el-input v-model="instance" required placeholder="Git 实例 UUID" />
            </label>
            <label v-else>
              邮箱地址
              <el-input
                v-model.trim="email"
                required
                type="email"
                autocomplete="email"
                placeholder="name@company.com"
              />
            </label>
            <label v-if="['verify', 'reset'].includes(mode)">
              邮箱验证码
              <el-input
                required
                inputmode="numeric"
                pattern="[0-9]{8}"
                maxlength="8"
                autocomplete="one-time-code"
                v-model="code"
                placeholder="8 位数字"
              />
            </label>
            <div v-if="['login', 'register', 'reset'].includes(mode)">
              <div class="bar">
                <label for="secret">{{ mode === 'reset' ? '新密码' : '密码' }}</label>
                <el-button
                  v-if="mode === 'login'"
                  class="link"
                  native-type="button"
                  @click="switchTo('forgot')"
                  link
                  type="primary"
                >
                  忘记密码？
                </el-button>
              </div>
              <div class="secret">
                <el-input
                  required
                  :type="show ? 'text' : 'password'"
                  id="secret"
                  :autocomplete="mode === 'login' ? 'current-password' : 'new-password'"
                  v-model="password"
                  :placeholder="mode === 'login' ? '输入密码' : '12 到 256 字节'"
                />
                <el-button
                  native-type="button"
                  :aria-label="show ? '隐藏密码' : '显示密码'"
                  @click="show = !show"
                >
                  <EyeOff v-if="show" />
                  <Eye v-else />
                </el-button>
              </div>
            </div>
            <el-alert role="alert" class="notice" v-if="error" :closable="false" show-icon type="error">{{
              error
            }}</el-alert>
            <el-button :disabled="busy" native-type="submit" type="primary">
              {{
                busy
                  ? '正在处理…'
                  : mode === 'forgot' || mode === 'register'
                    ? '发送验证码'
                    : mode === 'login'
                      ? '登录'
                      : titles[mode]
              }}
              <ArrowRight />
            </el-button>
            <template v-if="mode === 'login'">
              <el-divider>其他登录方式</el-divider>
              <div v-if="config?.sms_enabled || config?.github_enabled" class="alternatives">
                <el-button
                  v-if="config.sms_enabled"
                  :disabled="busy"
                  native-type="button"
                  @click="switchTo('sms')"
                >
                  <Smartphone />短信登录
                </el-button>
                <el-button
                  v-if="config.github_enabled"
                  :disabled="busy"
                  native-type="button"
                  @click="githubLogin"
                >
                  <ExternalLink />GitHub 登录
                </el-button>
              </div>
              <p v-if="config?.github_enabled" class="center github-hint">
                {{
                  config.github_registration
                    ? '首次使用 GitHub 登录将用已验证的主邮箱注册。已有账号请先登录后绑定。'
                    : '仅限已绑定的 GitHub 账号登录。'
                }}
              </p>
              <el-button
                native-type="button"
                :disabled="busy"
                :link="config?.sms_enabled || config?.github_enabled"
                @click="switchTo('oauth')"
              >
                <GitBranch />
                使用 Git 登录
              </el-button>
              <p v-if="invitation">Git 授权跳转后，请重新打开原邀请邮件中的链接。</p>
              <div class="center" v-if="invited">
                还没有账号？
                <el-button native-type="button" class="link" @click="switchTo('register')" link type="primary"
                  >注册账号</el-button
                >
              </div>
              <el-button
                v-if="configError"
                native-type="button"
                class="link"
                :disabled="loading"
                @click="load()"
                link
                type="primary"
              >
                登录配置读取失败，点击重试
              </el-button>
              <p class="center" v-else-if="!invited && !loading">仅限邀请注册，请从邀请邮件打开链接。</p>
            </template>
            <el-button native-type="button" v-else class="link" @click="switchTo('login')" link type="primary"
              >返回登录</el-button
            >
            <el-button
              v-if="mode === 'verify' || mode === 'reset'"
              native-type="button"
              class="link"
              @click="switchTo(mode === 'verify' ? 'register' : 'forgot')"
              link
              type="primary"
            >
              重新申请验证码
            </el-button>
          </el-form>
        </div>
      </el-card>
    </div>
    <footer class="login-publisher">
      <router-link to="/about">ReviewHub · {{ publisher }}旗下产品</router-link>
    </footer>
  </div>
</template>
<style scoped>
.login-publisher {
  text-align: center;
  font-size: 13px;
  padding: 0 12px 20px;
  line-height: 20px;
}
.login-publisher a {
  color: var(--sub);
}
.login-publisher a:hover {
  color: var(--accent);
}
.auth-content h1:focus {
  outline: none;
}
.alternatives {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(140px, 1fr));
  gap: 10px;
}
.auth .github-hint {
  margin: -10px 0 0;
  font-size: 13px;
}
.back-home {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  color: var(--sub);
  font-size: var(--site-small);
}
.back-home:hover {
  color: var(--accent);
}
</style>
