import { expect, test } from '@playwright/test';
import { DEMO, logIn, unique } from './helpers';

test('sign up creates an account with its own workspace', async ({ page }) => {
  const email = `${unique('e2e').replace(/\s+/g, '-')}@example.com`;
  await page.goto('/signup');
  await page.getByLabel('Name').fill('E2E Tester');
  await page.getByLabel('Email').fill(email);
  await page.getByLabel('Password').fill('a-long-e2e-password');
  await Promise.all([
    page.waitForURL(/\/my_tasks/),
    page.getByRole('button', { name: /sign up|create account/i }).click(),
  ]);
  await expect(page.getByRole('button', { name: 'Add task', exact: true })).toBeVisible();
});

test('log in with the demo account, log out, and wrong passwords are refused', async ({ page }) => {
  await page.goto('/login');
  await page.getByLabel('Email').fill(DEMO.email);
  await page.getByLabel('Password').fill('not-the-password');
  await page.getByRole('button', { name: /log in/i }).click();
  await expect(page.getByText(/incorrect email or password/i)).toBeVisible();

  await logIn(page);
  await expect(page).toHaveURL(/\/my_tasks/);
  // Signed-in pages carry the security headers.
  const res = await page.request.get('/my_tasks/list');
  expect(res.headers()['content-security-policy']).toContain("frame-ancestors 'none'");
  expect(res.headers()['x-request-id']).toBeTruthy();

  // Log out (the API the account menu uses) and the app sends us to /login.
  const out = await page.request.post('/api/auth/logout');
  expect(out.status()).toBe(204);
  // Leave the app first: once it sees the session end it heads to /login on
  // its own, which would abort the navigation below.
  await page.goto('about:blank');
  await page.goto('/my_tasks/list');
  await expect(page).toHaveURL(/\/login/);
});
