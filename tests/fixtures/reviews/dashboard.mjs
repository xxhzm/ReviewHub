// Run against a fresh Vite build. All resources and API responses are local.
import assert from 'node:assert/strict';
import { existsSync } from 'node:fs';
import { createRequire } from 'node:module';
import { join } from 'node:path';

const require = createRequire(new URL('../../../frontend/package.json', import.meta.url));
const { chromium } = require('@playwright/test');
const dist = process.argv[2];
assert(dist && existsSync(join(dist, 'index.html')), 'Pass the Vite output directory');
const browser = await chromium.launch({
  channel: existsSync('/Applications/Google Chrome.app') ? 'chrome' : undefined,
});
try {
  const page = await browser.newPage({ locale: 'zh-CN', serviceWorkers: 'block' });
  page.setDefaultTimeout(5000);
  const errors = [];
  page.on('pageerror', (e) => errors.push(e.message));
  const data = {
    runs: 2,
    tokens: 44,
    passed: 0,
    pass_rate: 0,
    blocked: 1,
    pending_reviews: 0,
    writeback_errors: 0,
    duration_ms: 1530,
    queue_wait_ms: 140,
    queue_samples: 2,
    review_duration_ms: 1530,
    review_samples: 2,
    model_duration_ms: 1002,
    model_calls: 3,
    priced_calls: 2,
    unmetered_runs: 0,
    model_costs: [
      { currency: 'CNY', amount: '0.01002' },
      { currency: 'USD', amount: '0.00250' },
    ],
  };
  const origin = 'http://127.0.0.1:8123';
  await page.route('**/*', (route) => {
    const url = new URL(route.request().url());
    if (url.origin !== origin) return route.abort();
    const path = url.pathname;
    if (path === '/' || /^\/assets\/[\w.-]+\.(js|css)$/.test(path))
      return route.fulfill({ path: join(dist, path === '/' ? 'index.html' : path) });
    const json = {
      '/api/v1/me': { id: 'u', email: 'user@example.org', name: '隔离用户' },
      '/api/v1/spaces': { items: [{ id: 's', name: '测试空间', role: 'owner', kind: 'team' }], total: 1 },
      '/api/v1/repos': { items: [{ id: 'r', path: 'test/repo', status: 'active' }], total: 1 },
      '/api/v1/repos/r/effective-permissions': { permissions: ['view'] },
      '/api/v1/repos/r/runs': {
        items: [
          {
            id: 'item',
            agent_name: '本地检查',
            status: 'DONE',
            stage: 'pr',
            decision: 'PASS',
            duration_ms: 241,
            created_at: new Date().toISOString(),
          },
        ],
        total: 1,
      },
      '/api/v1/dashboard': data,
    }[path];
    return json ? route.fulfill({ json }) : route.abort();
  });
  const visible = (text) => page.getByText(text, { exact: true }).first().waitFor();
  await page.goto(origin);
  for (const width of [1400, 390]) {
    await page.setViewportSize({ width, height: 900 });
    for (const text of [
      '140 毫秒',
      '1.53 秒',
      '1.002 秒',
      'CNY 0.01002',
      'USD 0.00250',
      '1 次调用未提供费用',
      '241 毫秒',
    ])
      await visible(text);
    for (const metric of ['queue_wait_ms', 'review_duration_ms', 'model_duration_ms']) {
      await page.getByLabel('趋势指标').selectOption(metric);
      assert.equal(await page.locator('.chart strong').first().innerText(), String(data[metric]));
    }
    assert(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
  }
  Object.assign(data, { model_costs: [], priced_calls: 0, model_calls: 0, model_duration_ms: null });
  await page.getByLabel('刷新统计').click();
  await visible('未提供');
  await visible('未调用模型');
  assert.equal(await page.locator('.chart strong').first().innerText(), '—');
  data.unmetered_runs = 1;
  await page.getByLabel('刷新统计').click();
  await visible('1 项评审缺少模型用量记录，未计入模型耗时和费用。');
  assert.deepEqual(errors, []);
  console.log('Dashboard OK', browser.version(), '1400px and 390px, mixed, partial, offline and legacy');
} finally {
  await browser.close();
}
