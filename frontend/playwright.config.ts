import { defineConfig } from '@playwright/test';
import { existsSync } from 'node:fs';
if (!process.env.E2E_URL) throw new Error('Run npm run test:e2e to provision isolated services');
export default defineConfig({
  testDir: 'e2e',
  workers: 1,
  timeout: 90000,
  expect: { timeout: 12000 },
  reporter: 'list',
  use: {
    actionTimeout: 15000,
    channel: existsSync('/Applications/Google Chrome.app') ? 'chrome' : undefined,
    baseURL: process.env.E2E_URL,
    locale: 'zh-CN',
    viewport: { width: 1400, height: 920 },
    trace: 'off',
    video: 'off',
  },
});
