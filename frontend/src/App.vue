<script setup lang="ts">
import { computed, ref, onMounted, watch, watchEffect, nextTick, provide } from 'vue';
import { useRoute, useRouter } from 'vue-router';
import {
  Bell,
  Menu,
  X,
  Plus,
  LogOut,
  Building2,
  UserRound,
  Wallet,
  BookMarked,
  ShieldCheck,
} from '@lucide/vue';
import Login from './pages/Login.vue';
import State from './components/State.vue';
import { useStore, invitation, quickError } from './store';
import { api, ApiError, message, useAction, type User } from './api';
import { pages } from './routes';
const s = useStore(),
  route = useRoute(),
  router = useRouter();
const isSite = computed(() => !!route.meta.site);
const isLogin = computed(() => !!route.meta.login);
const platform = computed(() => !!s.user?.is_admin);
const groups = computed(() =>
  platform.value ? ['平台运维', '业务管理', '财务管理'] : ['概览', '评审', '配置', '管理'],
);
const accountLabel = computed(() => (platform.value ? '账号安全' : '账号与空间'));
const showQuota = computed(() =>
  ['/dashboard', '/repos', '/members', '/agents', '/connect'].includes(String(route.meta.path || '')),
);
const visiblePages = computed(() =>
  pages.filter(
    (p) =>
      p.platform === platform.value &&
      (p.path !== '/company' || s.company?.managed) &&
      (p.path !== '/members' || !s.personal) &&
      (p.path !== '/exceptions' || (!s.personal && s.profile?.pull_requests)),
  ),
);
function title(path: string, name: unknown) {
  if (path === '/company') return s.billingLabel;
  if (path === '/account') return accountLabel.value;
  if (path === '/policy' && s.profile?.pull_requests === false) return 'Commit 策略';
  return name;
}
watchEffect(() => {
  const name = title(route.path, route.meta.title);
  document.title = route.meta.home ? String(name) : String(name || 'ReviewHub') + ' · ReviewHub';
});
const loading = ref(true),
  error = ref(''),
  menu = ref(false),
  dialog = ref(false),
  name = ref('');
const { busy, act } = useAction();
provide('createTeam', () => {
  dialog.value = true;
});
const identity = computed(
  () => s.user?.email || s.user?.github_login || s.user?.phone_masked || '未绑定邮箱',
);
async function start() {
  loading.value = true;
  error.value = '';
  const afterAuth = sessionStorage.getItem('reviewhub-post-auth');
  sessionStorage.removeItem('reviewhub-post-auth');
  try {
    await router.isReady();
    s.user = await api<User>('/me');
    if (!platform.value) await s.refresh();
    if (
      afterAuth ||
      isLogin.value ||
      (route.path === '/' && (invitation.value || quickError.value)) ||
      (platform.value && !route.meta.site && !route.meta.platform && route.path !== '/account')
    ) {
      await router.replace(s.landing);
    }
  } catch (e) {
    s.clear();
    if (!(e instanceof ApiError && e.status === 401)) error.value = message(e);
    else if (route.path === '/' && (invitation.value || quickError.value)) await router.replace('/login');
  } finally {
    loading.value = false;
  }
}
onMounted(start);
router.beforeEach((to) => {
  if (!s.user || to.meta.site) return;
  if (to.meta.login || (platform.value && !to.meta.platform && to.path !== '/account')) return s.landing;
});
window.addEventListener('expired', () => {
  s.clear();
  router.replace('/login');
});
const navigation = ref<HTMLElement>(),
  toggle = ref<import('element-plus').ButtonInstance>();
watch(menu, async (open) => {
  await nextTick();
  if (open) navigation.value?.querySelector<HTMLButtonElement>('.close-nav')?.focus();
  else toggle.value?.ref?.focus();
});
watch(
  () => route.path,
  () => {
    menu.value = false;
    if (s.sid && showQuota.value)
      void s.refreshCompany().catch(() => {
        /* Inline retry shown below. */
      });
  },
);
function resize() {
  if (innerWidth > 900) menu.value = false;
}
window.addEventListener('resize', resize);
function logout() {
  act(async () => {
    await api('/auth/logout', 'POST');
    s.clear();
    localStorage.removeItem('reviewhub-space');
    await router.replace('/login');
  });
}
function changeSpace(id: string) {
  act(async () => {
    await s.refresh(id);
    await router.push(route.path === '/company' && s.company?.managed ? '/company' : '/dashboard');
  });
}
function changeRepo(id: string) {
  act(async () => {
    await s.selectRepo(id);
    if (route.params.id) await router.push('/runs');
  });
}
function createSpace() {
  act(async () => {
    const space = await api('/spaces', 'POST', { name: name.value.trim() });
    dialog.value = false;
    name.value = '';
    await s.refresh(space.id);
    await router.push(s.company?.managed ? '/company' : '/dashboard');
  }, '团队已创建');
}
function join() {
  act(async () => {
    if (!invitation.value) return;
    const res = await api(
      '/invitations/' + encodeURIComponent(invitation.value.invitation_id) + '/accept',
      'POST',
      { token: invitation.value.token },
    );
    invitation.value = null;
    if (platform.value) {
      await router.push('/system/git-oauth');
      return;
    }
    await s.refresh(res.space_id);
    await router.push('/dashboard');
  }, '已加入团队');
}
</script>
<template>
  <router-view v-if="isSite" />
  <State v-else :loading="loading" :error="error" @retry="start">
    <Login v-if="!s.user || isLogin" @login="start" />
    <template v-else>
      <a class="skip" href="#content">跳到主要内容</a>
      <div v-if="menu" class="shade" @click="menu = false" />
      <aside ref="navigation" id="sidebar" :class="{ open: menu }" @keydown.esc="menu = false">
        <el-button class="mobile icon close-nav" aria-label="关闭导航" @click="menu = false" link
          ><X
        /></el-button>
        <router-link class="brand" to="/" title="返回官网首页">
          <img src="/brand.svg" alt="" />
          ReviewHub
        </router-link>
        <div v-if="platform" class="platform-role"><ShieldCheck />平台管理员</div>
        <div v-else class="switch">
          <UserRound v-if="s.personal" />
          <Building2 v-else />
          <el-select
            aria-label="切换空间"
            :disabled="busy"
            :model-value="s.sid"
            @change="changeSpace"
            class="space-picker"
            :data-space-id="s.sid"
          >
            <el-option v-for="a in s.spaces" :value="a.id" :key="a.id" :label="a.name" />
          </el-select>

          <el-button
            title="创建团队"
            aria-label="创建团队"
            @click="
              menu = false;
              dialog = true;
            "
            text
          >
            <Plus />
          </el-button>
        </div>
        <nav class="workspace-nav" aria-label="工作区导航">
          <el-menu :default-active="route.params.id ? '/runs' : route.path">
            <el-menu-item-group v-for="group in groups" :key="group" :title="group">
              <el-menu-item
                v-for="p in visiblePages.filter((p) => p.group === group)"
                :key="p.path"
                :index="p.path"
              >
                <router-link :to="p.path">
                  <component :is="s.personal && p.path === '/company' ? Wallet : p.icon" />
                  {{ title(p.path, p.title) }}
                </router-link>
              </el-menu-item>
            </el-menu-item-group>
          </el-menu>
        </nav>
        <div class="account">
          <router-link to="/account">
            <el-avatar class="avatar" :size="30">{{ identity[0].toUpperCase() }}</el-avatar>
            <span class="truncate">{{ identity }}</span>
          </router-link>
          <el-button aria-label="退出登录" title="退出登录" @click="logout" text><LogOut /></el-button>
        </div>
      </aside>
      <div class="main" :inert="menu">
        <header>
          <el-button
            class="mobile"
            ref="toggle"
            aria-controls="sidebar"
            :aria-expanded="menu"
            aria-label="打开导航"
            @click="menu = true"
            text
          >
            <Menu />
          </el-button>
          <strong class="row platform-name" v-if="platform"><ShieldCheck />平台管理中心</strong>
          <template v-else>
            <BookMarked />
            <el-select
              aria-label="切换仓库"
              :model-value="s.rid"
              :disabled="busy || !s.repos.length"
              @change="changeRepo"
              placeholder="暂无授权仓库"
              class="repo-picker"
            >
              <el-option v-if="!s.repos.length" value="" label="暂无授权仓库" />
              <el-option
                v-for="r in s.repos"
                :value="r.id"
                :key="r.id"
                :label="r.path + ' ' + (r.status === 'detached' ? '（已解绑）' : '')"
              />
            </el-select>
          </template>
          <div class="grow" />
          <router-link v-if="!platform" to="/notifications" aria-label="站内通知" title="站内通知"
            ><Bell
          /></router-link>
          <router-link to="/account" class="avatar" :aria-label="accountLabel" :title="accountLabel">
            {{ identity[0].toUpperCase() }}
          </router-link>
          <el-button class="mobile" aria-label="退出账号" @click="logout" text><LogOut /></el-button>
        </header>
        <main id="content">
          <el-alert
            v-if="quickError"
            role="alert"
            type="error"
            class="notice with-actions"
            show-icon
            :closable="false"
            ><template #title
              ><span class="row"
                >{{ quickError }}
                <router-link to="/account" @click="quickError = ''">查看登录方式</router-link>
                <el-button class="link" @click="quickError = ''" link type="primary">关闭</el-button></span
              ></template
            ></el-alert
          >
          <el-alert
            v-if="invitation"
            type="info"
            role="note"
            class="notice with-actions"
            show-icon
            :closable="false"
            ><template #title
              ><span class="row"
                ><template v-if="s.user.email">
                  <template v-if="platform">接受邀请后仅可配置该团队的 Git 登录，不能管理仓库。</template>
                  <template v-else>使用 {{ s.user.email }} 接受邮件中的团队邀请？</template>
                  <el-button :disabled="busy" @click="join" type="primary">接受邀请</el-button>
                </template>
                <router-link v-else to="/account">请先绑定收到邀请的邮箱</router-link>
                <el-button @click="logout">切换账号</el-button>
                <el-button @click="invitation = null">忽略</el-button></span
              ></template
            ></el-alert
          >
          <div class="title">
            <h1>{{ title(route.path, route.meta.title) }}</h1>
            <div id="actions" class="row" />
          </div>
          <el-alert
            v-if="!s.company && !platform && !route.meta.platform && route.meta.path !== '/company'"
            type="warning"
            role="note"
            class="notice with-actions"
            show-icon
            :closable="false"
            ><template #title
              ><span class="row">
                空间权益加载失败，部分操作暂不可用。
                <el-button class="link" @click="act(s.refreshCompany)" link type="primary"
                  >重试</el-button
                ></span
              ></template
            ></el-alert
          >
          <el-alert
            v-if="s.company?.managed && !s.personal && showQuota"
            :type="!s.company.entitled ? 'warning' : 'info'"
            role="note"
            class="notice with-actions"
            show-icon
            :closable="false"
            ><template #title
              ><span class="row"
                ><template v-if="!s.company.entitled">
                  当前团队暂无有效权益，新增仓库、成员和模型调用已暂停。仍可查看历史报告。
                </template>
                <template v-else>
                  仓库 {{ s.company.repo_count }} / {{ s.company.repo_limit }}
                  {{ s.company.repo_count >= s.company.repo_limit ? '（已满）' : '' }} · 席位
                  {{ s.company.member_count }} / {{ s.company.member_limit }}
                  {{ s.seatsFull ? '（已满）' : '' }}
                </template>
                <router-link to="/company">查看企业权益 →</router-link></span
              ></template
            ></el-alert
          >
          <State v-if="route.meta.platform && !platform" empty hint="仅系统管理员可访问。" />
          <State
            v-else-if="route.meta.repo && !s.repo"
            empty
            :hint="
              s.personal
                ? '接入你的第一个 Git 仓库后，即可配置评审。'
                : '当前空间暂无授权仓库，请联系仓库管理员授权。'
            "
          >
            <template #extra>
              <el-button v-if="s.canConnect" type="primary" to="/connect" tag="router-link"
                >接入仓库</el-button
              >
            </template>
          </State>
          <State
            v-else-if="route.path === '/exceptions' && !s.profile?.pull_requests"
            empty
            hint="此平台不支持 PR 例外。请在评审记录中查看提交报告。"
          />
          <router-view v-else :key="route.fullPath + s.sid + (route.path === '/connect' ? '' : s.rid)" />
        </main>
      </div>
      <el-dialog v-if="!platform" v-model="dialog" title="创建团队空间" width="420px">
        <el-form class="stack" @submit.prevent="createSpace">
          <label>
            团队名称
            <el-input required maxlength="80" v-model="name" placeholder="输入团队名称" />
          </label>
          <el-button :disabled="busy" native-type="submit" type="primary">创建团队</el-button>
        </el-form>
      </el-dialog>
    </template>
  </State>
</template>

<style scoped>
.platform-role,
.platform-name {
  display: flex;
  align-items: center;
  gap: 9px;
  color: var(--ink);
}
.platform-role {
  padding: 12px;
  background: var(--pale);
  border-radius: 6px;
  color: var(--accent-hover);
  font-weight: 600;
}
.platform-name svg {
  color: var(--accent);
}
</style>
