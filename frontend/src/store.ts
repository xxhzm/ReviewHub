import { defineStore } from 'pinia';
import { computed, ref } from 'vue';
import type { Company } from './saas';
import { api, all, type Space, type Repo, type User, type GitProvider, type Row } from './api';
const url = new URL(location.href);
// Discard cashier return parameters before any invite, login or router processing.
if (/^\/company\/?$/i.test(url.pathname) && (url.search || url.hash)) {
  url.search = '';
  url.hash = '';
  history.replaceState(history.state, '', url);
}
const invitation_id = url.searchParams.get('invite_id'),
  token = new URLSearchParams(url.hash.slice(1)).get('invite_token');
const quickMessages = new Map([
  ['github', 'GitHub 授权未完成或已过期。请重新授权，或换用其他登录方式。'],
  ['github_link', '请先登录原账号，再到「账号与空间 → 登录方式」绑定 GitHub。账号不会自动合并。'],
  ['github_registration', '暂未开放 GitHub 注册。请先用已有账号登录，或通过邀请邮件注册后绑定。'],
]);
export const quickError = ref(quickMessages.get(url.searchParams.get('quick_error') || '') || '');
if (token || invitation_id || url.searchParams.has('quick_error')) {
  url.searchParams.delete('invite_id');
  url.searchParams.delete('quick_error');
  url.hash = '';
  history.replaceState(history.state, '', url);
}
export const invitation = ref(invitation_id && token ? { invitation_id, token } : null);
export const useStore = defineStore('session', () => {
  const user = ref<User>(),
    providers = ref<GitProvider[]>([]),
    spaces = ref<Space[]>([]),
    repos = ref<Repo[]>([]),
    sid = ref(''),
    rid = ref(''),
    access = ref<Row>({});
  const landing = computed(() => (user.value?.is_admin ? '/system/overview' : '/dashboard'));
  const space = computed(() => spaces.value.find((s) => s.id === sid.value));
  const personal = computed(() => space.value?.kind === 'personal');
  const billingLabel = computed(() => (personal.value ? '个人用量' : '企业中心'));
  const repo = computed(() => repos.value.find((r) => r.id === rid.value));
  const provider = (name?: string) => providers.value.find((entry) => entry.provider === name);
  const profile = computed(() => provider(repo.value?.provider));
  const manage = computed(() => ['owner', 'admin'].includes(space.value?.role || ''));
  // Keep private contact, balance and review details local to the company page.
  function summary({
    managed,
    entitled,
    status,
    repo_limit,
    repo_count,
    member_count,
    member_limit,
  }: Company) {
    return { managed, entitled, status, repo_limit, repo_count, member_count, member_limit };
  }
  const company = ref<ReturnType<typeof summary>>();
  const canConnect = computed(
    () =>
      manage.value &&
      !!company.value &&
      (!company.value.managed ||
        (company.value.entitled && (personal.value || company.value.repo_count < company.value.repo_limit))),
  );
  const seatsFull = computed(
    () =>
      !company.value ||
      (company.value.managed &&
        (!company.value.entitled || company.value.member_count >= company.value.member_limit)),
  );
  let companyRequest = 0;
  async function refreshCompany() {
    const request = ++companyRequest;
    try {
      const data = await api<Company>('/companies/' + sid.value);
      if (request === companyRequest && data.space_id === sid.value) company.value = summary(data);
      return data;
    } catch (error) {
      if (request === companyRequest) company.value = undefined;
      throw error;
    }
  }
  const can = (p: string) => !!access.value.permissions?.includes(p);
  const base = computed(() => '/repos/' + rid.value);
  let change = 0;
  function clear() {
    change++;
    companyRequest++;
    company.value = undefined;
    user.value = undefined;
    spaces.value = [];
    providers.value = [];
    repos.value = [];
    sid.value = '';
    rid.value = '';
    access.value = {};
  }
  async function selectRepo(id: string) {
    const version = ++change;
    const next = id ? await api('/repos/' + id + '/effective-permissions') : {};
    if (version !== change) return;
    access.value = next;
    rid.value = id;
  }
  async function refresh(spaceId?: string, repoId?: string) {
    const version = ++change;
    const [available, platforms] = await Promise.all([
      all<Space>('/spaces'),
      api<{ items: GitProvider[]; total: number }>('/git-providers'),
    ]);
    const wanted = spaceId || sid.value || localStorage.getItem('reviewhub-space');
    const id =
      available.find((s) => s.id === wanted)?.id ||
      available.find((s) => s.kind === 'team')?.id ||
      available[0]?.id ||
      '';
    const [list, rights] = id
      ? await Promise.all([
          all<Repo>('/repos', { space_id: id }),
          api<Company>('/companies/' + id).catch(() => undefined),
        ])
      : [[], undefined];
    const selected =
      list.find((r) => r.id === (repoId || rid.value)) || list.find((r) => r.status === 'active') || list[0];
    const next = selected ? await api('/repos/' + selected.id + '/effective-permissions') : {};
    if (version !== change) return;
    providers.value = platforms.items;
    spaces.value = available;
    companyRequest++;
    company.value = rights?.space_id === id ? summary(rights) : undefined;
    repos.value = list;
    sid.value = id;
    rid.value = selected?.id || '';
    access.value = next;
    localStorage.setItem('reviewhub-space', id);
  }
  return {
    user,
    landing,
    providers,
    provider,
    profile,
    spaces,
    repos,
    sid,
    rid,
    space,
    personal,
    billingLabel,
    repo,
    access,
    manage,
    canConnect,
    seatsFull,
    company,
    refreshCompany,
    base,
    can,
    clear,
    selectRepo,
    refresh,
  };
});
