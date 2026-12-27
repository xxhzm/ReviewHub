import { tab, choose, check } from './controls';
import { generateKeyPairSync, randomUUID } from 'node:crypto';
import { test, expect, type Page } from '@playwright/test';
import { checkoutUrl, money, parseFen } from '../src/saas';

const password = process.env.E2E_PASSWORD!;
test('金额严格使用整数分，收银台固定环境与路径', () => {
  for (const [input, fen] of [
    ['0.01', 1],
    ['0.29', 29],
    ['123.4', 12340],
    ['1000000', 100000000],
  ] as const) {
    expect(parseFen(input)).toBe(fen);
  }
  for (const input of [
    '',
    ' 1',
    '1.',
    '1.234',
    '1e2',
    '+1',
    '-1',
    '1,000',
    '0.00',
    '1000000.01',
    '01.2',
    '1\n',
  ]) {
    expect(() => parseFen(input)).toThrow();
  }
  expect(money(9000000000000)).toBe('¥90000000000.00');
  expect(money(-9)).toBe('¥-0.09');
  expect(money(0.1)).toBe('—');
  const host = 'https://openapi.alipay.com';
  const gateway = '/gateway.do?method=alipay.trade.page.pay&sign=example';
  const sandbox = 'https://openapi-sandbox.dl.alipaydev.com';
  expect(checkoutUrl(host + gateway, false)).toBe(host + gateway);
  expect(checkoutUrl(sandbox + gateway, true)).toBe(sandbox + gateway);
  for (const invalid of [
    sandbox + gateway,
    host + '.example.test' + gateway,
    host + ':444' + gateway,
    host + '@example.test' + gateway,
    'http://openapi.alipay.com' + gateway,
    host + '/other' + gateway,
    host + gateway + '#bad',
    host + gateway + '&method=other',
    host + '/gateway.do?other=1',
  ]) {
    expect(() => checkoutUrl(invalid, false)).toThrow();
  }
});
const button = (page: Page, name: string) => page.getByRole('button', { name, exact: true });
test('浏览器支付契约：回跳仅查账，拦截下单和外部导航', async ({ page }) => {
  await register(page);
  const sid = (await request(page, '/spaces', { name: '支付界面契约' })).id;
  const planId = randomUUID();
  const rights = { repo_limit: 3, member_limit: 5, allow_byok: true, billing_mode: 'metered' };
  const company = {
    ...rights,
    space_id: sid,
    space_name: '支付界面契约',
    company_name: '本地演示',
    status: 'active',
    managed: true,
    saas_enabled: true,
    entitled: true,
    repo_count: 1,
    member_count: 2,
    plan_id: planId,
    plan_name: '按量版',
    balance_fen: 29,
  };
  const plan = {
    ...rights,
    audience: 'enterprise',
    id: planId,
    name: '按量版',
    price_fen: 1234,
    version: 3,
    days: 30,
    enabled: true,
  };
  const order = {
    id: randomUUID(),
    space_id: sid,
    kind: 'package',
    out_trade_no: 'local',
    status: 'pending',
    amount_fen: 1234,
    subject: '本地订单',
  };
  const sent: Record<string, unknown>[] = [];
  let sync = 0,
    external = 0;
  await page.route('**/*', (route) => {
    if (new URL(route.request().url()).origin === process.env.E2E_URL) return route.continue();
    external++;
    return route.abort();
  });
  await page.route('**/api/v1/companies/' + sid, (route) => route.fulfill({ json: company }));
  await page.route('**/api/v1/plans?**', (route) =>
    route.fulfill({ json: { items: [plan, { ...plan, id: randomUUID(), name: '另一套餐' }], total: 2 } }),
  );
  await page.route('**/api/v1/companies/*/orders**', (route) => {
    if (route.request().method() === 'GET')
      return route.fulfill({ json: { payment_enabled: true, sandbox: true, items: [order], total: 1 } });
    if (route.request().url().endsWith('/sync')) {
      sync++;
      return route.fulfill({ json: order });
    }
    const data = route.request().postDataJSON();
    sent.push(data);
    if (sent.length === 1) return route.abort();
    return route.fulfill({
      json: {
        order: { ...order, kind: data.kind, amount_fen: data.amount_fen ?? 1234 },
        pay_url: 'https://example.test/invalid',
      },
    });
  });
  await page.evaluate((id) => localStorage.setItem('reviewhub-space', id), sid);
  await page.goto('/company?trade_status=TRADE_SUCCESS&amount=1&space_id=invalid#paid');
  await expect(page.getByText('待支付', { exact: true })).toBeVisible();
  await expect(page.getByText('¥0.29')).toBeVisible();
  expect(page.url()).toBe(process.env.E2E_URL + '/company');
  expect(sent.length + sync).toBe(0);
  await button(page, '查单').click();
  await expect.poll(() => sync).toBe(1);
  await tab(page, '购买与续费').click();
  await expect(button(page, '有效期内不可更换')).toBeDisabled();
  const input = page.getByLabel('充值金额');
  await input.fill('1.001');
  await button(page, '支付宝充值').click();
  await expect(page.getByText(/最多两位小数/)).toBeVisible();
  await input.fill('0.29');
  for (let index = 1; index <= 2; index++) {
    await button(page, '支付宝充值').click();
    await button(page, '确认').click();
    await expect.poll(() => sent.length).toBe(index);
    await expect(button(page, '支付宝充值')).toBeEnabled();
  }
  await expect(page.getByText(/未能核实支付宝收银台地址/)).toBeVisible();
  expect(sent[0]).toEqual({
    kind: 'topup',
    amount_fen: 29,
    request_id: expect.stringMatching(/^[a-f0-9-]{36}$/),
  });
  expect(sent[1]).toEqual(sent[0]);
  await button(page, '续费套餐').click();
  await button(page, '确认').click();
  await expect.poll(() => sent.length).toBe(3);
  await expect(button(page, '续费套餐')).toBeEnabled();
  expect(sent[2]).toEqual({
    kind: 'package',
    plan_id: planId,
    plan_version: 3,
    request_id: expect.any(String),
  });
  expect(sent[2].request_id).not.toBe(sent[0].request_id);
  expect(external).toBe(0);
  expect(await page.pageErrors()).toHaveLength(0);
});
const link = (page: Page, name: string) => page.getByRole('link', { name, exact: true });
const dialog = (page: Page) => page.getByRole('dialog');
async function login(page: Page, email = 'admin@example.test') {
  await page.goto('/login');
  await page.getByLabel('邮箱地址').fill(email);
  await page.locator('#secret').fill(password);
  await button(page, '登录').click();
  await expect(
    page.getByRole('heading', { name: email === 'admin@example.test' ? '平台概览' : '工作台' }),
  ).toBeVisible();
}
async function request(page: Page, path: string, data?: unknown, method = data ? 'POST' : 'GET') {
  const response = await page.request.fetch('/api/v1' + path, {
    method,
    data,
    headers: { Origin: process.env.E2E_URL! },
  });
  expect(response.ok(), path + ' ' + response.status()).toBeTruthy();
  return response.json();
}
async function receive(page: Page, email: string, pattern: RegExp) {
  let value = '';
  await expect
    .poll(async () => {
      const messages = await page.request.get(process.env.E2E_MAIL + '/api/v1/messages');
      const id = (await messages.json()).messages.find((m: any) =>
        m.To.some((a: any) => a.Address === email),
      )?.ID;
      if (!id) return false;
      const mail = await page.request.get(process.env.E2E_MAIL + '/api/v1/message/' + id);
      value = (await mail.json()).Text.match(pattern)?.[1];
      return !!value;
    })
    .toBe(true);
  return value;
}
async function register(page: Page) {
  const email = randomUUID() + '@example.test';
  await request(page, '/auth/register', { email, password });
  await request(page, '/auth/verify', { email, code: await receive(page, email, /(\d{8})/) });
  await login(page, email);
  return email;
}
async function checkRoles(owner: Page, member: Page, sid: string) {
  const email = await register(member);
  const invite = await request(owner, '/spaces/' + sid + '/invitations', { email, role: 'observer' });
  await request(member, '/invitations/' + invite.id + '/accept', {
    token: await receive(member, email, /invite_token=([^\s]+)/),
  });
  await member.evaluate((id) => localStorage.setItem('reviewhub-space', id), sid);
  await member.goto('/company');
  await expect(member.getByText('小组版 · 权益生效中')).toBeVisible();
  await expect(member.getByText(/联系信息|账户余额|订单与查账|购买与续费/)).toHaveCount(0);
  const members = await request(owner, '/spaces/' + sid + '/members');
  const user = members.items.find((m: any) => m.email === email);
  await request(
    owner,
    '/spaces/' + sid + '/members/' + user.user_id,
    { role: 'admin', active: true, version: user.version },
    'PUT',
  );
  await member.reload();
  await expect(tab(member, '账单流水')).toBeVisible();
  await expect(tab(member, '购买与续费')).toHaveCount(0);
  await expect(link(member, 'SaaS 管理')).toHaveCount(0);
  expect(await member.pageErrors()).toHaveLength(0);
}
async function saveCompany(page: Page, name: string) {
  await dialog(page).getByRole('button', { name, exact: true }).click();
  await button(page, '确认').click();
  await expect(dialog(page)).toHaveCount(0);
}
async function trial(page: Page, name: string, model: string) {
  await link(page, '智能体库').click();
  await button(page, '新建智能体').click();
  await page.getByLabel('智能体名称').fill(name);
  await button(page, '下一步').click();
  await choose(page, '模型版本', model);
  await page.getByLabel('评审指令').fill('检查 {{sha}}');
  for (let i = 0; i < 3; i++) await button(page, '下一步').click();
  await page.getByRole('textbox', { name: '脱敏样本' }).fill('review');
  await button(page, '执行试运行').click();
  await expect(page.getByText('通过', { exact: true })).toBeVisible();
  await button(page, '下一步').click();
  await button(page, '确认发布').click();
  await button(page, '确认').click();
  await expect(page.getByText(name + ' · v1 已发布')).toBeVisible();
  await button(page, '返回智能体库').click();
  await expect(page.getByRole('row').filter({ hasText: name })).toContainText(model);
}

test('企业入驻、审核、套餐授权、平台和企业模型试运行、暂停恢复', async ({ page, browser }) => {
  test.setTimeout(120000);
  const admin = page;
  const owner = await browser.newPage({ baseURL: process.env.E2E_URL });
  await login(admin);
  await expect(link(admin, '企业中心')).toHaveCount(0);
  await admin.locator('#sidebar').getByRole('link', { name: 'SaaS 管理' }).click();
  await admin.locator('#sidebar').getByRole('link', { name: '支付宝设置' }).click();
  await expect(admin.getByText('未收款 · 待配置')).toBeVisible();
  await expect(admin.getByLabel('应用私钥')).toHaveValue('');
  await expect(admin.getByLabel('应用私钥')).toHaveAttribute('type', 'password');
  // Ephemeral offline keys only. Never enable payments on the test backend.
  const localKey = () => generateKeyPairSync('rsa', { modulusLength: 2048 });
  await admin.getByLabel('应用 ID').fill('1234567890123456');
  await admin.getByLabel('商户 PID').fill('9876543210987654');
  await admin
    .getByLabel('应用私钥')
    .fill(String(localKey().privateKey.export({ format: 'pem', type: 'pkcs8' })));
  await admin
    .getByLabel('支付宝公钥')
    .fill(String(localKey().publicKey.export({ format: 'pem', type: 'spki' })));
  await button(admin, '保存支付宝设置').click();
  await button(admin, '确认').click();
  await expect(admin.getByText('未收款 · 已配置')).toBeVisible();
  await expect(admin.getByLabel('应用私钥')).toHaveValue('');
  await button(admin, '关停并清除').click();
  await button(admin, '确认').click();
  await expect(admin.getByText('未收款 · 待配置')).toBeVisible();
  await admin.locator('#sidebar').getByRole('link', { name: '套餐管理' }).click();
  await button(admin, '新增套餐').click();
  await admin.getByLabel('套餐名称').fill('小组版');
  await admin.getByLabel('套餐价格').fill('99.09');
  await admin.getByLabel('仓库上限').fill('2');
  await check(admin.getByLabel('上架销售'));
  await button(admin, '保存套餐').click();
  await expect(admin.getByText('¥99.09 / 30 天')).toBeVisible();
  await admin.locator('#sidebar').getByRole('link', { name: '平台模型' }).click();
  for (const name of ['默认演示', '评审专用']) {
    await button(admin, '新增平台模型').click();
    await admin.getByLabel('展示名称').fill(name);
    await admin.getByLabel('模型标识').fill('demo');
    await admin.getByLabel('模型网关地址').fill(process.env.E2E_MODEL!);
    await admin.getByLabel('API 密钥').fill(randomUUID());
    await admin.getByLabel('按量单价').fill('0.29');
    await check(admin.getByLabel('启用模型'));
    if (name === '默认演示') await check(admin.getByLabel('设为默认'));
    await button(admin, '保存模型').click();
    await expect(admin.getByRole('row').filter({ hasText: name })).toContainText('¥0.29');
  }
  await button(admin, '启用 SaaS').click();
  await button(admin, '确认').click();
  await expect(button(admin, '关闭 SaaS')).toBeVisible();
  try {
    await register(owner);
    await expect(link(owner, 'SaaS 管理')).toHaveCount(0);
    await expect(link(owner, '接入仓库')).toBeVisible();
    await owner.goto('/system/saas');
    await expect(owner.getByText('仅系统管理员可访问。')).toBeVisible();
    await link(owner, '个人用量').click();
    await button(owner, '创建企业团队').click();
    await owner.getByLabel('团队名称').fill('企业开发组');
    await dialog(owner).getByRole('button', { name: '创建团队' }).click();
    await owner.getByLabel('公司全称').fill('隔离演示有限公司');
    await owner.getByLabel('联系人及联系方式').fill('测试联系人 team@example.test');
    await button(owner, '提交入驻申请').click();
    await expect(owner.getByText('待审核', { exact: true })).toBeVisible();
    const sid = (await owner.locator('.space-picker').getAttribute('data-space-id'))!;
    const company = admin.getByRole('row').filter({ hasText: '隔离演示有限公司' });
    await admin.locator('#sidebar').getByRole('link', { name: '企业审核' }).click();
    await company.getByText('驳回申请').click();
    await admin.getByLabel('审核说明').fill('请补充团队邮箱');
    await saveCompany(admin, '驳回申请');
    await button(owner, '刷新进度').click();
    await expect(owner.getByText(/平台说明.*请补充团队邮箱/)).toBeVisible();
    await owner.getByLabel('联系人及联系方式').fill('团队 owner@example.test');
    await button(owner, '提交入驻申请').click();
    await expect(owner.getByText('待审核', { exact: true })).toBeVisible();
    await button(admin, '刷新列表').click();
    await company.getByText('通过审核').click();
    await saveCompany(admin, '通过审核');
    await company.getByText('授予套餐').click();
    await choose(admin, '选择上架套餐', '小组版');
    await saveCompany(admin, '授予套餐');
    await admin.setViewportSize({ width: 390, height: 844 });
    await expect(company.getByText('小组版')).toBeVisible();
    expect(await admin.evaluate(() => document.documentElement.scrollWidth)).toBe(390);
    await expect(company.getByText('调整权益')).toBeInViewport();
    await expect(admin.locator('.el-message')).toHaveCount(0);
    await admin.screenshot({ path: test.info().outputPath('saas-mobile.png'), fullPage: true });
    await admin.setViewportSize({ width: 1400, height: 920 });
    await button(owner, '刷新进度').click();
    await expect(owner.getByText('小组版 · 权益生效中')).toBeVisible();
    await owner.setViewportSize({ width: 390, height: 844 });
    expect(await owner.evaluate(() => document.documentElement.scrollWidth)).toBe(390);
    await tab(owner, '购买与续费').click();
    await expect(button(owner, '续费套餐')).toBeDisabled();
    await expect(owner.getByText('¥99.09')).toBeVisible();
    await owner.screenshot({ path: test.info().outputPath('company-mobile.png'), fullPage: true });
    await owner.setViewportSize({ width: 1400, height: 920 });
    const member = await browser.newPage({ baseURL: process.env.E2E_URL });
    try {
      await checkRoles(owner, member, sid);
    } finally {
      await member.close();
    }
    await link(owner, '资源管理').click();
    await expect(owner.getByText('评审专用')).toBeVisible();
    await expect(button(owner, '新增模型')).toHaveCount(0);
    await trial(owner, '平台评审', '评审专用');
    const catalog = await request(owner, '/companies/' + sid + '/platform-models');
    const platform = catalog.items.find((m: any) => m.name === '评审专用');
    expect(platform.api_key).toBeUndefined();
    expect(platform.base_url).toBeUndefined();
    await company.getByText('调整权益').click();
    await admin.getByLabel('仓库上限').fill('0');
    await check(admin.getByLabel('允许企业自带模型'));
    await choose(admin, '平台模型计费', '按量计费');
    await saveCompany(admin, '调整权益');
    await owner.goto('/resources');
    await expect(owner.getByText(/¥0.29 \/ 评审项/).first()).toBeVisible();
    await button(owner, '新增模型').click();
    await owner.getByLabel('资源名称').fill('企业演示网关');
    await owner.getByLabel('模型标识').fill('demo');
    await owner.getByLabel('模型网关地址').fill(process.env.E2E_MODEL!);
    await owner.getByLabel('API 密钥').fill(randomUUID());
    await button(owner, '保存版本').click();
    await expect(owner.getByText(/企业演示网关 · v1/)).toBeVisible();
    await trial(owner, '自带评审', '企业演示网关');
    const agents = (await request(owner, '/agents?space_id=' + sid)).items;
    const platformDraft = agents.find((a: any) => a.name === '平台评审').draft;
    const ownDraft = agents.find((a: any) => a.name === '自带评审').draft;
    expect(platformDraft.platform_model_id).toBe(platform.id);
    expect(platformDraft.model_id == null).toBe(true);
    expect(ownDraft.platform_model_id == null).toBe(true);
    expect(ownDraft.model_id).toBeTruthy();
    await link(owner, '企业中心').click();
    await tab(owner, '账单流水').click();
    const ownCharge = owner.getByRole('row', { name: /自带模型 试运行 ¥0.00 ¥0.00/ });
    const included = owner.getByRole('row', { name: /套餐内调用 试运行 ¥0.00 ¥0.00/ });
    await expect(ownCharge).toContainText(ownDraft.model_id);
    await expect(included).toContainText(platform.id);
    await expect(owner.locator('.el-message')).toHaveCount(0);
    await owner.screenshot({ path: test.info().outputPath('ledger.png'), fullPage: true });
    await link(owner, '仓库管理').click();
    await expect(link(owner, '接入仓库')).toHaveCount(0);
    await company.getByText('暂停企业').click();
    await admin.getByLabel('审核说明').fill('演示暂停');
    await saveCompany(admin, '暂停企业');
    await link(owner, '企业中心').click();
    await expect(owner.getByText(/平台说明.*演示暂停/)).toBeVisible();
    await expect(tab(owner, '购买与续费')).toHaveCount(0);
    await company.getByText('恢复企业').click();
    await saveCompany(admin, '恢复企业');
    await button(admin, '关闭 SaaS').click();
    await button(admin, '确认').click();
    await expect(button(admin, '启用 SaaS')).toBeVisible();
    await owner.reload();
    await expect(owner.getByText('小组版 · 权益生效中')).toBeVisible();
    expect(await owner.pageErrors()).toHaveLength(0);
    expect(await admin.pageErrors()).toHaveLength(0);
  } finally {
    await owner.close();
    const settings = await request(admin, '/system/saas');
    if (settings.enabled)
      await request(admin, '/system/saas', { enabled: false, version: settings.version }, 'PUT');
  }
});

test('个人空间无需入驻或充值即可接入仓库并用自带模型评审', async ({ page, browser }) => {
  const admin = await browser.newPage({ baseURL: process.env.E2E_URL });
  await login(admin);
  const settings = await request(admin, '/system/saas');
  const { version } = await request(
    admin,
    '/system/saas',
    { enabled: true, version: settings.version },
    'PUT',
  );
  try {
    await register(page);
    const sid = (await page.locator('.space-picker').getAttribute('data-space-id'))!;
    expect((await request(page, '/spaces')).total).toBe(1);
    await expect(link(page, '企业中心')).toHaveCount(0);
    await expect(link(page, '成员与角色')).toHaveCount(0);
    await link(page, '个人用量').click();
    await expect(page.getByText('个人余额', { exact: true })).toBeVisible();
    await expect(page).toHaveTitle('个人用量 · ReviewHub');
    await expect(tab(page, '购买与续费')).toBeVisible();
    await tab(page, '余额充值').click();
    await expect(button(page, '支付宝充值')).toBeDisabled();
    await page.setViewportSize({ width: 390, height: 844 });
    expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBe(390);
    await page.screenshot({
      path: 'test-results/personal-mobile.png',
      animations: 'disabled',
      fullPage: true,
    });
    await page.setViewportSize({ width: 1440, height: 940 });
    await link(page, '配置自带模型 →').click();
    await button(page, '新增模型').click();
    await page.getByLabel('资源名称').fill('个人演示网关');
    await page.getByLabel('模型标识').fill('demo');
    await page.getByLabel('模型网关地址').fill(process.env.E2E_MODEL!);
    await page.getByLabel('API 密钥').fill(randomUUID());
    await check(page.getByLabel('允许发送私有上下文'));
    await button(page, '保存版本').click();
    await button(page, '确认').click();
    await expect(page.getByText(/个人演示网关 · v1/)).toBeVisible();
    await trial(page, '个人检查', '个人演示网关');
    const git = async (path: string, data: object) => {
      const response = await page.request.post(process.env.E2E_GIT + '/api/v1' + path, {
        headers: { Authorization: 'token ' + process.env.E2E_TOKEN },
        data,
      });
      expect(response.ok()).toBeTruthy();
    };
    await git('/user/repos', { name: 'solo', default_branch: 'main', auto_init: true });
    await link(page, '仓库管理').click();
    await link(page, '接入仓库').click();
    await page.getByLabel('实例地址').fill(process.env.E2E_GIT!);
    await page.getByLabel('机器人访问令牌').fill(process.env.E2E_TOKEN!);
    await button(page, '验证并授权').click();
    await page
      .getByRole('row')
      .filter({ hasText: 'reviewbot/solo' })
      .getByRole('button', { name: '验证权限' })
      .click();
    await button(page, '配置策略').click();
    await choose(page, '添加智能体版本', '个人检查 · v1');
    await button(page, '添加').click();
    await choose(page, '个人检查 · v1 提交', '仅提示');
    await button(page, '接入并安装钩子').click();
    await button(page, '确认').click();
    await expect(page.getByText('策略已保存', { exact: false })).toBeVisible();
    const repo = (await request(page, '/repos?space_id=' + sid)).items[0];
    expect((await admin.request.get('/api/v1/repos/' + repo.id)).status()).toBe(403);
    await git('/repos/reviewbot/solo/contents/note.txt', {
      branch: 'main',
      content: Buffer.from('hello').toString('base64'),
      message: 'personal review',
    });
    await expect
      .poll(
        async () =>
          (await request(page, '/repos/' + repo.id + '/runs')).items.some(
            (row: any) =>
              row.status === 'DONE' && row.decision === 'PASS' && row.summary.includes('演示模型'),
          ),
        { timeout: 35000 },
      )
      .toBeTruthy();
    const ledger = await request(page, '/companies/' + sid + '/ledger');
    expect(ledger.items.filter((i: any) => i.kind === 'byok' && i.amount_fen === 0)).toHaveLength(2);
    await link(page, '个人用量').click();
    await tab(page, '账单流水').click();
    await expect(page.getByRole('row').filter({ hasText: '自带模型' })).toHaveCount(2);
    await expect(tab(page, '账单流水')).toHaveAttribute('aria-selected', 'true');
    await page.screenshot({ path: 'test-results/personal.png', animations: 'disabled', fullPage: true });
  } finally {
    await request(admin, '/system/saas', { enabled: settings.enabled, version }, 'PUT');
    await admin.close();
  }
});

test('个人套餐独立管理、购买、续费与下架', async ({ page, browser }) => {
  const admin = await browser.newPage({ baseURL: process.env.E2E_URL });
  await login(admin);
  const settings = await request(admin, '/system/saas');
  const { version } = await request(
    admin,
    '/system/saas',
    { enabled: true, version: settings.version },
    'PUT',
  );
  try {
    await admin.goto('/system/plans');
    await tab(admin, '个人套餐').click();
    await button(admin, '新增套餐').click();
    await admin.setViewportSize({ width: 390, height: 844 });
    await expect(dialog(admin)).toBeVisible();
    const dialogWidth = await dialog(admin)
      .locator('.el-dialog')
      .evaluate((el) => el.clientWidth);
    expect(dialogWidth).toBeGreaterThan(330);
    expect(dialogWidth).toBeLessThan(390);
    await expect(admin.getByLabel('仓库上限')).toHaveCount(0);
    await admin.getByLabel('套餐名称').fill('个人月卡');
    await admin.getByLabel('套餐说明').fill('适合日常开发，在个人仓库中使用平台模型进行代码评审。');
    await admin.getByLabel('套餐价格').fill('29.90');
    await button(admin, '保存套餐').click();
    await admin.setViewportSize({ width: 1400, height: 920 });
    const row = admin.getByRole('row').filter({ hasText: '个人月卡' });
    await expect(row).toContainText('未上架');
    await row.getByText('编辑套餐').click();
    await admin.getByLabel('套餐价格').fill('29.00');
    await check(admin.getByLabel('上架销售'));
    await button(admin, '保存套餐').click();
    await expect(row).toContainText('¥29.00 / 30 天');
    await expect(row).toContainText('已上架');
    await tab(admin, '企业套餐').click();
    await expect(row).toHaveCount(0);
    await tab(admin, '个人套餐').click();
    await expect(row).toBeVisible();
    const plan = (await request(admin, '/plans?audience=personal')).items[0];
    expect(plan).toMatchObject({
      name: '个人月卡',
      audience: 'personal',
      billing_mode: 'fixed',
      price_fen: 2900,
      member_limit: 1,
      allow_byok: true,
    });
    await register(page);
    const sid = (await page.locator('.space-picker').getAttribute('data-space-id'))!;
    await link(page, '个人用量').click();
    await tab(page, '购买与续费').click();
    await expect(button(page, '购买套餐')).toBeDisabled();
    await expect(page.locator('.offers .el-card')).toHaveCount(1);
    await expect(page.locator('.offers')).not.toContainText('仓库上限');
    await expect(admin.locator('.el-message')).toHaveCount(0);
    await admin.screenshot({ path: 'test-results/plan-admin.png', animations: 'disabled', fullPage: true });
    const sent: Record<string, unknown>[] = [];
    await page.route('**/api/v1/companies/*/orders**', (route) => {
      if (route.request().method() === 'GET')
        return route.fulfill({ json: { payment_enabled: true, sandbox: true, items: [], total: 0 } });
      sent.push(route.request().postDataJSON());
      return route.fulfill({
        json: {
          order: { space_id: sid, kind: 'package', amount_fen: 2900, status: 'pending' },
          pay_url: 'https://example.test/invalid',
        },
      });
    });
    await page.reload();
    await tab(page, '购买与续费').click();
    await expect(button(page, '购买套餐')).toBeEnabled();
    await page.screenshot({ path: 'test-results/plan-personal.png', animations: 'disabled', fullPage: true });
    await button(page, '购买套餐').click();
    await expect(page.getByText(/为「个人空间」购买个人月卡/)).toBeVisible();
    await button(page, '确认').click();
    await expect.poll(() => sent.length).toBe(1);
    expect(sent[0]).toEqual({
      kind: 'package',
      plan_id: plan.id,
      plan_version: plan.version,
      request_id: expect.any(String),
    });
    const base = await request(page, '/companies/' + sid);
    await page.route('**/api/v1/companies/' + sid, (route) =>
      route.fulfill({
        json: {
          ...base,
          plan_id: plan.id,
          plan_name: plan.name,
          plan_active: true,
          billing_mode: 'fixed',
          expires_at: new Date(Date.now() + 86400000).toISOString(),
        },
      }),
    );
    await page.reload();
    await expect(page.getByText(/个人套餐有效至/)).toBeVisible();
    await tab(page, '购买与续费').click();
    await expect(button(page, '续费套餐')).toBeEnabled();
    await page.setViewportSize({ width: 390, height: 844 });
    expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBe(390);
    await button(admin, '下架').click();
    await button(admin, '确认').click();
    await expect(row).toContainText('未上架');
    await page.reload();
    await tab(page, '购买与续费').click();
    await expect(page.getByText('暂无上架套餐。')).toBeVisible();
    await expect(page.getByText(/个人套餐有效至/)).toBeVisible();
    await button(admin, '上架').click();
    await button(admin, '确认').click();
    await expect(row).toContainText('已上架');
    expect(await page.pageErrors()).toHaveLength(0);
  } finally {
    await request(admin, '/system/saas', { enabled: settings.enabled, version }, 'PUT');
    await admin.close();
  }
});
