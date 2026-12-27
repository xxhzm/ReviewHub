<script setup lang="ts">
import { ref } from 'vue';
import { api, useAction, useLoad } from '../api';
import State from '../components/State.vue';
const privateKey = ref(''),
  publicKey = ref(''),
  { act, busy } = useAction();
const appId = ref(''),
  sellerId = ref(''),
  enabled = ref(false);
const { loading, load, error, data } = useLoad(async () => {
  const settings = await api('/system/alipay');
  appId.value = settings.app_id;
  sellerId.value = settings.seller_id;
  enabled.value = settings.enabled;
  privateKey.value = publicKey.value = '';
  return settings;
});
function save(clear = false) {
  act(
    async () => {
      const settings = data.value!;
      const body = clear
        ? { clear: true }
        : {
            enabled: enabled.value,
            app_id: appId.value,
            seller_id: sellerId.value,
            // Password inputs flatten pasted PEM into one line. Send its base64 payload.
            app_private_key:
              privateKey.value
                .trim()
                .replace(/^-----BEGIN (?:RSA )?PRIVATE KEY-----/, '')
                .replace(/-----END (?:RSA )?PRIVATE KEY-----$/, '')
                .replace(/\s/g, '') || undefined,
            alipay_public_key: publicKey.value.trim() || undefined,
          };
      privateKey.value = publicKey.value = '';
      await api('/system/alipay', 'PUT', { ...body, version: settings.version, sandbox: settings.sandbox });
      await load();
    },
    '支付宝设置已更新',
    clear
      ? '确认关停收款并清除当前商户配置和密钥？'
      : enabled.value
        ? '确认启用当前商户收款？请核对环境和商户信息。'
        : '确认保存并保持收款关闭？',
  );
}
</script>
<template>
  <State :loading="loading" :error="error" @retry="load()">
    <el-form v-if="data" class="panel stack" autocomplete="off" @submit.prevent="save()">
      <div class="bar">
        <h2>支付宝 · {{ data.sandbox ? '沙箱环境' : '正式环境' }}</h2>
        <el-tag class="badge" :data-kind="data.enabled ? 'PASS' : ''" :disable-transitions="true">
          {{ data.enabled ? '收款中' : '未收款' }} · {{ data.configured ? '已配置' : '待配置' }}
        </el-tag>
      </div>
      <dl>
        <dt>异步通知地址</dt>
        <dd>{{ data.notify_url }}</dd>
        <dt>浏览器回跳</dt>
        <dd>{{ data.return_url }}</dd>
      </dl>
      <fieldset class="stack" :disabled="busy">
        <div class="grid">
          <label>
            应用 ID
            <el-input
              v-model.trim="appId"
              inputmode="numeric"
              pattern="[0-9]{1,32}"
              maxlength="32"
              :required="enabled"
            />
          </label>
          <label>
            商户 PID
            <el-input
              v-model.trim="sellerId"
              inputmode="numeric"
              pattern="[0-9]{1,32}"
              maxlength="32"
              :required="enabled"
            />
          </label>
          <label>
            应用私钥
            <el-input
              type="password"
              v-model="privateKey"
              spellcheck="false"
              maxlength="8192"
              autocomplete="new-password"
              placeholder="RSA2 应用私钥"
            />
          </label>
          <label>
            支付宝公钥
            <el-input
              :rows="4"
              v-model="publicKey"
              spellcheck="false"
              maxlength="8192"
              autocomplete="off"
              placeholder="支付宝公钥"
              type="textarea"
            />
          </label>
        </div>
        <p>
          密钥只可写入。首次配置请同时填写两项，更新时留空保留。环境由部署决定，沙箱和正式收款分开保存。关停后在途订单仍需查账。
        </p>
        <el-checkbox v-model="enabled"> 启用支付宝收款</el-checkbox>
        <div class="row">
          <el-button native-type="submit" type="primary">保存支付宝设置</el-button>
          <el-button native-type="button" @click="load()">重新加载</el-button>
          <el-button
            v-if="data.configured || data.app_id || data.seller_id"
            native-type="button"
            plain
            @click="save(true)"
            type="danger"
          >
            关停并清除
          </el-button>
        </div>
      </fieldset>
    </el-form>
  </State>
</template>
