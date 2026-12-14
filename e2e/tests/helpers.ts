import { expect, type Browser, type BrowserContext, type Locator, type Page } from '@playwright/test';

export const DEMO = {
  email: process.env.PLANIO_DEMO_EMAIL ?? 'demo@planio.dev',
  password: process.env.PLANIO_DEMO_PASSWORD ?? 'planio-demo-password',
};

/** A name nobody else uses, so tests can find their own rows. */
export function unique(prefix: string): string {
  return `${prefix} ${Date.now().toString(36)}${Math.floor(Math.random() * 1e4)}`;
}

/**
 * Wait until the wasm bundle has loaded and the page settled, so the server
 * rendered markup is hydrated (clicks before that do nothing).
 */
export async function hydrated(page: Page): Promise<void> {
  await page.waitForFunction(
    () => performance.getEntriesByType('resource').some((r) => r.name.endsWith('.wasm') && r.responseEnd > 0),
    null,
    { timeout: 120_000 },
  );
  await page.waitForLoadState('networkidle', { timeout: 120_000 });
}

/** Log in through the real form and land on My Tasks. */
export async function logIn(page: Page, email = DEMO.email, password = DEMO.password): Promise<void> {
  await page.goto('/login');
  await page.getByLabel('Email').fill(email);
  await page.getByLabel('Password').fill(password);
  await Promise.all([
    page.waitForURL(/\/my_tasks/),
    page.getByRole('button', { name: /log in/i }).click(),
  ]);
}

/** The list row of the task named `name`. */
export function taskRow(page: Page, name: string): Locator {
  return page.locator('.pl-task-row').filter({
    has: page.locator(`.pl-name-field[data-value="${name.replace(/"/g, '\\"')}"]`),
  });
}

/** "Add task", type the name, leave the field (saves it) and wait for the save. */
export async function addTask(page: Page, name: string): Promise<void> {
  const input = page.locator('input.pl-name-field__input:focus');
  // Retry until the hydrated page reacts to the click.
  await expect(async () => {
    await page.getByRole('button', { name: 'Add task', exact: true }).click();
    await expect(input).toBeVisible({ timeout: 2_000 });
  }).toPass({ timeout: 60_000 });
  // Let the new task be created before naming it.
  await page.waitForLoadState('networkidle');
  const saved = page.waitForResponse(
    (r) => r.url().includes('/api/graphql') && (r.request().postData() ?? '').includes(name),
  );
  await input.fill(name);
  await input.evaluate((el) => (el as HTMLInputElement).blur());
  await expect(taskRow(page, name)).toBeVisible();
  expect((await saved).status()).toBe(200);
  await page.waitForLoadState('networkidle');
}

/** A fresh browser context (own cookies) logged in as the demo teammate. */
export async function loggedInContext(browser: Browser, baseURL?: string): Promise<{ context: BrowserContext; page: Page }> {
  const context = await browser.newContext(baseURL ? { baseURL } : {});
  const page = await context.newPage();
  await logIn(page);
  return { context, page };
}

export async function openMyTasksList(page: Page): Promise<void> {
  await page.goto('/my_tasks/list');
  await hydrated(page);
  await expect(page.getByRole('button', { name: 'Add task', exact: true })).toBeVisible();
}
