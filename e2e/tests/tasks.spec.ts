import { expect, test } from '@playwright/test';
import { addTask, hydrated, logIn, openMyTasksList, taskRow, unique } from './helpers';

test('create a task, comment on it and complete it', async ({ page }) => {
  await logIn(page);
  await openMyTasksList(page);
  const name = unique('E2E task');
  await addTask(page, name);

  // It is saved: still there after a reload.
  await page.reload();
  await hydrated(page);
  await expect(taskRow(page, name)).toBeVisible();

  // Open the task and post a comment.
  await expect(async () => {
    await taskRow(page, name).hover();
    await taskRow(page, name).locator('.pl-cell__details').click();
    await expect(page).toHaveURL(/\/task\//, { timeout: 2_000 });
  }).toPass({ timeout: 60_000 });
  await hydrated(page);
  const comment = `Looks good ${Date.now()}`;
  const box = page.locator('.pl-td-comment__box');
  await box.click();
  // Type only once the editor has focus, or the first keys are lost.
  await expect(box).toHaveAttribute('data-focused', '');
  await page.keyboard.type(comment);
  await page.getByRole('button', { name: 'Comment', exact: true }).click();
  await expect(page.locator('.pl-td-feeds').getByText(comment)).toBeVisible();

  // Complete it from the task detail.
  const complete = page.locator('.pl-td-complete');
  await expect(complete).toHaveText(/Mark complete/);
  const saved = page.waitForResponse(
    (r) => r.url().includes('/api/graphql') && /"completed"\s*:\s*true/.test(r.request().postData() ?? ''),
  );
  await complete.click();
  await expect(complete).toHaveText(/Completed/);
  expect((await saved).status()).toBe(200);
  await page.waitForLoadState('networkidle');

  // The comment and the completion are persisted.
  await page.reload();
  await hydrated(page);
  await expect(page.locator('.pl-td-feeds').getByText(comment)).toBeVisible();
  await expect(page.locator('.pl-td-complete')).toHaveText(/Completed/);
});

test('completing a task from the list checks it off', async ({ page }) => {
  await logIn(page);
  await openMyTasksList(page);
  const name = unique('E2E done');
  await addTask(page, name);
  const check = taskRow(page, name).getByRole('checkbox', { name: 'Mark complete' });
  const saved = page.waitForResponse(
    (r) => r.url().includes('/api/graphql') && /"completed"\s*:\s*true/.test(r.request().postData() ?? ''),
    { timeout: 60_000 },
  );
  // Checked, then (with the default "Incomplete tasks" filter) it leaves the list.
  await expect(async () => {
    if ((await taskRow(page, name).count()) > 0 && (await check.getAttribute('aria-checked')) !== 'true') {
      await check.click();
    }
    await expect
      .poll(async () => (await taskRow(page, name).count()) === 0
        || (await check.getAttribute('aria-checked')) === 'true', { timeout: 3_000 })
      .toBe(true);
  }).toPass({ timeout: 60_000 });
  expect((await saved).status()).toBe(200);
  await page.waitForLoadState('networkidle');
  await page.reload();
  await hydrated(page);
  await expect(taskRow(page, name)).toHaveCount(0);
});
