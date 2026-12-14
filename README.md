# Planio

Planio is an open-source project-management app written in Rust: a Leptos
front end and an axum + async-graphql API on Postgres, with real-time updates
over WebSockets.

## Only what you need

The first time a workspace opens, its owner answers one question (just me, a
team, or everything) and picks which extras to turn on. The core is always
there: Home, My Tasks, Inbox, search, and projects as lists and boards. The
optional bundles are:

| Bundle | Adds |
| --- | --- |
| Timeline, calendar and dashboard | Gantt timeline, calendar and dashboard tabs |
| Files and docs | Files and Docs tabs |
| Messages, goals and portfolios | Workspace messages, goals, portfolios |
| Custom fields and saved views | Custom fields, saved views, bulk actions |
| Automation and time tracking | Repeating tasks, rules, timer and reports, Workload |
| Forms, imports and integrations | Intake forms, importers, webhooks, API tokens and MCP settings |

Owners and admins change them later in **Settings → Features**. Turning a
bundle off only hides it: data is kept, and the API and MCP server keep
working.

## Features

- My Tasks and projects as **list, board, calendar and files** views, with
  sections, drag and drop, sorting, filters and customizable columns
- **Task detail** drawer: assignee, due date and time, projects and sections,
  priority, tags, subtasks, rich-text description (ProseMirror) with
  @mentions, comments with likes and pins, attachments, collaborators,
  "Remind me" and a change history
- **Home**, **Inbox** (per-person notifications for assignments, @mentions,
  comments, likes, due dates, reminders and project updates, live, with
  archive, mutes, desktop notifications and instant or digest emails), project
  overview, workspace overview, search, favorites
- **Timeline** (Gantt with dependencies) and **Dashboard** tabs, project status
  updates, private projects, archive, trash with Undo, templates, duplication,
  CSV/JSON export and import, print views and an iCalendar feed per project
  and for My Tasks (plus My Tasks CSV export, print and "Add tasks via Email")
- **Custom fields** (text, number, currency, percent, date, single/multi select,
  people, checkbox, URL) as list columns, on board cards and in the task detail,
  with filters, sorting and grouping; **saved views** (personal or shared, project
  default); **bulk actions** on multi-selected tasks with one Undo
- **Work management**: repeating tasks (daily … yearly, "2nd Tuesday",
  until a date or N times, on completion or on schedule), project **rules**
  ("when completed, move to Done", run log, templates), **time tracking**
  (estimates, a header timer, entries, reports with CSV) and a **Workload**
  view with capacities and drag-to-reschedule
- **Command palette** (Ctrl/⌘+K), **intake forms** with public links that
  create tasks, signed **webhooks**, **importers** for Trello, Jira, Asana and
  Monday, and **project docs** with version history
- **Real time** across tabs and users over GraphQL subscriptions
- Undo for deletes, optimistic updates everywhere
- Own email/password auth (Argon2 + JWT sessions), file uploads
- **Security**: two-factor authentication (TOTP, recovery codes, remembered
  devices, required per workspace), single sign-on (Google, Microsoft, any
  OpenID Connect issuer), an audit log with CSV export, workspace and personal
  data exports, guest access expiry; see [docs/SECURITY.md](docs/SECURITY.md)
- A GraphQL API with a committed schema snapshot (`schema/planio.graphql`)
- An **MCP server** so Claude (claude.ai, Claude Desktop, Claude Code) can work
  in Planio, with personal access tokens and an OAuth 2.1 server

## Quick start

```bash
docker compose up -d
cp .env.example .env          # then set AUTH_SECRET=$(openssl rand -hex 32)
cargo install --locked cargo-leptos
rustup target add wasm32-unknown-unknown
cargo leptos watch            # http://127.0.0.1:3000
```

Load demo data with `cargo run -p planio-server --bin planio-seed`, then log in
as `demo@planio.dev` / `planio-demo-password` (local development only; set
`SEED_DEMO_PASSWORD` to change it).

GraphiQL is at `/playground`. See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md)
and, for outgoing webhooks, [docs/WEBHOOKS.md](docs/WEBHOOKS.md).

## Use Planio from Claude (MCP)

Planio serves the Model Context Protocol at `/mcp`. Create a token in
**Settings → API & MCP**, then for example:

```bash
claude mcp add --transport http planio http://127.0.0.1:3000/mcp \
  --header "Authorization: Bearer plnio_pat_…"
```

claude.ai custom connectors use OAuth instead (Planio must be reachable at a
public HTTPS URL; set `PUBLIC_URL`), and stdio clients can use the
`planio-mcp-stdio` bridge. Setup for each client, the tool list and security
notes are in [docs/MCP.md](docs/MCP.md).

## Deploy

One command on a VPS with Docker (Postgres + Planio + Caddy with automatic
HTTPS; optional MinIO and nightly backups):

```bash
cp deploy/prod.env.example .env   # PLANIO_DOMAIN, POSTGRES_PASSWORD, AUTH_SECRET
docker compose -f docker-compose.prod.yml up -d --build
```

Or `fly deploy` with the included `fly.toml`. Several instances can share one
database (live updates, sessions, rate limits and background jobs go through
Postgres). Health checks (`/healthz`, `/readyz`), Prometheus `/metrics`, JSON
logs, Sentry, backups and restore: see [docs/DEPLOY.md](docs/DEPLOY.md).

## Tests

```bash
PLANIO_TEST_DATABASE_URL=postgres://planio:planio@localhost:5433/ \
  cargo test -p planio-core -p planio-api -p planio-mcp -p planio-server
cargo test -p planio-app --features ssr
```

The API tests create and drop their own databases. A snapshot test compares the
live GraphQL schema with `schema/planio.graphql`; after an intentional API change
run it with `UPDATE_SCHEMA=1` and commit the new snapshot.

Browser tests (Playwright) run against a seeded server:

```bash
cargo leptos build --release && target/release/planio-server seed
LEPTOS_SITE_ADDR=127.0.0.1:3502 target/release/planio-server &
cd e2e && npm ci && npx playwright install chromium
PLANIO_URL=http://127.0.0.1:3502 npx playwright test
```

Set `PLANIO_URL_2` to a second server on the same database to run the
live-update test across instances.

## License

MIT — see [LICENSE](LICENSE).
