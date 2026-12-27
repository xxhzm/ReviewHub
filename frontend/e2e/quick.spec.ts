import { choose, check } from './controls';
import { randomUUID } from 'node:crypto';
import { test, expect, type Page } from '@playwright/test';
import {
  accessId,
  accessSecret,
  clientId,
  clientSecret,
  identity,
  emailRequests,
  origin,
  sms,
  startProvider,
} from './quick-provider';

const site = process.env.E2E_URL!;
const path = '/api/v1/system/quick-login';
const password = process.env.E2E_PASSWORD!;
const button = (p: Page, name: string) => p.getByRole('button', { name, exact: true });
const settings = {
  sms_enabled: true,
  sms_registration: true,
  sms_sign_name: '评审测试',
  sms_template_code: 'SMS_100001',
  sms_code_param: 'pin',
  sms_access_key_id: accessId,
  sms_access_key_secret: accessSecret,
  github_enabled: true,
  github_registration: true,
  github_client_id: clientId,
  github_client_secret: clientSecret,
};
let admin: Page;
let stop: () => void;
async function login(page: Page, email: string) {
  await page.goto('/login');
  await page.getByLabel('邮箱地址').fill(email);
  await page.locator('#secret').fill(password);
  await button(page, '登录').click();
  if (email === 'admin@example.test')
    await expect(page.getByRole('heading', { name: '平台概览' })).toBeVisible();
  else await dashboard(page);
}
async function dashboard(page: Page) {
  await expect(page.getByRole('heading', { name: '工作台' })).toBeVisible();
}
async function config() {
  const result = await admin.request.get(path);
  expect(result.status()).toBe(200);
  const body = await result.text();
  expect(
    [accessId, accessSecret, clientSecret, 'sms_access_key', 'github_client_secret'].some((v) =>
      body.includes(v),
    ),
  ).toBe(false);
  return JSON.parse(body);
}
async function change(fields: object) {
  const version = (await config()).version;
  const result = await admin.request.put(path, { headers: { Origin: site }, data: { version, ...fields } });
  expect(result.status()).toBe(200);
}
async function openChannel(name: '短信' | 'GitHub') {
  await button(admin, '配置' + name + '登录').click();
  await expect(admin.getByRole('dialog', { name: name + '登录与注册' })).toBeVisible();
}
async function cancelChannel() {
  await button(admin, '取消').click();
  await expect(admin.getByRole('dialog')).toHaveCount(0);
}
async function save(name: string, confirm = false) {
  const response = admin.waitForResponse((r) => r.url().endsWith(path) && r.request().method() === 'PUT');
  await button(admin, name).click();
  if (confirm) {
    await expect(admin.getByText(/仅使用此方式的用户将无法登录/)).toBeVisible();
    await button(admin, '确认').click();
  }
  const result = await response;
  expect(result.status()).toBe(200);
  await expect(admin.getByRole('dialog')).toHaveCount(0);
  const body = await result.text();
  expect(
    [accessId, accessSecret, clientSecret, 'sms_access_key', 'github_client_secret'].some((v) =>
      body.includes(v),
    ),
  ).toBe(false);
}
async function narrow(page: Page) {
  await page.setViewportSize({ width: 360, height: 780 });
  expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBe(360);
}
async function account(page: Page, platform = false) {
  await page.getByRole('link', { name: platform ? '账号安全' : '账号与空间', exact: true }).click();
  await expect(page.getByRole('heading', { name: '登录方式' })).toBeVisible();
}
async function receive(page: Page, phone: string) {
  const key = phone.replace(/^\+86/, '');
  sms.delete(key);
  await page.getByLabel('手机号', { exact: true }).fill(phone);
  await button(page, '发送验证码').click();
  await expect(page.getByRole('button', { name: /秒后重发/ })).toBeDisabled();
  await expect(page.getByLabel('短信验证码')).toBeFocused();
  const code = sms.get(key);
  if (!code) throw new Error('回环短信服务没有收到验证码');
  sms.delete(key);
  return code;
}
async function authorize(page: Page, name: string) {
  const hop = page.waitForResponse((r) => r.url().startsWith(origin + '/login/oauth/authorize?'));
  await button(page, name).click();
  expect((await hop).status()).toBe(302);
}
async function localOnly(page: Page) {
  await page.route('**/*', (route) =>
    [origin, site].includes(new URL(route.request().url()).origin) ? route.continue() : route.abort(),
  );
}
test.beforeAll(async ({ browser }) => {
  stop = await startProvider();
  admin = await browser.newPage();
  await localOnly(admin);
  await login(admin, 'admin@example.test');
});
test.beforeEach(async ({ page }) => {
  await localOnly(page);
});
test.afterEach(async ({ page }) => {
  expect((await page.pageErrors()).length).toBe(0);
  expect((await admin.pageErrors()).length).toBe(0);
});
test.afterAll(async () => {
  stop?.();
  await admin?.close();
});

test('独立开关、表单校验、冲突重载、凭据留空保留与清除', async ({ page }) => {
  const initial = await config();
  expect(initial.sms_configured || initial.github_configured).toBe(false);
  await page.goto('/login');
  await expect(button(page, '注册账号')).toBeVisible();
  await expect(button(page, '短信登录')).toHaveCount(0);
  await expect(button(page, 'GitHub 登录')).toHaveCount(0);
  await admin.goto('/system');
  await openChannel('短信');
  await admin.getByLabel('AccessKey ID').fill(accessId);
  await cancelChannel();
  await openChannel('短信');
  await expect(admin.getByLabel('AccessKey ID')).toHaveValue('');
  const toggle = admin.getByLabel('开启短信登录');
  await check(toggle);
  await check(admin.getByLabel('允许短信注册'));
  await button(admin, '保存短信设置').click();
  await expect(admin.getByLabel('短信签名')).toBeFocused();
  await admin.getByLabel('短信签名').fill(settings.sms_sign_name);
  await admin.getByLabel('模板编号').fill('bad');
  await button(admin, '保存短信设置').click();
  await expect(admin.getByLabel('模板编号')).toBeFocused();
  await admin.getByLabel('模板编号').fill(settings.sms_template_code);
  await admin.getByLabel('验证码变量名').fill('pin');
  await admin.getByLabel('AccessKey ID').fill(accessId);
  await admin.getByLabel('AccessKey Secret').fill(accessSecret);
  await save('保存短信设置');
  await page.reload();
  await expect(button(page, '短信登录')).toBeVisible();
  await expect(button(page, 'GitHub 登录')).toHaveCount(0);
  await openChannel('GitHub');
  await check(admin.getByLabel('开启GitHub登录'));
  await check(admin.getByLabel('允许GitHub注册'));
  await expect(admin.getByLabel('回调地址')).toHaveValue(site + '/api/v1/auth/github/callback');
  await admin.getByLabel('Client ID').fill(clientId);
  await admin.getByLabel('Client Secret').fill(clientSecret);
  await save('保存GitHub设置');
  await admin.reload();
  await narrow(admin);
  await openChannel('GitHub');
  await expect(admin.getByLabel('Client Secret')).toHaveAttribute('type', 'password');
  await expect(admin.getByLabel('Client Secret')).toHaveValue('');
  await cancelChannel();
  await openChannel('短信');
  for (const label of ['AccessKey ID', 'AccessKey Secret']) {
    await expect(admin.getByLabel(label)).toHaveAttribute('type', 'password');
    await expect(admin.getByLabel(label)).toHaveValue('');
  }
  const persistent = await admin.evaluate(() => JSON.stringify([localStorage, sessionStorage]));
  expect([accessId, accessSecret, clientSecret].some((v) => persistent.includes(v))).toBe(false);
  await check(toggle, false);
  await save('保存短信设置', true);
  const disabled = await config();
  expect(
    disabled.sms_configured && !disabled.sms_enabled && !disabled.sms_registration && disabled.github_enabled,
  ).toBe(true);
  await page.reload();
  await expect(button(page, 'GitHub 登录')).toBeVisible();
  await expect(button(page, '短信登录')).toHaveCount(0);
  await openChannel('短信');
  await check(toggle);
  await save('保存短信设置');
  await openChannel('GitHub');
  await change({ github_registration: false });
  await button(admin, '保存GitHub设置').click();
  await button(admin, '重新加载配置').click();
  await expect(admin.getByLabel('允许GitHub注册')).not.toBeChecked();
  await cancelChannel();
  await openChannel('短信');
  await save('清除短信配置', true);
  await openChannel('GitHub');
  await save('清除GitHub配置', true);
  const cleared = await config();
  expect(
    cleared.sms_configured || cleared.github_configured || cleared.sms_enabled || cleared.github_enabled,
  ).toBe(false);
  await page.reload();
  await expect(button(page, '注册账号')).toBeVisible();
  await expect(button(page, '短信登录')).toHaveCount(0);
  await expect(button(page, 'GitHub 登录')).toHaveCount(0);
  await admin.setViewportSize({ width: 1400, height: 920 });
});

test('短信收码注册、补绑邮箱、关闭注册后同号登录、解绑及换绑', async ({ page }) => {
  test.setTimeout(125000);
  await change(settings);
  const email = randomUUID() + '@example.test';
  const phone = '13800001001';
  await page.goto('/login');
  await narrow(page);
  await button(page, '短信登录').press('Enter');
  await expect(page.getByText(/首次登录将自动创建账号/)).toBeVisible();
  await page.getByLabel('手机号', { exact: true }).fill('123');
  await button(page, '发送验证码').click();
  await expect(page.getByLabel('手机号', { exact: true })).toBeFocused();
  const code = await receive(page, '+86' + phone);
  await narrow(page);
  await page.getByLabel('短信验证码').fill(code === '111111' ? '222222' : '111111');
  await button(page, '登录或注册').click();
  await expect(page.getByRole('alert')).toBeVisible();
  await expect(button(page, '重新发送')).toBeEnabled({ timeout: 65000 });
  await page.getByLabel('短信验证码').fill(code);
  await page.getByLabel('短信验证码').press('Enter');
  await dashboard(page);
  const id = (await (await page.request.get('/api/v1/me')).json()).id;
  expect((await page.request.get(path)).status()).toBe(403);
  await account(page);
  await expect(page.getByText('未绑定邮箱', { exact: true })).toBeVisible();
  await expect(page.locator('main').getByText('138****1001', { exact: true })).toBeVisible();
  await expect(button(page, '解绑手机号')).toBeDisabled();
  await button(page, '绑定邮箱').click();
  await page.getByLabel('邮箱地址').fill(email);
  await button(page, '发送验证码').click();
  await expect(page.getByText(/请查看邮件/)).toBeVisible();
  const mail = process.env.E2E_MAIL + '/api/v1/';
  const messages = (await (await page.request.get(mail + 'messages')).json()).messages;
  const inbox = messages.find((m: any) => m.To.some((to: any) => to.Address === email));
  const body = (await (await page.request.get(mail + 'message/' + inbox.ID)).json()).Text;
  await page.getByLabel('邮箱验证码').fill(body.match(/\d{8}/)[0]);
  await page.getByLabel('设置密码', { exact: true }).fill(password);
  await button(page, '验证并设置密码').click();
  await expect(button(page, '解绑手机号')).toBeEnabled();
  await change({ sms_registration: false });
  await button(page, '退出账号').click();
  await button(page, '短信登录').click();
  await expect(page.getByText(/仅限已绑定的手机号/)).toBeVisible();
  await page.getByLabel('短信验证码').fill(await receive(page, phone));
  await button(page, '验证码登录').click();
  await dashboard(page);
  expect((await (await page.request.get('/api/v1/me')).json()).id === id).toBe(true);
  await account(page);
  await button(page, '解绑手机号').click();
  await button(page, '确认').click();
  await button(page, '绑定手机号').click();
  await page.getByLabel('短信验证码').fill(await receive(page, '13900002002'));
  await button(page, '验证并绑定手机号').click();
  await expect(page.getByText('139****2002', { exact: true })).toBeVisible();
  await button(page, '退出账号').click();
  await expect(button(page, '登录')).toBeVisible();
  await login(page, email);
  await account(page);
  await expect(page.getByText('139****2002', { exact: true })).toBeVisible();
});

test('GitHub 跳转、取消、同邮箱引导、注册、绑定及关闭后解绑', async ({ page }) => {
  await change(settings);
  await page.goto('/login');
  await expect(page.getByText(/已验证的主邮箱注册/)).toBeVisible();
  await expect(page.getByLabel('实例 ID')).toHaveCount(0);
  identity.deny = true;
  await authorize(page, 'GitHub 登录');
  await expect(page.getByRole('alert')).toContainText('授权未完成');
  expect(page.url() === site + '/login').toBe(true);
  identity.deny = false;
  identity.email = 'admin@example.test';
  await authorize(page, 'GitHub 登录');
  await expect(page.getByRole('alert')).toContainText('先登录原账号');
  expect(page.url() === site + '/login').toBe(true);
  identity.email = 'github@example.test';
  await authorize(page, 'GitHub 登录');
  await dashboard(page);
  await account(page);
  await expect(page.locator('main').getByText(identity.email, { exact: true })).toBeVisible();
  await expect(button(page, '解绑 GitHub')).toBeDisabled();
  await expect(page.getByText(/通过「忘记密码」设置密码/)).toBeVisible();
  await button(page, '退出登录').click();
  const count = emailRequests;
  identity.id = 102;
  identity.login = 'another-login';
  await admin.goto('/account');
  await authorize(admin, '绑定 GitHub');
  await expect(admin.getByRole('heading', { name: '平台概览' })).toBeVisible();
  await account(admin, true);
  await expect(admin.getByText('@another-login')).toBeVisible();
  await change({ github_registration: false });
  await page.goto('/login');
  await expect(page.getByText(/仅限已绑定的 GitHub/)).toBeVisible();
  await authorize(page, 'GitHub 登录');
  await expect(page.getByRole('heading', { name: '平台概览' })).toBeVisible();
  await account(page, true);
  await expect(page.locator('main').getByText('admin@example.test', { exact: true })).toBeVisible();
  expect(emailRequests).toBe(count);
  await change({ github_enabled: false });
  await admin.reload();
  await expect(admin.getByText(/@another-login.*登录已关闭/)).toBeVisible();
  await button(admin, '解绑 GitHub').click();
  await button(admin, '确认').click();
  await expect(admin.getByText('GitHub已解绑')).toBeVisible();
  await expect(button(admin, '绑定 GitHub')).toHaveCount(0);
  await expect(button(admin, '解绑 GitHub')).toHaveCount(0);
});

test('仅邀请时隐藏快捷注册，配置读取失败时隐藏入口并可重试', async ({ page }) => {
  await change(settings);
  await admin.goto('/system');
  await choose(admin, '注册策略', '仅限邀请');
  await button(admin, '保存系统设置').click();
  await button(admin, '确认').click();
  await expect(admin.getByText(/全站仅限邀请/)).toBeVisible();
  try {
    await page.route('**/api/v1/auth/config', (r) => r.abort());
    await page.goto('/login');
    const retry = button(page, '登录配置读取失败，点击重试');
    await expect(retry).toBeVisible();
    await expect(button(page, '短信登录')).toHaveCount(0);
    await expect(button(page, 'GitHub 登录')).toHaveCount(0);
    await expect(button(page, '使用 Git 登录')).toBeVisible();
    await page.unroute('**/api/v1/auth/config');
    await retry.click();
    await expect(page.getByText(/仅限邀请注册/)).toBeVisible();
    await expect(button(page, '注册账号')).toHaveCount(0);
    await button(page, '短信登录').click();
    await expect(button(page, '验证码登录')).toBeVisible();
    await button(page, '返回登录').click();
    identity.id = 202;
    identity.deny = false;
    await authorize(page, 'GitHub 登录');
    await expect(page.getByRole('alert')).toContainText('暂未开放 GitHub 注册');
    await expect(page).toHaveURL(site + '/login');
    await openChannel('短信');
    await expect(admin.getByLabel('允许短信注册')).toBeChecked();
    await cancelChannel();
    await openChannel('GitHub');
    await expect(admin.getByLabel('允许GitHub注册')).toBeChecked();
    await cancelChannel();
  } finally {
    await choose(admin, '注册策略', '开放注册');
    await button(admin, '保存系统设置').click();
    await button(admin, '确认').click();
    await expect(admin.getByText(/全站仅限邀请/)).toHaveCount(0);
    await change({ clear_sms: true, clear_github: true });
  }
});
