<script setup lang="ts">
import { computed, nextTick, onUnmounted, ref, watch } from 'vue';
import { ApiError, api, message } from '../api';

const props = defineProps<{ purpose: 'login' | 'phone' | 'email'; submitLabel: string }>();
const emit = defineEmits(['complete', 'refresh', 'cancel']);
const email = props.purpose === 'email';
const base = props.purpose === 'login' ? '/auth/sms' : '/me/' + props.purpose;
const contact = ref(''),
  code = ref(''),
  password = ref(''),
  error = ref(''),
  sent = ref(false);
const addressInput = ref<import('element-plus').InputInstance>(),
  codeInput = ref<import('element-plus').InputInstance>();
const busy = ref<'send' | 'submit' | ''>('');
const remaining = ref(0);
const recipient = computed(() => (email ? { email: contact.value.toLowerCase() } : { phone: contact.value }));
let timer: number | undefined;
let disposed = false;
onUnmounted(() => {
  disposed = true;
  clearInterval(timer);
});
watch(contact, () => {
  code.value = '';
  sent.value = false;
  error.value = '';
});

function countdown() {
  if (disposed) return;
  const end = Date.now() + 60000;
  remaining.value = 60;
  timer = window.setInterval(() => {
    remaining.value = Math.max(0, Math.ceil((end - Date.now()) / 1000));
    if (!remaining.value) clearInterval(timer);
  }, 1000);
}
async function send() {
  if (busy.value || remaining.value || !addressInput.value?.input?.reportValidity()) return;
  busy.value = 'send';
  error.value = '';
  sent.value = false;
  code.value = '';
  try {
    await api(base + '/send', 'POST', recipient.value);
    sent.value = true;
    countdown();
  } catch (e) {
    error.value = message(e);
    if (e instanceof ApiError && e.status === 429) countdown();
    emit('refresh');
  } finally {
    busy.value = '';
    await nextTick();
    if (sent.value) codeInput.value?.focus();
  }
}
async function submit() {
  if (busy.value) return;
  const bytes = new TextEncoder().encode(password.value).length;
  if (email && (bytes < 12 || bytes > 256)) {
    error.value = '密码长度应为 12 到 256 字节。';
    return;
  }
  busy.value = 'submit';
  error.value = '';
  try {
    await api(base + (props.purpose === 'login' ? '/login' : '/bind'), 'POST', {
      ...recipient.value,
      code: code.value,
      ...(email ? { password: password.value } : {}),
    });
    code.value = password.value = '';
    emit('complete');
  } catch (e) {
    error.value = message(e);
    code.value = '';
    emit('refresh');
  } finally {
    busy.value = '';
    await nextTick();
    if (error.value) codeInput.value?.focus();
  }
}
</script>
<template>
  <el-form class="stack verify" @submit.prevent="submit">
    <fieldset class="stack" :disabled="!!busy">
      <label v-if="email">
        邮箱地址
        <el-input
          ref="addressInput"
          required
          type="email"
          autocomplete="email"
          placeholder="name@company.com"
          v-model.trim="contact"
        />
      </label>
      <label v-else>
        手机号
        <el-input
          ref="addressInput"
          type="tel"
          required
          autocomplete="tel"
          pattern="(?:\+86)?1[3-9][0-9]{9}"
          title="请输入中国大陆 11 位手机号，可带 +86 前缀"
          placeholder="中国大陆手机号，可带 +86"
          v-model.trim="contact"
        />
      </label>
      <div class="row">
        <label class="grow">
          {{ email ? '邮箱验证码' : '短信验证码' }}
          <el-input
            ref="codeInput"
            required
            inputmode="numeric"
            :pattern="email ? '[0-9]{8}' : '[0-9]{6}'"
            :maxlength="email ? 8 : 6"
            autocomplete="one-time-code"
            :placeholder="email ? '8 位数字' : '6 位数字'"
            v-model="code"
          />
        </label>
        <el-button native-type="button" :disabled="!!remaining" @click="send">
          {{
            busy === 'send'
              ? '正在发送…'
              : remaining
                ? remaining + ' 秒后重发'
                : sent
                  ? '重新发送'
                  : '发送验证码'
          }}
        </el-button>
      </div>
      <p v-if="sent" role="status">
        {{ email ? '请查看邮件，验证码 10 分钟内有效。' : '短信已发送，验证码 5 分钟内有效。' }}
      </p>
      <label v-if="email">
        设置密码
        <el-input
          type="password"
          required
          autocomplete="new-password"
          placeholder="12 到 256 字节"
          v-model="password"
        />
      </label>
      <el-alert v-if="error" class="notice" role="alert" :closable="false" show-icon type="error">{{
        error
      }}</el-alert>
      <el-button native-type="submit" type="primary">{{
        busy === 'submit' ? '正在处理…' : submitLabel
      }}</el-button>
      <el-button native-type="button" class="link" @click="emit('cancel')" link type="primary">
        {{ purpose === 'login' ? '返回登录' : '取消' }}
      </el-button>
    </fieldset>
  </el-form>
</template>
<style scoped>
.verify .row {
  align-items: flex-end;
}
</style>
