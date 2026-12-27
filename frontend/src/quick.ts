import { computed, onMounted, onUnmounted } from 'vue';
import { api, safeLink, useLoad } from './api';

type AuthConfig = {
  registration_mode: 'open' | 'invite';
  sms_enabled: boolean;
  sms_registration: boolean;
  github_enabled: boolean;
  github_registration: boolean;
};

export function useAuthConfig() {
  const { data, loading, error, load } = useLoad(() => api<AuthConfig>('/auth/config'), 45000);
  const config = computed(() => (error.value ? undefined : data.value));
  const refresh = () => load(true);
  onMounted(() => window.addEventListener('focus', refresh));
  onUnmounted(() => window.removeEventListener('focus', refresh));
  return { config, loading, error, load };
}

export async function github(action: 'login' | 'bind') {
  const path = action === 'login' ? '/auth/github/login' : '/me/github/bind';
  const { authorization_url } = await api<{ authorization_url: string }>(path, 'POST', {});
  const link = safeLink(authorization_url);
  const target = link && new URL(link);
  if (target && target.pathname === '/login/oauth/authorize') {
    const local =
      location.hostname === '127.0.0.1' && target.hostname === '127.0.0.1' && target.protocol === 'http:';
    if (target.origin === 'https://github.com' || local) {
      sessionStorage.setItem('reviewhub-post-auth', '/dashboard');
      location.assign(target.href);
      return;
    }
  }
  throw new Error('GitHub 授权地址无效，请联系系统管理员。');
}
