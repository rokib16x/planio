import { defineConfig, devices } from '@playwright/test';

// The server under test: a seeded Planio (`planio-server seed`), e.g.
// PLANIO_URL=http://127.0.0.1:3502. PLANIO_URL_2 optionally points at a second
// instance on the same database (the live-update test then crosses instances).
const baseURL = process.env.PLANIO_URL ?? 'http://127.0.0.1:3502';

export default defineConfig({
  testDir: './tests',
  // The tests share the demo workspace; run them one at a time.
  workers: 1,
  fullyParallel: false,
  retries: process.env.CI ? 1 : 0,
  timeout: 90_000,
  expect: { timeout: 20_000 },
  reporter: process.env.CI ? [['list'], ['html', { open: 'never' }]] : 'list',
  use: {
    baseURL,
    trace: 'retain-on-failure',
    screenshot: 'only-on-failure',
    navigationTimeout: 60_000,
    actionTimeout: 20_000,
    // A local headless shell can be used instead of a downloaded browser.
    launchOptions: process.env.PLAYWRIGHT_CHROMIUM_PATH
      ? { executablePath: process.env.PLAYWRIGHT_CHROMIUM_PATH }
      : {},
  },
  projects: [{ name: 'chromium', use: { ...devices['Desktop Chrome'] } }],
});
