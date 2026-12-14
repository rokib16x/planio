# Planio end-to-end tests

Playwright tests of the critical flows against a running, seeded server:
sign up, log in / out, create a task, comment on it and complete it, live
updates across two sessions (optionally two server instances), and the theme
setting.

```bash
cargo leptos build --release
DATABASE_URL=… target/release/planio-server seed
DATABASE_URL=… AUTH_SECRET=… LEPTOS_SITE_ADDR=127.0.0.1:3502 target/release/planio-server &
npm ci && npx playwright install chromium
PLANIO_URL=http://127.0.0.1:3502 npx playwright test
```

- `PLANIO_URL_2`: a second instance on the same database; the live-update test
  then edits on one instance and watches the other.
- `PLAYWRIGHT_CHROMIUM_PATH`: use an already installed Chromium / headless shell.
- The tests share the demo workspace and run one at a time; they create their
  own uniquely named tasks and accounts.

CI runs them in the `e2e` job (`.github/workflows/ci.yml`).
