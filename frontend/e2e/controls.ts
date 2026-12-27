import { expect, type Page, type Locator } from '@playwright/test';
export const tab = (page: Page, name: string) => page.getByRole('tab', { name, exact: true });
export const picker = (page: Page, name: string) =>
  page.locator('.el-select').filter({ has: page.getByRole('combobox', { name, exact: true }) });
export const selected = (page: Page, name: string) =>
  picker(page, name).locator('.el-select__selected-item.el-select__placeholder');
export async function options(page: Page, name: string) {
  await picker(page, name).locator('.el-select__wrapper').click();
  const list = page.getByRole('listbox');
  await expect(list).toBeVisible();
  return list.getByRole('option');
}
export async function choose(page: Page, name: string, value: string | RegExp) {
  const list = await options(page, name);
  const match = list.filter({ hasText: value });
  await expect(match).toHaveCount(1);
  await match.click();
  await expect(page.getByRole('listbox')).toHaveCount(0);
}
export async function check(box: Locator, expected = true) {
  await box.locator('xpath=ancestor::label[1]').click();
  await expect(box).toBeChecked({ checked: expected });
}
