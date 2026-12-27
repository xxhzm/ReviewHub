import { ref, onMounted, onUnmounted, onScopeDispose, shallowRef } from 'vue';
import { ElMessage, ElMessageBox } from 'element-plus';
export type Row = Record<string, any>;
export type Page = { items: Row[]; total: number };
export type User = {
  id: string;
  email: string;
  is_admin: boolean;
  phone_masked: string | null;
  github_login: string | null;
  has_password: boolean;
};
export type Space = { id: string; name: string; kind: string; role: string; version: number };
export type GitProvider = {
  provider: string;
  label: string;
  enabled: boolean;
  api: string;
  strict: false;
  oauth: boolean;
  personal: boolean;
  pull_requests: boolean;
  remote_status: boolean;
  verification: 'live' | 'contract' | 'bridge';
  description: string;
  placeholder: string;
};
export type Repo = {
  id: string;
  space_id: string;
  path: string;
  base_url: string;
  provider: string;
  status: string;
  mode: string;
  version: number;
  default_branch: string;
  instance_id: string;
  external_id: string;
};
export class ApiError extends Error {
  constructor(
    public status: number,
    msg: string,
  ) {
    super(msg);
  }
}
export async function api<T = Row>(path: string, method = 'GET', data?: unknown): Promise<T> {
  const write = method !== 'GET';
  let response: Response;
  try {
    response = await fetch((path.startsWith('/health/') ? '' : '/api/v1') + path, {
      method,
      credentials: 'same-origin',
      cache: 'no-store',
      headers: write
        ? {
            'Content-Type': 'application/json',
            'Idempotency-Key': Array.from(crypto.getRandomValues(new Uint32Array(4))).join('-'),
          }
        : {},
      body: write ? JSON.stringify(data) : undefined,
      signal: AbortSignal.timeout(95000),
    });
  } catch {
    throw new Error('连接中断或请求超时，请检查网络并刷新状态。');
  }
  const body = await response.json().catch(() => null);
  if (!response.ok) {
    if (response.status === 401 && !path.startsWith('/auth/') && path !== '/me')
      window.dispatchEvent(new Event('expired'));
    const defaults: Record<number, string> = {
      401: '请重新登录',
      403: '没有此操作的权限',
      409: '状态已更新，请刷新后重试',
      422: '请检查填写的格式',
      429: '请求频繁，请稍后再试',
      503: '服务暂不可用',
    };
    throw new ApiError(
      response.status,
      (body?.message || defaults[response.status] || '请求失败 ' + response.status) +
        (body?.trace_id ? ' · ' + body.trace_id : ''),
    );
  }
  if (!body) throw new Error('服务响应格式异常，请检查 API 代理。');
  return body;
}
export function qs(params: Row = {}) {
  const query = new URLSearchParams();
  for (const [key, value] of Object.entries(params))
    if (value != null && value !== '') query.set(key, String(value));
  return query.size ? '?' + query : '';
}
export async function all<T = Row>(path: string, params: Row = {}) {
  const items: T[] = [];
  for (let page = 1; ; page++) {
    const data = await api<{ items: T[]; total: number }>(path + qs({ ...params, page, page_size: 50 }));
    items.push(...data.items);
    if (!data.items.length || items.length >= data.total) return items;
  }
}
export function useLoad<T = Row>(fetcher: () => Promise<T>, interval = 0) {
  const data = shallowRef<T>(),
    error = ref(''),
    loading = ref(true);
  let ticket = 0,
    timer: number | undefined;
  async function load(quiet = false) {
    const id = ++ticket;
    if (!quiet) loading.value = true;
    try {
      const value = await fetcher();
      if (ticket === id) {
        data.value = value;
        error.value = '';
      }
    } catch (e) {
      if (ticket === id) error.value = message(e);
    } finally {
      if (ticket === id) loading.value = false;
    }
  }
  onMounted(() => {
    load();
    if (interval)
      timer = window.setInterval(() => {
        if (!document.hidden && !loading.value && !error.value) load(true);
      }, interval);
  });
  onUnmounted(() => {
    ticket++;
    clearInterval(timer);
  });
  return { data, error, loading, load };
}
export const message = (e: unknown) => (e instanceof Error ? e.message : '操作未完成，请稍后重试');
export function useAction() {
  const busy = ref(false);
  let disposed = false;
  onScopeDispose(() => {
    disposed = true;
  });
  async function act(handler: () => Promise<unknown>, success = '', confirmation = '') {
    if (busy.value) return;
    busy.value = true;
    try {
      if (confirmation)
        await ElMessageBox.confirm(confirmation, '确认操作', {
          type: 'warning',
          confirmButtonText: '确认',
          cancelButtonText: '取消',
          closeOnClickModal: false,
        });
      if (disposed) return;
      await handler();
      if (success) ElMessage.success(success);
    } catch (e) {
      if (e !== 'cancel' && e !== 'close')
        ElMessage.error({ message: message(e), duration: 6500, showClose: true });
    } finally {
      busy.value = false;
    }
  }
  return { busy, act };
}
export function safeLink(value: string) {
  try {
    const url = new URL(value);
    if (['https:', 'http:'].includes(url.protocol) && !url.username && !url.password) return url.href;
  } catch {}
  return undefined;
}
export function gitLink(row: Row, repo?: Repo) {
  if (!repo || repo.provider === 'generic' || row.repo_id !== repo.id) return undefined;
  const provided = safeLink(row.url);
  // The Git API and browser may use different hosts, e.g. a container and its published port.
  if (
    provided &&
    (new URL(provided).origin === new URL(repo.base_url).origin ||
      (repo.base_url === 'http://gitea:3000' && new URL(provided).hostname === '127.0.0.1'))
  )
    return provided;
  if (repo.base_url === 'http://gitea:3000') return undefined;
  if (!/^[a-f\d]{40}([a-f\d]{24})?$/i.test(row.sha)) return undefined;
  const path = repo.path.split('/').map(encodeURIComponent).join('/');
  const gitlab = repo.provider === 'gitlab';
  const suffix = row.number
    ? (gitlab ? '/-/merge_requests/' : repo.provider === 'github' ? '/pull/' : '/pulls/') + Number(row.number)
    : (gitlab ? '/-/commit/' : '/commit/') + row.sha;
  return safeLink(repo.base_url + '/' + path + suffix);
}
export async function oauth(id: string, action: 'bind' | 'login') {
  if (!/^[\da-f]{8}-(?:[\da-f]{4}-){3}[\da-f]{12}$/i.test(id)) throw new Error('请输入完整的实例 UUID');
  const { authorization_url } = await api('/auth/oauth/' + encodeURIComponent(id) + '/' + action, 'POST');
  const link = safeLink(authorization_url);
  if (!link) throw new Error('授权地址无效');
  sessionStorage.setItem('reviewhub-post-auth', '/dashboard');
  location.assign(link);
}
export function time(value?: string) {
  return value ? new Date(value).toLocaleString('zh-CN', { hour12: false }) : '—';
}
export const labels: Record<string, string> = {
  owner: '所有者',
  admin: '管理员',
  reviewer: '评审负责人',
  developer: '开发者',
  observer: '观察者',
  personal: '个人',
  team: '团队',
  active: '已接入',
  pending: '待配置',
  paused: '已暂停',
  detached: '已解绑',
  accepted: '已接受',
  revoked: '已撤销',
  expired: '已过期',
  approved: '已批准',
  rejected: '已拒绝',
  withdrawn: '已撤回',
  used: '已使用',
  commit: '提交',
  pr: '拉取请求',
  premerge: '合并前',
  hint: '仅提示',
  required: '必须通过',
  manual: '人工复核',
  off: '关闭',
  PASS: '通过',
  FAIL: '失败',
  REVIEW: '待复核',
  ERROR: '异常',
  TIMEOUT: '超时',
  PENDING: '等待处理',
  BLOCKED: '本地阻断',
  ALLOWED: '本地允许',
  APPROVED_EXCEPTION: '例外放行',
  PERSONAL_OVERRIDE: '个人放行',
  MERGED: '已合并',
  CLOSED: '已关闭',
  SUPERSEDED: '已被替代',
  RUNNING: '运行中',
  DONE: '已完成',
  SUCCESS: '成功',
  SENT: '已投递',
  SKIPPED: '已跳过',
  QUEUED: '已排队',
  dead: '重试耗尽',
  push: '推送',
  pull: '拉取请求',
  closed: '已关闭',
  merged: '已合并',
  comment: '评论',
  summary: '汇总',
  events: '事件',
  reviews: '评审',
  writebacks: '回写',
  LOCAL_ONLY: '仅本地报告',
};
export const label = (v?: string) =>
  v ? labels[v] || labels[v.toLowerCase()] || labels[v.toUpperCase()] || v : '—';
export const kinds: Record<string, string> = {
  license: '开源协议',
  security: '代码安全规范',
  dependency: '依赖风险复核',
  quality: '代码质量',
  architecture: '架构规范',
  tests: '单元测试',
};
export const format = (value: unknown) =>
  typeof value === 'string' ? value : JSON.stringify(value, null, 2);
