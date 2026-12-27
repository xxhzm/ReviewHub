<script setup lang="ts">
import DataColumn from '../components/DataColumn.vue';
import { ElTable } from 'element-plus';
import { computed, ref } from 'vue';
import { Plus } from '@lucide/vue';
import { api, all, time, label, useAction, type Row } from '../api';
import { useStore } from '../store';
import Listing from '../components/Listing.vue';
import Roles from '../components/Roles.vue';
const s = useStore(),
  tab = ref('space'),
  list = ref<InstanceType<typeof Listing>>();
const space = '/spaces/' + s.sid,
  repo = computed(() => tab.value === 'repo'),
  base = computed(() => (repo.value ? s.base : space));
const team = computed(() => (repo.value ? s.repo?.mode === 'team' : s.space?.kind === 'team'));
const owner = computed(() => (repo.value ? s.can('owner') : s.space?.role === 'owner'));
const allowed = computed(() => team.value && (repo.value ? s.can('invite') : s.manage));
const powers: Record<string, string> = {
  view: '查看',
  manage: '管理',
  connect: '接入',
  invite: '授权',
  request: '申请',
  approve: '审批',
  merge: '合并',
  owner: '所有权',
  audit: '审计',
};
const roles = computed(() => ['observer', 'developer', 'reviewer', ...(owner.value ? ['admin'] : [])]);
const { busy, act } = useAction(),
  dialog = ref(''),
  role = ref('observer'),
  email = ref(''),
  user = ref(''),
  version = ref(0),
  candidates = ref<Row[]>([]),
  preview = ref<Row>();
function open(action: string, row?: Row) {
  email.value = row?.email || '';
  user.value = row?.user_id || '';
  version.value = row?.version || 0;
  role.value = row?.role || 'observer';
  if (action === '授权仓库成员')
    act(async () => {
      const [members, existing] = await Promise.all([all(space + '/members'), all(s.base + '/members')]);
      candidates.value = members.filter((m) => m.active && !existing.some((r) => r.user_id === m.user_id));
      dialog.value = action;
    });
  else dialog.value = action;
}
async function refresh() {
  dialog.value = '';
  list.value?.reload();
  await s.refresh();
}
function submit() {
  const invite = dialog.value === '邀请成员';
  act(
    async () => {
      if (invite)
        await api(space + '/invitations', 'POST', {
          email: email.value.trim().toLowerCase(),
          role: role.value,
        });
      else
        await api(base.value + '/members/' + user.value, 'PUT', {
          version: version.value,
          role: role.value,
          active: true,
        });
      if (invite) tab.value = 'invites';
      await refresh();
    },
    invite ? '邀请已发送' : '授权已更新',
    invite ? '确认向该邮箱发送 48 小时有效的团队邀请？' : '将授予所选角色权限，已有审批可能失效。确认继续？',
  );
}
function change(row: Row, transfer = false) {
  const body = transfer
    ? { user_id: row.user_id, version: repo.value ? s.repo?.version : s.space?.version }
    : { active: !row.active, version: row.version, role: row.role };
  const path = base.value + (transfer ? '/transfer' : '/members/' + row.user_id);
  act(
    async () => {
      await api(path, transfer ? 'POST' : 'PUT', body);
      await refresh();
    },
    '已更新',
    transfer
      ? '确认将所有权移交给 ' + row.email + '？你将成为管理员。'
      : row.active
        ? '确认停用 ' +
          row.email +
          '？相关审批可能失效。' +
          (repo.value ? '' : '该成员的所有仓库权限也会被停用，恢复后需逐仓授权。')
        : '确认重新启用该成员？',
  );
}
function revoke(id: string) {
  act(
    async () => {
      await api(space + '/invitations/' + id, 'DELETE');
      await refresh();
    },
    '已撤回',
    '确认撤回邀请？原邮件链接将失效。',
  );
}
function inspect(row: Row) {
  act(async () => {
    preview.value = {
      ...(await api(s.base + '/effective-permissions?user_id=' + row.user_id)),
      email: row.email,
    };
  });
}
</script>
<template>
  <el-tabs v-model="tab" class="tabs">
    <el-tab-pane name="space" label="空间成员" />
    <el-tab-pane v-if="s.manage && s.space?.kind === 'team'" name="invites" label="邀请记录" />
    <template v-if="s.repo">
      <el-tab-pane name="repo" label="仓库成员" />
      <el-tab-pane name="roles" label="仓库角色矩阵" />
    </template>
  </el-tabs>
  <Roles v-if="tab === 'roles'" />
  <div v-else class="stack">
    <el-alert class="notice" :closable="false" show-icon type="info">
      {{
        team ? '加入空间后仍需逐仓授权。仓库的本地权限不会替代 Git 原生权限。' : '个人模式仅允许所有者访问。'
      }}
    </el-alert>
    <Listing
      :key="tab"
      ref="list"
      :path="base + (tab === 'invites' ? '/invitations' : '/members')"
      search="按邮箱筛选"
      sort
      hint="暂无记录，请检查成员或邀请状态。"
    >
      <template #tools>
        <el-button
          v-if="allowed && (repo || !s.seatsFull)"
          :disabled="busy"
          @click="open(repo ? '授权仓库成员' : '邀请成员')"
          type="primary"
        >
          <Plus />
          {{ repo ? '授权仓库成员' : '邀请成员' }}
        </el-button>
      </template>
      <template #default="{ items }">
        <el-table class="records" :data="items" row-key="id">
          <DataColumn label="邮箱" min-width="178" v-slot="{ row: r }">
            {{ r.email }} {{ r.user_id === s.user?.id ? '（我）' : '' }}
          </DataColumn>

          <DataColumn label="角色" min-width="100" v-slot="{ row: r }">
            {{ label(r.role) }}
          </DataColumn>

          <DataColumn label="状态" min-width="110" v-slot="{ row: r }">
            {{
              tab === 'invites'
                ? r.status === 'pending'
                  ? '待接受'
                  : label(r.status)
                : r.active
                  ? '有效'
                  : '已停用'
            }}
          </DataColumn>

          <DataColumn
            :label="tab === 'invites' ? '失效时间' : '加入时间'"
            min-width="130"
            v-slot="{ row: r }"
          >
            {{ time(r.expires_at || r.created_at) }}
          </DataColumn>

          <DataColumn label="操作" min-width="148" v-slot="{ row: r }">
            <template v-if="tab === 'invites'"
              ><el-button class="link" v-if="r.status === 'pending'" @click="revoke(r.id)" link type="danger"
                >撤回</el-button
              ><span v-else>—</span></template
            ><template v-else
              ><el-button
                class="link"
                v-if="repo && r.active && (s.can('invite') || r.user_id === s.user?.id)"
                @click="inspect(r)"
                link
                type="primary"
              >
                实际权限 </el-button
              ><template v-if="allowed && roles.includes(r.role) && r.user_id !== s.user?.id">
                <el-button v-if="r.active" class="link" @click="open('调整角色', r)" link type="primary"
                  >调整角色</el-button
                >
                <el-button
                  v-if="r.active || repo || !s.seatsFull"
                  class="link"
                  @click="change(r)"
                  link
                  :type="r.active ? 'danger' : 'primary'"
                >
                  {{ r.active ? '停用' : '重新启用' }}
                </el-button>
                <el-button class="link" v-if="owner && r.active" @click="change(r, true)" link type="primary"
                  >移交所有权</el-button
                >
              </template></template
            >
          </DataColumn>
        </el-table>
      </template>
    </Listing>
  </div>
  <el-dialog destroy-on-close :model-value="!!dialog" :title="dialog" @close="dialog = ''">
    <el-form class="stack" @submit.prevent="submit">
      <label v-if="dialog === '邀请成员'">
        成员邮箱
        <el-input v-model="email" type="email" required />
      </label>
      <div v-else-if="dialog === '授权仓库成员'" class="field">
        选择空间成员
        <el-select v-model="user" aria-label="选择空间成员">
          <el-option
            value=""
            :label="candidates.length ? '选择有效成员' : '暂无未授权成员，请先发送空间邀请'"
          />
          <el-option v-for="m in candidates" :value="m.user_id" :key="m.user_id" :label="m.email" />
        </el-select>
      </div>
      <p v-else>{{ email }}</p>
      <div class="field">
        成员角色
        <el-select v-model="role" aria-label="成员角色">
          <el-option v-for="r in roles" :value="r" :key="r" :label="label(r)" />
        </el-select>
      </div>
      <el-button
        :disabled="busy || (dialog === '授权仓库成员' && !user)"
        native-type="submit"
        type="primary"
        >{{ dialog === '邀请成员' ? '发送邀请' : '保存授权' }}</el-button
      >
    </el-form>
  </el-dialog>
  <el-dialog destroy-on-close :model-value="!!preview" title="实际仓库权限" @close="preview = undefined">
    <p>{{ preview?.email }} · {{ label(preview?.role) }}</p>
    <div class="row">
      <el-tag class="badge" v-for="p in preview?.permissions" :key="p" :disable-transitions="true">{{
        powers[p] || p
      }}</el-tag>
    </div>
    <p>审批指派、作者身份和 Git 原生权限会另行验证。</p>
  </el-dialog>
</template>
