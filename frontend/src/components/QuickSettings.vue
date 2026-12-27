<script setup lang="ts">
import { reactive, ref } from 'vue';
import { MessageSquareText, CodeXml, KeyRound, ChevronRight } from '@lucide/vue';
import { api, ApiError, useLoad, useAction } from '../api';
import State from './State.vue';

defineProps<{ inviteOnly: boolean }>();
type Channel = 'sms' | 'github';
type Config = {
  version: number;
  sms_enabled: boolean;
  sms_registration: boolean;
  sms_configured: boolean;
  sms_sign_name: string;
  sms_template_code: string;
  sms_code_param: string;
  github_enabled: boolean;
  github_registration: boolean;
  github_configured: boolean;
  github_client_id: string;
  github_callback_url: string;
};
const path = '/system/quick-login';
const channels = { sms: '短信', github: 'GitHub' };
const draft = reactive({
  sms: { enabled: false, register: false },
  github: { enabled: false, register: false },
  sign: '',
  template: '',
  parameter: '',
  client: '',
});
const accessId = ref(''),
  accessSecret = ref(''),
  clientSecret = ref('');
const stale = ref(false);
const editing = ref<Channel>();
function close(channel: Channel) {
  if (busy.value || !data.value || editing.value !== channel) return;
  reset(channel, data.value);
  editing.value = undefined;
}
const { act, busy } = useAction();
function reset(channel: Channel, config: Config) {
  draft[channel].enabled = config[`${channel}_enabled`];
  draft[channel].register = config[`${channel}_registration`];
  if (channel === 'sms') {
    draft.sign = config.sms_sign_name;
    draft.template = config.sms_template_code;
    draft.parameter = config.sms_code_param;
    accessId.value = accessSecret.value = '';
  } else {
    draft.client = config.github_client_id;
    clientSecret.value = '';
  }
}
const { data, loading, error, load } = useLoad(async () => {
  const saved = await api<Config>(path);
  reset('sms', saved);
  reset('github', saved);
  stale.value = false;
  return saved;
});
function save(channel: Channel, clear = false) {
  const saved = data.value;
  if (!saved || stale.value) return;
  const sms = channel === 'sms';
  const name = channels[channel];
  const enabled = draft[channel].enabled;
  const disabling = (sms ? saved.sms_enabled : saved.github_enabled) && !enabled;
  const risk = '仅使用此方式的用户将无法登录，请先通知他们绑定邮箱并设置密码。';
  const confirmation = clear
    ? '确认关闭 ' + name + ' 登录并永久清除该渠道配置？' + risk
    : disabling
      ? '确认关闭 ' + name + ' 登录和注册？已保存的凭据会保留。' + risk
      : '';
  act(
    async () => {
      const fields = clear
        ? { [sms ? 'clear_sms' : 'clear_github']: true }
        : sms
          ? {
              sms_enabled: enabled,
              sms_registration: enabled && draft.sms.register,
              sms_sign_name: draft.sign,
              sms_template_code: draft.template,
              sms_code_param: draft.parameter,
              sms_access_key_id: accessId.value,
              sms_access_key_secret: accessSecret.value,
            }
          : {
              github_enabled: enabled,
              github_registration: enabled && draft.github.register,
              github_client_id: draft.client,
              github_client_secret: clientSecret.value,
            };
      if (sms) accessId.value = accessSecret.value = '';
      else clientSecret.value = '';
      try {
        const next = await api<Config>(path, 'PUT', { version: saved.version, ...fields });
        data.value = next;
        reset(channel, next);
        editing.value = undefined;
      } catch (e) {
        if (e instanceof ApiError && e.status === 409) stale.value = true;
        throw e;
      }
    },
    name + (clear ? '配置已清除' : '设置已保存'),
    confirmation,
  );
}
</script>
<template>
  <el-card class="panel quick-settings" shadow="never" aria-labelledby="quick-heading">
    <h2 id="quick-heading"><KeyRound />快捷登录与注册</h2>
    <el-alert v-if="inviteOnly" class="notice" :closable="false" show-icon type="info">
      全站仅限邀请。开放注册后，渠道注册设置才会生效。新用户请通过邀请邮件注册后绑定。
    </el-alert>
    <State :error="error" :loading="loading" @retry="load()">
      <template v-if="data">
        <div v-for="(name, channel) in channels" :key="channel" class="channel">
          <span class="channel-icon" :class="channel">
            <MessageSquareText v-if="channel === 'sms'" /><CodeXml v-else />
          </span>
          <div class="grow">
            <h3>{{ channel === 'sms' ? '阿里云短信' : 'GitHub' }}</h3>
            <small>{{ channel === 'sms' ? '手机验证码登录' : 'OAuth 授权登录' }}</small>
          </div>
          <el-tag
            class="badge"
            :data-kind="data[`${channel}_enabled`] ? 'ACTIVE' : ''"
            :disable-transitions="true"
          >
            {{ data[`${channel}_enabled`] ? '已开启' : data[`${channel}_configured`] ? '已关闭' : '未配置' }}
          </el-tag>
          <el-button link type="primary" :aria-label="'配置' + name + '登录'" @click="editing = channel"
            >配置<ChevronRight
          /></el-button>
          <el-dialog
            :model-value="editing === channel"
            @update:model-value="close(channel)"
            :title="name + '登录与注册'"
            append-to-body
            destroy-on-close
            :close-on-click-modal="false"
            :close-on-press-escape="!busy"
            :show-close="!busy"
          >
            <el-form
              class="channel-form"
              autocomplete="off"
              :aria-label="name + '设置'"
              @submit.prevent="save(channel)"
            >
              <el-alert
                v-if="stale"
                role="alert"
                type="error"
                class="notice with-actions"
                show-icon
                :closable="false"
              >
                <template #title
                  ><span class="row"
                    >配置已被其他管理员更新，请重新加载后再编辑。未保存的更改将丢失。
                    <el-button @click="load()">重新加载配置</el-button></span
                  ></template
                >
              </el-alert>
              <fieldset class="stack grow" :disabled="busy || stale">
                <div class="row options">
                  <el-checkbox
                    v-model="draft[channel].enabled"
                    @change="!draft[channel].enabled && (draft[channel].register = false)"
                    >开启{{ name }}登录</el-checkbox
                  >
                  <el-checkbox :disabled="!draft[channel].enabled" v-model="draft[channel].register"
                    >允许{{ name }}注册</el-checkbox
                  >
                </div>
                <template v-if="channel === 'sms'">
                  <p>
                    短信按量计费。请使用仅有发送权限的 AccessKey、审核通过的签名和只含一个验证码变量的模板。
                  </p>
                  <label
                    >短信签名<el-input
                      v-model.trim="draft.sign"
                      required
                      maxlength="100"
                      placeholder="填入已审核的签名"
                  /></label>
                  <div class="grid">
                    <label
                      >模板编号<el-input
                        v-model.trim="draft.template"
                        required
                        pattern="SMS_[A-Za-z0-9_]+"
                        maxlength="64"
                        title="请填写 SMS_ 开头的短信模板编号"
                        placeholder="SMS_123456789"
                    /></label>
                    <label
                      >验证码变量名<el-input
                        v-model.trim="draft.parameter"
                        required
                        pattern="[a-zA-Z0-9_]+"
                        maxlength="64"
                        title="仅支持字母、数字和下划线"
                        placeholder="code"
                    /></label>
                  </div>
                  <label
                    >AccessKey ID<el-input
                      type="password"
                      autocomplete="off"
                      v-model="accessId"
                      :required="!data.sms_configured"
                      pattern="[!-~]+"
                      maxlength="512"
                      :placeholder="data.sms_configured ? '已保存，留空不变' : '输入 AccessKey ID'"
                  /></label>
                  <label
                    >AccessKey Secret<el-input
                      type="password"
                      autocomplete="off"
                      v-model="accessSecret"
                      :required="!data.sms_configured"
                      pattern="[!-~]+"
                      maxlength="512"
                      :placeholder="data.sms_configured ? '已保存，留空不变' : '输入 AccessKey Secret'"
                  /></label>
                </template>
                <template v-else>
                  <p>
                    在 GitHub.com 创建 OAuth App，并将下方地址完整填入 Authorization callback URL。此配置与
                    Git 实例授权分开管理。
                  </p>
                  <label
                    >回调地址<el-input
                      readonly
                      class="mono"
                      :model-value="data.github_callback_url"
                      @focus="($event.target as HTMLTextAreaElement).select()"
                      type="textarea"
                      :rows="3"
                    />
                  </label>
                  <label
                    >Client ID<el-input
                      required
                      v-model.trim="draft.client"
                      autocomplete="off"
                      maxlength="256"
                      pattern="[a-zA-Z0-9_.\-]+"
                      placeholder="输入 OAuth App 的 Client ID"
                  /></label>
                  <label
                    >Client Secret<el-input
                      type="password"
                      autocomplete="off"
                      v-model="clientSecret"
                      :required="!data.github_configured"
                      pattern="[!-~]+"
                      maxlength="512"
                      :placeholder="data.github_configured ? '已保存，留空不变' : '输入 Client Secret'"
                  /></label>
                </template>

                <el-alert
                  type="warning"
                  class="notice"
                  :closable="false"
                  show-icon
                  v-if="data[`${channel}_configured`]"
                >
                  关闭登录将同时关闭该渠道注册并保留凭据。关闭或清除前，请提醒用户先绑定邮箱并设置密码。
                </el-alert>
                <p>保存后，未完成的短信验证和 GitHub 授权需重新发起。</p>
                <div class="bar footer">
                  <el-button
                    v-if="data[`${channel}_configured`]"
                    native-type="button"
                    @click="save(channel, true)"
                    link
                    type="danger"
                  >
                    清除{{ name }}配置
                  </el-button>
                  <div class="row">
                    <el-button @click="close(channel)">取消</el-button>
                    <el-button native-type="submit" type="primary">保存{{ name }}设置</el-button>
                  </div>
                </div>
              </fieldset>
            </el-form>
          </el-dialog>
        </div>
      </template>
    </State>
  </el-card>
</template>
<style scoped>
.quick-settings h2 {
  font-size: 16px;
  margin-bottom: 8px;
}
.quick-settings h2 svg {
  width: 19px;
  height: 19px;
}
.channel {
  display: flex;
  align-items: center;
  gap: 14px;
  padding: 16px 0;
  flex: 1;
  min-width: 0;
}
.channel:last-child {
  padding-bottom: 0;
}
.channel + .channel {
  border-top: 1px solid var(--line);
}
.channel h3 {
  font-size: 14px;
  margin-bottom: 2px;
}
.channel .el-button {
  margin-left: 12px;
}
.channel .el-button svg {
  width: 14px;
  height: 14px;
}
.channel-icon {
  width: 40px;
  height: 40px;
  display: grid;
  place-items: center;
  border-radius: 10px;
  background: var(--pale);
  color: var(--accent);
}
.channel-icon svg {
  width: 21px;
  height: 21px;
}
.github {
  color: #34405c;
  background: #edf0f6;
}
.channel-form .stack {
  gap: 14px;
}
.channel-form .options {
  gap: 6px 18px;
  border-bottom: 1px solid var(--line);
  padding-bottom: 12px;
}
.channel-form p {
  margin: 0;
}
.channel-form .footer {
  border-top: 1px solid var(--line);
  padding-top: 16px;
}
.footer .row {
  margin-left: auto;
}
@container (max-width:480px) {
  .channel {
    gap: 8px;
  }
  .channel .el-button {
    margin-left: 4px;
  }
  .channel-icon {
    width: 32px;
    height: 32px;
    border-radius: 8px;
  }
  .channel small {
    font-size: 12px;
  }
}
@container (max-width:335px) {
  .channel-icon {
    display: none;
  }
}
</style>
