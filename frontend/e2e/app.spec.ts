import { tab, selected, choose, options } from './controls';
import { randomUUID } from 'node:crypto';
import { test, expect, type Page } from '@playwright/test';
test.afterEach(async ({ page }) => {
  expect((await page.pageErrors()).length).toBe(0);
});
const password = process.env.E2E_PASSWORD!;
const button = (page: Page, name: string) => page.getByRole('button', { name, exact: true });
const ownerEmail = randomUUID() + '@example.test';
const adminEmail = 'admin@example.test';
test.beforeAll(async ({ browser }) => {
  const page = await browser.newPage({ baseURL: process.env.E2E_URL });
  await rh(page, '/auth/register', { email: ownerEmail, password });
  await rh(page, '/auth/verify', {
    email: ownerEmail,
    code: (await readMail(page, ownerEmail)).match(/\d{8}/)![0],
  });
  await rh(page, '/auth/login', { email: ownerEmail, password });
  await rh(page, '/spaces', { name: '企业研发团队' });
  await page.close();
});
async function login(page: Page, email = ownerEmail) {
  await page.goto('/login');
  await page.getByLabel('邮箱地址').fill(email);
  await page.locator('#secret').fill(password);
  await button(page, '登录').click();
  await expect(
    page.getByRole('heading', { name: email === adminEmail ? '平台概览' : '工作台' }),
  ).toBeVisible();
}
async function readMail(page: Page, email: string) {
  let id = '';
  await expect
    .poll(async () => {
      const result = await page.request.get(process.env.E2E_MAIL + '/api/v1/messages');
      id = (await result.json()).messages.find((m: any) => m.To.some((a: any) => a.Address === email))?.ID;
      return !!id;
    })
    .toBeTruthy();
  const mail = await page.request.get(process.env.E2E_MAIL + '/api/v1/message/' + id);
  return (await mail.json()).Text as string;
}
test('平台管理员仅能进入全站运维，企业用户无法访问平台接口', async ({ page }) => {
  const workspace: string[] = [];
  page.on('request', (req) => {
    const path = new URL(req.url()).pathname;
    if (/^\/api\/v1\/(spaces|repos|companies|dashboard|agents|git-instances)(\/|$)/.test(path))
      workspace.push(path);
  });
  await login(page, adminEmail);
  await expect(page).toHaveURL('/system/overview');
  await expect(page.getByText('有效账号')).toBeVisible();
  await expect(page.getByLabel('切换空间')).toHaveCount(0);
  await expect(page.getByLabel('切换仓库')).toHaveCount(0);
  await expect(page.locator('#sidebar')).not.toContainText('仓库管理');
  await page.screenshot({ path: 'test-results/platform.png' });
  await page.goto('/policy');
  await expect(page).toHaveURL('/system/overview');
  await page.goto('/account');
  await expect(page.getByRole('heading', { name: '账号安全' })).toBeVisible();
  await expect(tab(page, '我的空间')).toHaveCount(0);
  expect(workspace).toEqual([]);
  for (const path of ['/spaces', '/dashboard', '/repos', '/agents', '/git-instances']) {
    expect((await page.request.get('/api/v1' + path)).status(), path).toBe(403);
  }
  expect((await page.request.post('/api/v1/repos', { data: {} })).status()).toBe(403);
  await button(page, '退出登录').click();
  await expect(button(page, '登录')).toBeVisible();
  await login(page);
  await expect(page.locator('#sidebar')).not.toContainText('平台概览');
  for (const path of ['overview', 'git-oauth', 'settings', 'companies']) {
    expect((await page.request.get('/api/v1/system/' + path)).status(), path).toBe(403);
  }
});
test('宽屏首页、登录和空仓库工作台', async ({ page }) => {
  await page.goto('/');
  const widthOf = (selector: string) => page.locator(selector).evaluate((node) => node.clientWidth);
  const assertFits = async () => {
    const width = await page.evaluate(() => document.documentElement.scrollWidth);
    expect(width).toBe(page.viewportSize()!.width);
  };
  const standard = await widthOf('.hero');
  for (const [width, height] of [
    [1920, 1080],
    [2560, 1440],
    [3440, 1440],
    [3840, 2160],
  ]) {
    await page.setViewportSize({ width, height });
    await assertFits();
    await expect(page.locator('.site-header nav a').first()).toHaveCSS('font-size', '14px');
    await expect(page.locator('.hero h1')).toHaveCSS('font-size', '48px');
    await expect(page.locator('.hero .description')).toHaveCSS('font-size', '16px');
    await expect(page.locator('#examples h2')).toHaveCSS('font-size', '36px');
    expect(await widthOf('.hero')).toBeGreaterThan(standard);
    expect(await widthOf('.features')).toBe(await widthOf('.hero'));
    await expect(page.locator('.features')).toBeInViewport({ ratio: 1 });
  }
  await page.setViewportSize({ width: 2560, height: 1440 });
  await page.getByRole('link', { name: '登录', exact: true }).click();
  await expect(page.locator('.auth')).toBeInViewport({ ratio: 1 });
  await expect(page.getByLabel('邮箱地址')).toHaveCSS('font-size', '14px');
  await assertFits();
  await login(page);
  await expect(page.locator('#sidebar nav a').first()).toHaveCSS('font-size', '14px');
  await expect(page.getByText('开始第一次评审')).toBeVisible();
  await assertFits();
  const sidebar = await page.locator('#sidebar').boundingBox();
  const main = await page.locator('#content').boundingBox();
  expect(main!.x).toBeCloseTo(sidebar!.x + sidebar!.width, 0);
  const guide = await page.locator('.guide').boundingBox();
  const trends = await page.locator('.trends').boundingBox();
  expect(guide!.y).toBeCloseTo(trends!.y, 0);
  expect(guide!.x + guide!.width).toBeLessThan(trends!.x);

  await page.setViewportSize({ width: 320, height: 780 });
  await page.getByLabel('开始日期').click();
  await expect(page.locator('.el-date-picker:visible')).toBeInViewport({ ratio: 1 });
  await assertFits();
  await page.keyboard.press('Escape');
});
test('官网首页展示与进入登录页', async ({ page }) => {
  await page.goto('/');
  await expect(page.getByRole('heading', { level: 1, name: /AI 代码评审平台/ })).toBeVisible();
  await expect(page.getByRole('heading', { name: '核心产品' })).toBeVisible();
  await button(page, '拉取请求评审').click();
  await expect(page.getByText('建议补充并发重试测试')).toBeVisible();
  await button(page, '合并前评审').click();
  await expect(page.getByText('当前快照已通过评审')).toBeVisible();
  await page.getByRole('button', { name: /多智能体协作/ }).click();
  await expect(page.getByText('ReviewHub Agents', { exact: true }).first()).toBeVisible();
  await page.getByRole('button', { name: /三阶段策略引擎/ }).click();
  await expect(page.getByText(/按来源分支与目标分支/)).toBeVisible();
  await page.setViewportSize({ width: 390, height: 844 });
  expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBe(390);
  await page
    .locator('.features')
    .getByRole('link', { name: /私有化部署/ })
    .click();
  await expect(page).toHaveURL('/deployment');
  await page.getByRole('button', { name: /获取演示命令/ }).click();
  await expect(page.getByRole('dialog')).toContainText('bash scripts/demo.sh');
  await page.keyboard.press('Escape');
  await expect(page.getByRole('dialog')).toBeHidden();
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.getByRole('link', { name: '登录', exact: true }).click();
  await expect(page.getByRole('heading', { name: '登录工作区' })).toBeVisible();
});
test('官网主导航仅显示首页和关于我们，手机与桌面均可切换', async ({ page }) => {
  await page.goto('/');
  const nav = page.getByRole('navigation', { name: '官网导航' });
  for (const width of [1440, 390]) {
    await page.setViewportSize({ width, height: 900 });
    if (width === 390) await button(page, '展开导航').click();
    await expect(nav.getByRole('link')).toHaveText(['首页', '关于我们']);
    await expect(nav.getByText('首页')).toHaveAttribute('aria-current', 'page');
    await nav.getByText('关于我们').click();
    await expect(page).toHaveURL('/about');
    await expect(page.getByRole('heading', { name: '我们为什么做 ReviewHub' })).toBeVisible();
    await expect(page.locator('.roles article')).toHaveCount(3);
    await expect(page.locator('.principles')).toContainText('最终合并权限由 Git 平台控制');
    if (width === 390) {
      await expect(button(page, '展开导航')).toHaveAttribute('aria-expanded', 'false');
      await button(page, '展开导航').click();
    }
    await expect(nav.getByText('关于我们')).toHaveAttribute('aria-current', 'page');
    await nav.getByText('首页').click();
    await expect(page).toHaveURL('/');
  }
});
test('官网二级页面可从页脚进入并独立刷新', async ({ page }) => {
  await page.goto('/');
  const publisher = '山东省云鹊网络科技有限公司';
  await expect(page.locator('.hero')).toContainText(publisher);
  const footer = page.locator('.site-footer');
  for (const [entry, label, path] of [
    ['三阶段策略引擎', '核心产品', '/products?module=engine'],
    ['查看评审示例', '评审示例', '/examples'],
    ['了解评审流程', '评审流程', '/workflow'],
    ['Git 接入指南', '接入方式', '/integrations'],
    ['对比部署方案', '交付与部署', '/deployment'],
    ['帮助中心', '常见问题', '/faq'],
    ['了解我们', '关于我们', '/about'],
  ]) {
    const link = footer.getByRole('link', { name: entry, exact: true });
    await expect(link).toHaveAttribute('href', path);
    await link.click();
    await expect(page).toHaveURL(path);
    await expect(page.getByRole('heading', { level: 1 })).toHaveText(label);
    await page.reload();
    await expect(page).toHaveTitle(label + ' · ReviewHub');
    await expect(footer).toContainText(publisher);
  }
  await expect(page.locator('main')).toContainText(publisher);
  await page.getByRole('navigation', { name: '面包屑' }).getByRole('link', { name: '首页' }).click();
  await expect(page).toHaveURL('/');
  await page.getByRole('link', { name: '登录', exact: true }).click();
  await expect(page.locator('.login-publisher')).toContainText(publisher);
  await page.locator('.login-publisher a').click();
  await expect(page).toHaveURL('/about');
});
test('官网二级页面可切换产品和平台并搜索帮助', async ({ page }) => {
  await page.goto('/');
  await page
    .locator('.features')
    .getByRole('link', { name: /多智能体协作/ })
    .click();
  await expect(page).toHaveURL('/products?module=agents');
  await expect(page.locator('article h2')).toHaveText('多智能体协作');
  await page
    .getByRole('navigation', { name: '产品模块' })
    .getByRole('link', { name: /Git 接入与网桥/ })
    .click();
  await page.getByRole('link', { name: '选择 Git 平台' }).click();
  await page.getByRole('link', { name: 'Gogs', exact: true }).click();
  await page.reload();
  await expect(page.locator('article h2')).toHaveText('Gogs 接入指南');
  await expect(page.locator('article')).toContainText('不向远端回写');
  await page.setViewportSize({ width: 390, height: 844 });
  const steps = page.locator('.guide-steps li');
  expect((await steps.nth(1).boundingBox())!.y).toBeGreaterThan((await steps.first().boundingBox())!.y);
  await page.locator('.site-footer').getByRole('link', { name: '帮助中心' }).click();
  const search = page.getByRole('searchbox');
  await search.fill('mailpit');
  await expect(page.locator('.faq .el-collapse-item')).toHaveCount(1);
  await page.locator('.faq .el-collapse-item__header').click();
  await expect(page.locator('.faq .el-collapse-item__content p')).toContainText('18025');
  await search.fill('no-such-topic');
  await button(page, '清空搜索').click();
  await expect(search).toHaveValue('');
  await expect(page.locator('.faq .el-collapse-item')).toHaveCount(11);
});
test('注册、邮箱验证、登录、创建空间与退出', async ({ page }) => {
  const email = randomUUID() + '@example.test';
  await page.goto('/login');
  await expect(button(page, '注册账号')).toBeVisible();
  await page.screenshot({ path: 'test-results/login.png' });
  await button(page, '注册账号').click();
  await page.getByLabel('邮箱地址').fill(email);
  await page.locator('#secret').fill(password);
  await button(page, '发送验证码').click();
  await expect(page.getByLabel('邮箱验证码')).toBeVisible();
  const code = (await readMail(page, email)).match(/\d{8}/)![0];
  await page.getByLabel('邮箱验证码').fill(code);
  await button(page, '验证邮箱').click();
  await expect(page.getByText('验证成功', { exact: false })).toBeVisible();
  await login(page, email);
  await expect(page.getByText('开始第一次评审')).toBeVisible();
  await page.screenshot({ path: 'test-results/empty.png' });
  await button(page, '创建团队').click();
  await page.getByLabel('团队名称').fill('评审协作组');
  await page.getByRole('dialog').getByRole('button', { name: '创建团队' }).click();
  await expect(selected(page, '切换空间')).toHaveText('评审协作组');
  await button(page, '退出登录').click();
  await expect(button(page, '登录')).toBeVisible();
});
test('移动端登录和导航', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await login(page, adminEmail);
  await expect(page.getByText('有效账号')).toBeVisible();
  await page.screenshot({ path: 'test-results/platform-mobile.png', fullPage: true });
  expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBe(390);
  await button(page, '打开导航').click();
  await page.getByRole('link', { name: '系统运维', exact: true }).click();
  await expect(page.getByRole('combobox', { name: '注册策略' })).toBeVisible();
});
test('机器人授权、仓库预检、自动钩子与验签', async ({ page }) => {
  await login(page);
  await page.getByRole('link', { name: '接入仓库', exact: true }).click();
  await page.getByLabel('实例地址').fill(process.env.E2E_GIT!);
  await page.getByLabel('机器人访问令牌').fill(process.env.E2E_TOKEN!);
  await button(page, '验证并授权').click();
  await choose(page, '项目模式', '团队');
  await button(page, '验证权限').click();
  await expect(page.getByText('仅报告，未强制保护', { exact: true })).toBeVisible();
  await button(page, '配置策略').click();
  await expect(page.getByRole('columnheader', { name: '合并前', exact: true })).toBeVisible();
  await page.screenshot({ path: 'test-results/wizard.png' });
  await button(page, '接入并安装钩子').click();
  await button(page, '确认').click();
  await expect(page.getByText('策略已保存', { exact: false })).toBeVisible();
  await page.getByRole('link', { name: '验证投递' }).click();
  await button(page, '测试投递').click();
  await expect(page.getByText('已请求投递', { exact: false })).toBeVisible();
  await expect(page.getByText('已收到新的有效签名投递', { exact: false })).toBeVisible({ timeout: 30000 });
  await page.screenshot({ path: 'test-results/hook.png' });
  await page.getByRole('link', { name: '三阶段策略' }).click();
  await choose(page, '推送评审范围', '仅最新提交');
  await page.getByLabel('来源分支').fill('feature');
  await button(page, '预览匹配').click();
  await expect(page.getByText('命中 默认规则', { exact: false })).toBeVisible();
  await button(page, '保存新版本').click();
  await button(page, '确认').click();
  await expect(page.getByRole('heading', { name: /团队模式 · v2/ })).toBeVisible();
  await forge(page, '/repos/reviewbot/sample/contents/test.txt', {
    branch: 'main',
    new_branch: 'feature',
    content: Buffer.from('content').toString('base64'),
    message: 'browser commit',
  });
  await forge(page, '/repos/reviewbot/sample/pulls', { title: 'Test PR', base: 'main', head: 'feature' });
  await page.getByRole('link', { name: '评审记录' }).click();
  await expect(page.getByRole('link', { name: '代码质量 · v1' }).first()).toBeVisible({ timeout: 35000 });
  await page.getByRole('link', { name: '代码质量 · v1' }).first().click();
  await expect(page.getByText('原始报告')).toBeVisible();
  await page.reload();
  await expect(page.getByText('原始报告')).toBeVisible();
  await button(page, '查看同 SHA 的评审').click();
  await expect(page.locator('table').getByRole('link', { name: '代码质量 · v1' }).first()).toBeVisible();
  await button(page, '收起').click();
  await page.screenshot({ path: 'test-results/run.png' });
  await page.getByRole('link', { name: '回写日志' }).click();
  await expect(page.locator('tbody').getByText('已投递', { exact: true }).first()).toBeVisible({
    timeout: 35000,
  });
  await page.getByRole('link', { name: '工作台' }).click();
  await expect(page.getByText('最近评审')).toBeVisible();
  await page.screenshot({ path: 'test-results/dashboard.png' });
  await page.setViewportSize({ width: 2560, height: 1440 });
  const trends = await page.locator('.trends').boundingBox();
  const recent = await page.locator('.recent').boundingBox();
  expect(recent!.y).toBeCloseTo(trends!.y, 0);
  expect(trends!.x + trends!.width).toBeLessThan(recent!.x);
  await expect(page.getByText('最近评审')).toBeInViewport();
  await page.screenshot({ path: 'test-results/dashboard-wide.png' });
  await page.setViewportSize({ width: 1400, height: 920 });
  const comments = await forge(page, '/repos/reviewbot/sample/issues/1/comments', undefined, 'GET');
  expect(
    comments.some((c: any) => c.body.includes('ReviewHub') && c.user.login === 'reviewbot'),
  ).toBeTruthy();
  await page.getByRole('link', { name: '仓库管理' }).click();
  await page.getByText('查看阶段').first().click();
  await expect(page.getByText('默认规则 · v2')).toBeVisible();
  await page.getByRole('link', { name: '钩子与事件' }).click();
  await button(page, '暂停接入').click();
  await button(page, '取消').click();
  await expect(button(page, '测试投递')).toBeVisible();
  await button(page, '暂停接入').click();
  await button(page, '确认').click();
  await expect(page.getByText('已暂停', { exact: true })).toBeVisible();
  await button(page, '修复并重新检测').click();
  await button(page, '确认').click();
  await expect(button(page, '测试投递')).toBeVisible();
});

async function forge(page: Page, path: string, data: any, method = 'POST', actor = 'bot') {
  const token = actor === 'bot' ? process.env.E2E_TOKEN : process.env.E2E_HUMAN;
  const response = await page.request.fetch(process.env.E2E_GIT + '/api/v1' + path, {
    method,
    data,
    headers: { Authorization: 'token ' + token },
  });
  expect(response.ok(), path + ' HTTP ' + response.status()).toBeTruthy();
  if (response.status() !== 204) return response.json();
}
async function rh(page: Page, path: string, data?: any, method = data ? 'POST' : 'GET') {
  const response = await page.request.fetch('/api/v1' + path, {
    method,
    data,
    headers: { Origin: process.env.E2E_URL! },
  });
  expect(response.ok(), path + ' HTTP ' + response.status()).toBeTruthy();
  return response.json();
}
test('智能体六步、试运行、版本发布及回滚', async ({ page }) => {
  await login(page);
  await page.getByRole('link', { name: '智能体库' }).click();
  await button(page, '新建智能体').click();
  await page.getByLabel('智能体名称').fill('评审测试');
  await button(page, '下一步').click();
  await page.getByLabel('评审指令').fill('核对 {{sha}} 的正确性');
  for (let i = 0; i < 3; i++) await button(page, '下一步').click();
  await page.locator('textarea').fill('sample');
  await button(page, '执行试运行').click();
  await expect(page.getByText('通过', { exact: true })).toBeVisible();
  await button(page, '下一步').click();
  await button(page, '确认发布').click();
  await button(page, '确认').click();
  await expect(page.getByText('评审测试 · v1 已发布')).toBeVisible();
  await button(page, '返回智能体库').click();
  await page.getByRole('row').filter({ hasText: '评审测试' }).getByText('版本对比').click();
  await button(page, '回滚到 v1').click();
  await button(page, '确认').click();
  await expect(button(page, '回滚到 v2')).toBeVisible();
});
test('模型配置、连接测试、文档纯文本与停用', async ({ page }) => {
  await login(page);
  await page.getByRole('link', { name: '资源管理' }).click();
  await button(page, '新增模型').click();
  await page.getByLabel('资源名称').fill('模型连接');
  await page.getByLabel('模型标识').fill('demo');
  await button(page, '保存版本').click();
  await button(page, '测试连接').click();
  await expect(page.getByText('模型网关连接成功')).toBeVisible();
  await tab(page, '规范文档').click();
  await button(page, '新增规范文档').click();
  await page.getByLabel('资源名称').fill('文档规范');
  await page.getByLabel('规范正文').fill('<button>非活动标记</button>');
  await button(page, '保存版本').click();
  await page.getByText('查看配置').click();
  await expect(page.getByText('<button>非活动标记</button>', { exact: false })).toBeVisible();
  await expect(button(page, '非活动标记')).toHaveCount(0);
  await button(page, '停用').click();
  await button(page, '确认').click();
  await expect(page.getByRole('cell', { name: '已停用' })).toBeVisible();
});
test('团队邀请链接清理、授权与观察者隔离', async ({ page, browser }) => {
  await login(page);
  await button(page, '创建团队').click();
  await page.getByLabel('团队名称').fill('邀请测试');
  await page.getByRole('dialog').getByRole('button', { name: '创建团队' }).click();
  await expect(selected(page, '切换空间')).toHaveText('邀请测试');
  await page.getByRole('link', { name: '成员与角色', exact: true }).click();
  await button(page, '邀请成员').click();
  const email = randomUUID() + '@example.test';
  await page.getByLabel('成员邮箱').fill(email);
  await button(page, '发送邀请').click();
  await button(page, '确认').click();
  await expect(page.getByText('待接受', { exact: true })).toBeVisible();
  const url = (await readMail(page, email)).match(/http[^\s]+/)![0];
  const other = await browser.newPage({ baseURL: process.env.E2E_URL });
  await other.goto(url);
  await expect(button(other, '注册账号')).toBeVisible();
  await expect(other).toHaveURL(process.env.E2E_URL + '/login');
  await button(other, '注册账号').click();
  await other.getByLabel('邮箱地址').fill(email);
  await other.locator('#secret').fill(password);
  await button(other, '发送验证码').click();
  await expect(other.getByLabel('邮箱验证码')).toBeVisible();
  const code = (await readMail(page, email)).match(/\d{8}/)![0];
  await other.getByLabel('邮箱验证码').fill(code);
  await button(other, '验证邮箱').click();
  await expect(button(other, '登录')).toBeVisible();
  await other.locator('#secret').fill(password);
  await button(other, '登录').click();
  await button(other, '接受邀请').click();
  await expect(selected(other, '切换空间')).toHaveText('邀请测试');
  await expect(other.getByRole('link', { name: '接入仓库' })).toHaveCount(0);
  await other.getByRole('link', { name: '智能体库' }).click();
  await expect(other.getByText('内置 · 代码质量')).toBeVisible();
  await expect(button(other, '新建智能体')).toHaveCount(0);
  await other.close();
  await tab(page, '空间成员').click();
  await expect(page.getByRole('cell', { name: email, exact: true })).toBeVisible();
  await page.getByRole('row').filter({ hasText: email }).getByText('停用').click();
  await button(page, '确认').click();
  await expect(button(page, '重新启用')).toBeVisible();
});
test('重置密码、站内通知、审计与注销其他会话', async ({ page, browser }) => {
  const email = randomUUID() + '@example.test';
  await rh(page, '/auth/register', { email, password });
  await rh(page, '/auth/verify', { email, code: (await readMail(page, email)).match(/\d{8}/)![0] });
  await page.goto('/login');
  await button(page, '忘记密码？').click();
  await page.getByLabel('邮箱地址').fill(email);
  await button(page, '发送验证码').click();
  await expect(page.getByLabel('邮箱验证码')).toBeVisible();
  await page.getByLabel('邮箱验证码').fill((await readMail(page, email)).match(/\d{8}/)![0]);
  await page.locator('#secret').fill(password);
  await button(page, '重置密码').click();
  await expect(page.getByText('密码已重置', { exact: false })).toBeVisible();
  await login(page, email);
  const other = await browser.newPage({ baseURL: process.env.E2E_URL });
  await login(other, email);
  await page.getByRole('link', { name: '账号与空间', exact: true }).click();
  await tab(page, '有效会话').click();
  await button(page, '注销会话').click();
  await button(page, '确认').click();
  await expect(button(page, '注销会话')).toHaveCount(0);
  await other.reload();
  await expect(button(other, '登录')).toBeVisible();
  await other.close();
  await page.getByRole('link', { name: '站内通知' }).click();
  await expect(page.getByRole('combobox', { name: '事件范围' })).toBeVisible();
  await page.getByRole('link', { name: '审计记录' }).click();
  await expect(page.getByLabel('按操作名筛选')).toBeVisible();
});

test('Gitea OAuth 绑定、复核、例外申请和另一位成员审批', async ({ page, browser }) => {
  test.setTimeout(105000);
  await login(page);
  const sid = (await rh(page, '/spaces', { name: '交付组' })).id;
  await page.reload();
  await choose(page, '切换空间', '交付组');
  await expect(selected(page, '切换空间')).toHaveText('交付组');
  const instance = await rh(page, '/git-instances', {
    space_id: sid,
    provider: 'gitea',
    base_url: process.env.E2E_GIT,
    token: process.env.E2E_TOKEN,
  });
  const redirect = process.env.E2E_URL + '/api/v1/auth/oauth/' + instance.id + '/callback';
  const app = await forge(
    page,
    '/user/applications/oauth2',
    { name: 'ReviewHub', confidential_client: true, redirect_uris: [redirect] },
    'POST',
    'human',
  );
  const operator = await browser.newPage({ baseURL: process.env.E2E_URL });
  await login(operator, adminEmail);
  const invitation = await rh(page, '/spaces/' + sid + '/invitations', {
    email: adminEmail,
    role: 'observer',
  });
  const inviteToken = (await readMail(page, adminEmail)).match(/invite_token=([^\s]+)/)![1];
  await rh(operator, '/invitations/' + invitation.id + '/accept', { token: inviteToken });
  await operator.goto('/system/git-oauth');
  await button(operator, '配置 OAuth').click();
  await operator.getByLabel('客户端 ID').fill(app.client_id);
  await operator.getByLabel('客户端密钥').fill(app.client_secret);
  await button(operator, '保存授权配置').click();
  await button(operator, '确认').click();
  await expect(operator.getByText('OAuth 已配置')).toBeVisible();
  expect((await operator.request.get('/api/v1/repos?space_id=' + sid)).status()).toBe(403);
  await operator.close();
  const base = process.env.E2E_GIT!;
  const form = await page.request.get(base + '/user/login');
  const csrf = (await form.text()).match(/name="_csrf" value="([^"]+)"/)![1];
  const loginResult = await page.request.post(base + '/user/login', {
    form: { _csrf: csrf, user_name: 'author', password: process.env.E2E_GIT_PASSWORD! },
    maxRedirects: 0,
  });
  expect([302, 303]).toContain(loginResult.status());
  await page.getByRole('link', { name: '账号与空间', exact: true }).click();
  await tab(page, 'Git 绑定').click();
  await button(page, '绑定账号').click();
  await page.waitForURL(base + '/login/oauth/authorize**');
  const grant = page.locator('form[action*="oauth/grant"]');
  await expect(grant.first()).toBeVisible();
  await grant.locator('button[value="true"],button.primary,button.green').first().click();
  await expect(page).toHaveURL(process.env.E2E_URL + '/dashboard');
  await expect(page.getByRole('heading', { name: '工作台' })).toBeVisible();
  const identities = await rh(page, '/me/identities');
  expect(identities.items.some((i: any) => i.instance_id === instance.id && i.external_id)).toBeTruthy();
  const project = await forge(
    page,
    '/user/repos',
    { name: 'approval', auto_init: true, default_branch: 'main' },
    'POST',
    'human',
  );
  const gitPath = '/repos/author/approval';
  await forge(page, gitPath + '/collaborators/reviewbot', { permission: 'admin' }, 'PUT', 'human');
  const commit = await forge(
    page,
    gitPath + '/contents/file.txt',
    {
      branch: 'main',
      new_branch: 'topic',
      message: 'change',
      content: Buffer.from('test').toString('base64'),
    },
    'POST',
    'human',
  );
  const repo = await rh(page, '/repos', {
    instance_id: instance.id,
    external_id: String(project.id),
    mode: 'team',
  });
  const endpoint = '/repos/' + repo.id;
  expect(repo.status).toBe('active');
  const email = randomUUID() + '@example.test';
  const other = await browser.newPage({ baseURL: process.env.E2E_URL });
  await rh(other, '/auth/register', { email, password });
  await rh(other, '/auth/verify', { email, code: (await readMail(page, email)).match(/\d{8}/)![0] });
  await login(other, email);
  const reviewer = await rh(other, '/me');
  const inv = await rh(page, '/spaces/' + sid + '/invitations', { email, role: 'reviewer' });
  const token = (await readMail(page, email)).match(/invite_token=([^\s]+)/)![1];
  await rh(other, '/invitations/' + inv.id + '/accept', { token });
  await page.reload();
  await page.getByRole('link', { name: '成员与角色', exact: true }).click();
  await tab(page, '仓库成员').click();
  await button(page, '授权仓库成员').click();
  await choose(page, '选择空间成员', email);
  await choose(page, '成员角色', '评审负责人');
  await button(page, '保存授权').click();
  await button(page, '确认').click();
  await expect(page.getByRole('cell', { name: email, exact: true })).toBeVisible();
  const tool = await rh(page, '/tools', {
    space_id: sid,
    repo_id: repo.id,
    name: '已授权报告',
    config: {
      kind: 'dependency',
      sha: commit.commit.sha,
      entries: [{ source: 'internal', entry: 'issue-1', decision: 'FAIL' }],
    },
  });
  const agent = await rh(page, '/agents', {
    space_id: sid,
    name: '依赖结论',
    draft: { kind: 'dependency', tool_ids: [tool.id], context: ['reports'] },
  });
  const v = await rh(page, '/agents/' + agent.id + '/publish', { version: agent.version });
  await rh(
    page,
    endpoint + '/policies',
    {
      version: 0,
      config: {
        exceptions: true,
        approvers: [reviewer.id],
        bindings: [{ agent_version_id: v.id, commit: 'off', pr: 'manual', premerge: 'required' }],
      },
    },
    'PUT',
  );
  await forge(page, gitPath + '/pulls', { title: 'Review me', base: 'main', head: 'topic' }, 'POST', 'human');
  await expect
    .poll(async () => (await rh(other, endpoint + '/manual-reviews')).total, { timeout: 30000 })
    .toBe(1);
  await other.reload();
  await choose(other, '切换空间', '交付组');
  await expect(selected(other, '切换仓库')).toHaveText('author/approval');
  await other.getByRole('link', { name: '人工复核' }).click();
  await button(other, '查看与处理').click();
  await other.getByLabel('处理意见').fill('人工已核对报告');
  await button(other, '批准').click();
  await button(other, '确认').click();
  await expect(other.getByText('处理完成')).toBeVisible();
  await expect
    .poll(async () => (await rh(page, endpoint + '/pulls/1/gate')).gate, { timeout: 30000 })
    .toBe('BLOCKED');
  await page.getByRole('link', { name: '评审记录' }).click();
  await page.getByRole('link', { name: '依赖结论 · v1' }).first().click();
  await button(page, '申请例外').click();
  await page.getByLabel('申请原因').fill('紧急修复');
  await page.getByLabel('补救计划').fill('下次发布前修复');
  await button(page, '提交申请').click();
  await button(page, '确认').click();
  await expect(page.getByRole('heading', { name: '例外合并' })).toBeVisible();
  await button(page, '查看与处理').click();
  await expect(button(page, '撤回')).toBeVisible();
  await expect(button(page, '批准')).toHaveCount(0);
  await other.getByRole('link', { name: '例外合并' }).click();
  await button(other, '查看与处理').click();
  await other.getByLabel('处理意见').fill('限定当前变更');
  await button(other, '批准').click();
  await button(other, '确认').click();
  await expect(other.getByRole('cell', { name: '已批准', exact: true }).first()).toBeVisible();
  await expect
    .poll(async () => (await rh(page, endpoint + '/pulls/1/gate')).gate, { timeout: 25000 })
    .toBe('APPROVED_EXCEPTION');
  await other.close();
  await page.keyboard.press('Escape');
  await button(page, '退出登录').click();
  await button(page, '使用 Git 登录').click();
  await page.getByLabel('实例 ID').fill(instance.id);
  await button(page, '使用 Git 登录').click();
  const authorize = page
    .locator(
      'form[action*="oauth/grant"] button[value="true"],form[action*="oauth/grant"] button.primary,form[action*="oauth/grant"] button.green',
    )
    .first();
  const dashboard = page.getByRole('heading', { name: '工作台' });
  await expect(authorize.or(dashboard)).toBeVisible();
  if (await authorize.isVisible()) await authorize.click();
  await expect(dashboard).toBeVisible();
  await page.getByRole('link', { name: '账号与空间', exact: true }).click();
  await tab(page, 'Git 绑定').click();
  await button(page, '解除绑定').click();
  await button(page, '确认').click();
  await expect(button(page, '绑定账号')).toBeVisible();
});
test('仪表板失败恢复与会话过期', async ({ page }) => {
  await page.route(
    '**/api/v1/dashboard?**',
    (r) =>
      r.fulfill({ status: 503, json: { code: 'unavailable', message: '统计维护中', trace_id: 'e2e-retry' } }),
    { times: 1 },
  );
  await login(page);
  await expect(page.getByRole('alert')).toContainText('e2e-retry');
  await button(page, '重新加载').click();
  await expect(page.getByText('评审总数')).toBeVisible();
  await page.context().clearCookies();
  await button(page, '刷新统计').click();
  await expect(button(page, '登录')).toBeVisible();
  await expect(page.getByLabel('切换空间')).toHaveCount(0);
});
test('系统运维展示异常依赖与积压任务，手机端可查看队列明细', async ({ page }) => {
  await login(page, adminEmail);
  await page.route('**/health/ready', (route) =>
    route.fulfill({
      status: 503,
      json: { ready: false, postgres: true, redis: false, migrations: true },
    }),
  );
  await page.route('**/api/v1/metrics', (route) =>
    route.fulfill({
      json: {
        postgres_bytes: 1048576,
        pool_idle: 2,
        pool_size: 4,
        streams: null,
        queue: [
          { kind: 'events', status: 'pending', count: 2, oldest_seconds: 120 },
          { kind: 'reviews', status: 'running', count: 1, oldest_seconds: 34 },
        ],
      },
    }),
  );
  await page.goto('/system');
  await expect(page.getByText('未就绪', { exact: true })).toBeVisible();
  await expect(page.getByText('异常', { exact: true })).toBeVisible();
  await expect(page.getByText(/暂时无法获取流长度/)).toBeVisible();
  await page.setViewportSize({ width: 360, height: 780 });
  await button(page, '未完成任务 3 项').click();
  const dialog = page.getByRole('dialog', { name: '未完成任务' });
  await expect(dialog.getByText('120 秒')).toBeVisible();
  await expect(dialog.getByText('reviews')).toBeVisible();
  expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBe(360);
  await page.keyboard.press('Escape');
  await expect(dialog).toBeHidden();
});
test('临时身份数据保留期限校验、确认和持久化', async ({ page }) => {
  await login(page, adminEmail);
  await page.getByRole('link', { name: '系统运维', exact: true }).click();
  const days = page.getByLabel(/临时身份数据过期后保留天数/);
  const save = button(page, '保存系统设置');
  await expect(days).toHaveValue('7');
  await days.fill('366');
  await expect(save).toBeDisabled();
  await days.fill('3');
  await save.click();
  await expect(page.getByText(/缩短保留期后.*无法撤销/)).toBeVisible();
  const written = page.waitForResponse(
    (r) => r.url().endsWith('/api/v1/system/settings') && r.request().method() === 'PUT',
  );
  await button(page, '确认').click();
  expect((await written).status()).toBe(200);
  await page.reload();
  await expect(days).toHaveValue('3');
  await expect(selected(page, '注册策略')).toHaveText('开放注册');
});

test('平台列表与后端一致，切换时清空凭据并区分直连与网桥', async ({ page }) => {
  await login(page);
  const { items, total } = await rh(page, '/git-providers');
  expect(total).toBe(6);
  expect(items.every((i: any) => i.strict === false)).toBe(true);
  await page.goto('/instances');
  await button(page, '添加实例').click();
  const dialog = page.getByRole('dialog');
  const platform = () => options(page, 'Git 平台');
  await expect(await platform()).toHaveText(items.map((i: any) => i.label));
  await page.keyboard.press('Escape');
  for (const entry of items) {
    await choose(page, 'Git 平台', entry.label);
    await expect(dialog.getByPlaceholder(entry.placeholder)).toBeVisible();
    await expect(dialog.getByText(/仅报告，未强制保护/)).toBeVisible();
    if (entry.verification === 'contract')
      await expect(dialog.getByText('契约验证，待实例实测', { exact: true })).toBeVisible();
  }
  await choose(page, 'Git 平台', items.find((i: any) => i.provider === 'github').label);
  await expect(dialog.getByText(/api\.github\.com/)).toBeVisible();
  await choose(page, 'Git 平台', items.find((i: any) => i.provider === 'gogs').label);
  await expect(dialog.getByText(/无需网桥.*真实 Push/)).toBeVisible();
  await dialog.getByLabel('实例地址').fill('https://gogs.example.test');
  await dialog.getByLabel('Gogs 访问令牌').fill('browser-fixture-only');
  await choose(page, 'Git 平台', items.find((i: any) => i.provider === 'generic').label);
  await expect(dialog.getByLabel('网桥根地址')).toHaveValue('');
  await expect(dialog.getByLabel('网桥专属令牌')).toHaveValue('');
  await expect(dialog.getByText(/Gitee.*Bitbucket.*Azure DevOps.*Codeup.*CODING.*Gogs/)).toBeVisible();
  await expect(dialog.getByText(/不要填写托管平台地址或令牌/)).toBeVisible();
  await page.setViewportSize({ width: 390, height: 844 });
  await expect(dialog.getByLabel('网桥专属令牌')).toBeVisible();
  expect(await dialog.evaluate((node) => node.scrollWidth <= node.clientWidth)).toBe(true);
  await page.setViewportSize({ width: 1400, height: 920 });
  // Change only the browser response to ensure ordering, names and availability come from the API.
  const altered = [
    { ...items[0], enabled: false, label: '已禁用测试入口' },
    { ...items[1], label: '当前测试入口' },
  ];
  await page.route('**/api/v1/git-providers', (r) => r.fulfill({ json: { items: altered, total: 2 } }));
  await page.reload();
  await button(page, '添加实例').click();
  await expect(await platform()).toHaveText(['已禁用测试入口（未启用）', '当前测试入口']);
  await expect(page.getByRole('option').first()).toHaveAttribute('aria-disabled', 'true');
  await expect(selected(page, 'Git 平台')).toHaveText(altered[1].label);
});

// Read-only UI fixtures for unsupported actions. No external Git credentials or requests.
for (const provider of ['generic', 'gogs']) {
  test(provider + ' 能力契约：仅团队、仅提交、无 OAuth 或远端回写', async ({ page }) => {
    await login(page);
    const user = await rh(page, '/me');
    const instance = {
      id: randomUUID(),
      owner_id: user.id,
      base_url: 'https://fixture.example.test',
      provider,
    };
    const repo = {
      id: randomUUID(),
      instance_id: instance.id,
      provider,
      path: 'fixture/repo',
      external_id: '17',
      mode: 'team',
      status: 'active',
      default_branch: 'main',
      base_url: instance.base_url,
    };
    const list = (items: unknown[]) => ({ items, total: items.length });
    await page.route(/\/api\/v1\/git-instances\?/, (r) => r.fulfill({ json: list([instance]) }));
    await page.route('**/api/v1/git-instances/' + instance.id + '/repos?**', (r) =>
      r.fulfill({ json: list([{ ...repo, external_id: '18' }]) }),
    );
    let mode = '';
    await page.route('**/api/v1/repos/preflight', (r) => {
      mode = r.request().postDataJSON().mode;
      return r.fulfill({ json: { ready: true, path: repo.path, permissions: { read: true, hooks: true } } });
    });
    await page.goto('/instances');
    await expect(page.getByText(instance.base_url, { exact: false })).toBeVisible();
    await expect(button(page, '配置 OAuth')).toHaveCount(0);
    await page.goto('/connect');
    await button(page, '选择实例').click();
    await expect(selected(page, '项目模式')).toHaveText('团队');
    await expect(page.getByRole('combobox', { name: '项目模式' })).toBeDisabled();
    await button(page, '验证权限').click();
    await expect(page.getByText('写检查 · 不适用')).toBeVisible();
    expect(mode).toBe('team');
    await button(page, '配置策略').click();
    await expect(page.getByRole('columnheader', { name: 'Commit' })).toBeVisible();
    await expect(page.getByRole('columnheader', { name: /PR|合并前/ })).toHaveCount(0);
    await page.route(/\/api\/v1\/repos\?/, (r) => r.fulfill({ json: list([repo]) }));
    const path = '**/api/v1/repos/' + repo.id;
    await page.route(path + '/effective-permissions', (r) =>
      r.fulfill({ json: { permissions: ['connect', 'owner', 'manage'] } }),
    );
    await page.route(path + '/hook', (r) => r.fulfill({ json: repo }));
    await page.route(path + '/deliveries?**', (r) => r.fulfill({ json: list([]) }));
    await page.route(path + '/writebacks?**', (r) =>
      r.fulfill({ json: list([{ id: randomUUID(), target: 'commit', status: 'LOCAL_ONLY', version: 1 }]) }),
    );
    await page.goto('/events');
    await expect(button(page, '修复并重新检测')).toBeVisible();
    await expect(page.getByRole('link', { name: '例外合并' })).toHaveCount(0);
    await expect(page.getByRole('link', { name: 'Commit 策略' })).toBeVisible();
    await page.getByText('模式与绑定设置').click();
    await expect(button(page, '切换为个人模式')).toHaveCount(0);
    await expect(button(page, '测试投递')).toHaveCount(provider === 'gogs' ? 0 : 1);
    if (provider === 'gogs') await expect(page.getByText(/真实 Push/)).toBeVisible();
    await page.getByRole('link', { name: '回写日志' }).click();
    await expect(page.locator('tbody').getByText('仅本地报告', { exact: true })).toBeVisible();
    await expect(page.getByText('已投递', { exact: true })).toHaveCount(0);
    await expect(button(page, '重试回写')).toHaveCount(0);
    await page.route(path + '/members?**', (r) => r.fulfill({ json: list([]) }));
    await page.route(path + '/roles', (r) => r.fulfill({ json: list([]) }));
    const config = {
      commit_mode: 'each',
      exceptions: true,
      approvers: [],
      branches: [],
      bindings: [
        {
          agent_version_id: randomUUID(),
          commit: 'hint',
          pr: 'required',
          premerge: 'manual',
          include: [],
          exclude: [],
          events: ['push', 'pull'],
          dependency_only: false,
        },
      ],
    };
    await page.route(path + '/policies', (r) => r.fulfill({ json: { version: 1, config } }));
    await page.route(path + '/policies/preview', (r) =>
      r.fulfill({ json: { reason: '默认规则', bindings: [] } }),
    );
    await page.getByRole('link', { name: 'Commit 策略' }).click();
    await expect(page.getByRole('columnheader', { name: 'Commit' })).toBeVisible();
    await expect(page.getByRole('columnheader', { name: /PR|合并前/ })).toHaveCount(0);
    await expect(page.getByLabel(/允许 PR 例外申请/)).toHaveCount(0);
    await page.getByLabel('来源分支').fill('main');
    const preview = page.waitForRequest(path + '/policies/preview');
    await button(page, '预览匹配').click();
    const submitted = (await preview).postDataJSON().config;
    expect(submitted.exceptions).toBe(false);
    expect(submitted.bindings[0]).toMatchObject({
      pr: 'off',
      premerge: 'off',
      events: ['push'],
      commit: 'hint',
    });
    await page.goto('/exceptions');
    await expect(page.getByText(/此平台不支持 PR 例外/)).toBeVisible();
  });
}
