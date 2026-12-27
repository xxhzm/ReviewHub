<script setup lang="ts">
import DataColumn from '../components/DataColumn.vue';
import { ElTable } from 'element-plus';
import { ref } from 'vue';
import { api, useAction, type Row } from '../api';
import Listing from '../components/Listing.vue';
const list = ref<InstanceType<typeof Listing>>();
const target = ref<Row>(),
  client = ref(''),
  secret = ref(''),
  version = ref<number>(),
  { busy, act } = useAction();
function configure(row: Row) {
  version.value = row.version ?? undefined;
  target.value = row;
  client.value = '';
  secret.value = '';
}
function save() {
  act(
    async () => {
      await api('/git-instances/' + target.value?.id + '/oauth', 'PUT', {
        client_id: client.value,
        client_secret: secret.value,
        version: version.value,
      });
      list.value?.reload();
      target.value = undefined;
      secret.value = '';
    },
    'OAuth 已配置',
    '仅允许受信任的身份提供方，继续将更新登录配置。',
  );
}
const origin = location.origin;
</script>
<template>
  <div class="stack">
    <el-alert class="notice" :closable="false" show-icon type="info">
      仅配置 Git
      身份登录。企业需先接入实例并邀请平台管理员获得该团队的登录配置权限。仓库授权与评审由对应空间的用户管理。
    </el-alert>
    <Listing ref="list" path="/system/git-oauth" search="搜索实例地址" hint="暂无获授权的 Git 登录实例。">
      <template #default="{ items }">
        <el-table class="records" :data="items" row-key="id">
          <DataColumn label="团队" min-width="130" v-slot="{ row: i }">
            {{ i.space_name }}
          </DataColumn>

          <DataColumn label="Git 平台" min-width="130" v-slot="{ row: i }">
            {{ i.provider }}
          </DataColumn>

          <DataColumn label="实例地址" min-width="230" v-slot="{ row: i }">
            {{ i.base_url }}
            <p class="mono">{{ i.id }}</p>
          </DataColumn>

          <DataColumn label="登录配置" min-width="115" v-slot="{ row: i }">
            {{ i.version ? '已配置 · v' + i.version : '未配置' }}
          </DataColumn>

          <DataColumn label="操作" min-width="148" v-slot="{ row: i }">
            <el-button class="link" @click="configure(i)" link type="primary">配置 OAuth</el-button>
          </DataColumn>
        </el-table>
      </template></Listing
    >
  </div>
  <el-dialog
    :model-value="!!target"
    title="OAuth 客户端"
    @close="
      target = undefined;
      secret = '';
    "
  >
    <el-form class="stack" @submit.prevent="save">
      <el-alert
        v-if="target?.provider === 'forgejo'"
        class="notice"
        :closable="false"
        show-icon
        type="warning"
      >
        Forgejo 的 OAuth 令牌可能具有该用户的全部权限。仅为可信实例启用，ReviewHub 只用令牌查询账号 ID。
      </el-alert>
      <p>在 Git 平台登记以下回调地址</p>
      <pre>{{ origin }}/api/v1/auth/oauth/{{ target?.id }}/callback</pre>
      <label>
        客户端 ID
        <el-input required v-model="client" />
      </label>
      <label>
        客户端密钥
        <el-input type="password" required autocomplete="new-password" v-model="secret" />
      </label>
      <el-button :disabled="busy" native-type="submit" type="primary">保存授权配置</el-button>
    </el-form>
  </el-dialog>
</template>
