<script setup lang="ts">
import DataColumn from '../components/DataColumn.vue';
import { ElTable } from 'element-plus';
import { ref } from 'vue';
import { api, oauth, time, label, useAction } from '../api';
import { useStore } from '../store';
import Listing from '../components/Listing.vue';
import LoginMethods from '../components/LoginMethods.vue';
const s = useStore(),
  { act, busy } = useAction(),
  tab = ref('login');
const tabs = s.user?.is_admin
  ? { login: '登录方式', sessions: '有效会话' }
  : {
      login: '登录方式',
      spaces: '我的空间',
      invitations: '待接受邀请',
      identities: 'Git 绑定',
      sessions: '有效会话',
    };
function remove(id: string, refresh: () => void) {
  const identity = tab.value === 'identities';
  act(
    async () => {
      await api('/me/' + tab.value + '/' + id, 'DELETE');
      refresh();
    },
    '操作成功',
    identity ? '解绑会影响 Git 身份验证和例外权限，并注销其他会话。确认继续？' : '确认注销该设备的登录会话？',
  );
}
</script>
<template>
  <div class="stack">
    <div class="row">
      <el-avatar class="avatar" :size="32">{{
        (s.user?.email || s.user?.github_login || s.user?.phone_masked || '我')[0].toUpperCase()
      }}</el-avatar>
      <b>{{ s.user?.email || '未绑定邮箱' }}</b>
      <el-tag v-if="s.user?.is_admin" class="badge" :disable-transitions="true">平台管理员</el-tag>
    </div>
    <el-tabs v-model="tab" class="tabs">
      <el-tab-pane v-for="(t, key) in tabs" :key="key" :name="key" :label="t" />
    </el-tabs>
    <p v-if="tab === 'invitations'">请在 48 小时内通过邀请邮件中的链接确认加入，失效后需重新邀请。</p>
    <p v-if="tab === 'identities'">
      仅显示已配置 OAuth 的授权实例。请使用个人 Git 身份绑定，勿使用机器人账号。
    </p>
    <LoginMethods v-if="tab === 'login'" />
    <Listing
      v-else
      :key="tab"
      :path="tab === 'spaces' ? '/spaces' : '/me/' + tab"
      :search="tab === 'sessions' ? '' : tab === 'identities' ? '搜索实例地址' : '搜索空间名称'"
      sort
      :hint="
        tab === 'identities'
          ? '暂无可绑定实例。团队可联系平台管理员配置 Git 登录。个人空间接入仓库无需绑定。'
          : '暂无记录。'
      "
    >
      <template #default="{ items, refresh }">
        <el-table class="records" :data="items" row-key="id"
          ><template v-if="tab === 'sessions'">
            <DataColumn label="会话" min-width="140" v-slot="{ row: r }">
              {{ r.current ? '当前设备' : r.id.slice(0, 8) }}
            </DataColumn>

            <DataColumn label="创建时间" min-width="165" v-slot="{ row: r }">
              {{ time(r.created_at) }}
            </DataColumn>

            <DataColumn label="到期时间" min-width="165" v-slot="{ row: r }">
              {{ time(r.expires_at) }}
            </DataColumn>

            <DataColumn label="操作" min-width="148" v-slot="{ row: r }">
              <el-button
                v-if="!r.current"
                :disabled="busy"
                class="link"
                @click="remove(r.id, refresh)"
                link
                type="danger"
              >
                注销会话 </el-button
              ><span v-else>当前登录</span>
            </DataColumn>
          </template>
          <template v-else-if="tab === 'identities'">
            <DataColumn label="Git 实例" min-width="240" v-slot="{ row: r }">
              {{ s.provider(r.provider)?.label || r.provider }} · {{ r.base_url }}
              <div class="mono">{{ r.instance_id }}</div>
              <p v-if="r.provider === 'forgejo'">
                Forgejo OAuth 可能授予完整账号权限，仅在信任此实例和客户端时绑定。
              </p>
            </DataColumn>

            <DataColumn label="外部用户 ID" min-width="130" v-slot="{ row: r }">
              {{ r.external_id || '未绑定' }}
            </DataColumn>

            <DataColumn label="操作" min-width="148" v-slot="{ row: r }">
              <el-button
                v-if="r.external_id"
                class="link"
                :disabled="busy"
                @click="remove(r.id, refresh)"
                link
                type="danger"
              >
                解除绑定 </el-button
              ><el-button
                v-else-if="s.provider(r.provider)?.enabled && s.provider(r.provider)?.oauth"
                class="link"
                :disabled="busy"
                @click="act(() => oauth(r.instance_id, 'bind'))"
                link
                type="primary"
              >
                绑定账号
              </el-button>
            </DataColumn>
          </template>
          <template v-else>
            <DataColumn label="空间名称" min-width="170" v-slot="{ row: r }">
              {{ r.name }}
            </DataColumn>

            <DataColumn label="角色" min-width="100" v-slot="{ row: r }">
              {{ label(r.role) }}
            </DataColumn>

            <DataColumn :label="tab === 'spaces' ? '操作' : '到期时间'" min-width="130" v-slot="{ row: r }">
              <template v-if="tab === 'spaces'"
                ><span v-if="r.id === s.sid">当前空间</span
                ><el-button v-else class="link" @click="act(() => s.refresh(r.id))" link type="primary"
                  >切换空间</el-button
                ></template
              ><template v-else>{{ time(r.expires_at) }}</template>
            </DataColumn>
          </template></el-table
        >
      </template>
    </Listing>
  </div>
</template>
