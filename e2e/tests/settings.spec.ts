import { expect, test, type Page } from '@playwright/test';
import { hydrated, logIn } from './helpers';

/** Pick a theme (retrying until the hydrated page reacts) and wait until it is saved. */
async function pickTheme(page: Page, label: RegExp, theme: string): Promise<void> {
  const saved = page.waitForResponse(
    (r) => r.url().includes('/api/graphql') && (r.request().postData() ?? '').includes('updateMyPreferences'),
    { timeout: 60_000 },
  );
  await expect(async () => {
    await page.getByRole('radiogroup', { name: 'Theme' }).getByRole('radio', { name: label }).click();
    await expect(page.locator('html')).toHaveAttribute('data-theme', theme, { timeout: 2_000 });
  }).toPass({ timeout: 60_000 });
  expect((await saved).status()).toBe(200);
}

test('the theme setting applies at once and survives a reload', async ({ page }) => {
  await logIn(page);
  await page.goto('/settings/appearance');
  await hydrated(page);
  await pickTheme(page, /Dark/, 'dark');
  await expect(page.locator('html')).toHaveAttribute('data-theme', 'dark');

  // Server-rendered with the saved preference (no flash of the light theme).
  await page.reload();
  await expect(page.locator('html')).toHaveAttribute('data-theme', 'dark');
  await hydrated(page);
  await expect(
    page.getByRole('radiogroup', { name: 'Theme' }).getByRole('radio', { name: /Dark/ }),
  ).toHaveAttribute('aria-checked', 'true');

  // Back to light for the other tests.
  await pickTheme(page, /Light/, 'light');
  await expect(page.locator('html')).toHaveAttribute('data-theme', 'light');
  await page.reload();
  await expect(page.locator('html')).toHaveAttribute('data-theme', 'light');
});
