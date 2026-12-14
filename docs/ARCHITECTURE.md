# Planio architecture

Planio is an all-Rust project-management app: a Leptos front end and an axum +
async-graphql API on Postgres, with real-time updates over WebSockets.

```
crates/
  core/      planio-core     models (all 49 tables), Postgres access, auth, event bus, onboarding, seed
  api/       planio-api      async-graphql schema (queries, mutations, subscriptions)
  app/       planio-app      Leptos app: design system, layout, pages (SSR + hydrate)
  frontend/  planio-frontend wasm entry that hydrates planio-app
  server/    planio-server   axum: Leptos SSR, /api/graphql, /api/subscription, /api/auth/*
  mcp/       planio-mcp      MCP server (/mcp, rmcp), OAuth 2.1 server (/oauth/*), stdio bridge
migrations/  sqlx migrations (applied on start; never edit an applied one)
schema/      GraphQL source of truth: entity SDL, edge metadata, full-schema snapshot
scripts/     generators (migrations → Rust models, schema/ → GraphQL code)
style/       global CSS (design tokens + component styles)
public/      static assets (icons, images, vendored ProseMirror bundle in vendor/prosemirror)
```

## Running

```bash
docker compose up -d                # Postgres 18 on :5433
cp .env.example .env                # set AUTH_SECRET (openssl rand -hex 32)
cargo leptos watch                  # http://127.0.0.1:3000, GraphiQL at /playground
cargo run -p planio-server --bin planio-seed   # demo data
```

Always build the server and the wasm bundle together with `cargo leptos build`
(or `watch`): a server built alone with plain `cargo build` can render HTML that
doesn't match the wasm and fail to hydrate. (`.cargo/config.toml` sets
`LEPTOS_OUTPUT_NAME` so tools like rust-analyzer and `cargo test` still agree
on the bundle name.)

Use the rustup toolchain (it has the `wasm32-unknown-unknown` target):
`export PATH="$HOME/.rustup/toolchains/stable-aarch64-apple-darwin/bin:$HOME/.cargo/bin:$PATH"`.

## Library versions (latest stable as of 2026-11)

leptos 0.8.23 · leptos_router 0.8.17 · axum 0.8.9 · async-graphql 7.2.1 · sqlx 0.9.1 ·
jsonwebtoken 12 · argon2 0.6. Notable API changes vs. older docs:
- **sqlx 0.9**: dynamic SQL strings must be wrapped: `sqlx::query(sqlx::AssertSqlSafe(sql))`.
  `QueryBuilder<Postgres>` has no lifetime parameter.
- **jsonwebtoken 12**: `EncodingKey::from_secret` returns `Result`.
- **Rust 2024**: `impl Trait` returns capture all lifetimes; use `+ use<..>` on
  stream-returning functions (see `api/src/subscription.rs`).

## Data model

- IDs are prefixed ULIDs: a 3-character entity prefix plus a ULID (`0BA…` task, `0AC…` teammate…).
  `planio_core::id::Prefixed` gives `T::PREFIX`, `T::TABLE`, `T::new_id()`.
- `planio_core::models::*` are plain row structs (generated, serde camelCase so they
  serialize like the GraphQL types). They compile to wasm too; `sqlx::FromRow` is
  only derived with the `server` feature.
- Timestamps are `timestamptz`; JSON (`description`) is `jsonb` (ProseMirror docs).
- `planio_core::repo::util::{find, all, by, delete}` cover simple reads.
- Never edit `models/generated.rs` or `0001_init.sql` by hand; add a new migration
  and regenerate models if the schema changes
  (`python3 -I scripts/gen_models.py migrations/*.sql > crates/core/src/models/generated.rs`;
  it applies later migrations' `ADD COLUMN`s, except the ones in its `SKIP_COLUMNS`).

## Manual order

Tasks, sections and subtasks have a shared manual order:
`position double precision` on `teammate_tasks`, `project_tasks`,
`teammate_task_sections`, `project_task_sections` and `tasks` (subtask order per
`task_parent_id`); see `migrations/0003_ordering.sql`. Lists read in
`(position, created_at, id)` order.

- New rows are appended by the `planio_append_position` insert trigger, so
  create paths don't compute positions (pass one only to place a row elsewhere).
- Moves go through `planio_core::repo::ordering` and the `move*` mutations
  (`moveTeammateTask`, `moveProjectTask`, `moveTeammateTaskSection`,
  `moveProjectTaskSection`, `moveSubtask`; input `{ id, …SectionId?, afterId?,
  beforeId?, workspaceId, requestId }`). A move writes one row (midpoint of the
  new neighbours); when a gap gets too small the list is renumbered and the
  renumbered rows are returned and broadcast too, on the list's `*Updated` topic.
- Generated to-many edges (`teammateTasks`, `projectTasks`, `subTasks`, …) are
  ordered by position; `xs` connections stay in id order (cursor pagination).
- Clients sort by `position` (`state::entities::OrderKey`), move optimistically
  and replace the guess with the rows the mutation returns.

## API conventions (crates/api)

`schema/` is the source of truth for the GraphQL API: the entity types live in
`schema/graphql/*.graphql`, the relations/enums the generator needs in
`schema/edges.json`, and `schema/planio.graphql` is a snapshot of the full live
schema that a test compares against (`UPDATE_SCHEMA=1` rewrites it after an
intentional change). Clients rely on type, field, argument and input names and
nullability, so treat snapshot diffs as API changes.

- `generated/` (from `scripts/gen_graphql.py`, do not hand-edit):
  - `objects::X(pub models::X)` — `#[Object]` newtype per entity with every field
    of `type X` in `schema/graphql`, including edges, plus extra fields listed in the
    script's `EXTRA_FIELDS` (e.g. `position`).
  - `where_inputs::XWhereInput` — filter predicates per field
    (`fieldNEQ`, `fieldIn`, `fieldContains`, `not/and/or`, `hasEdge`, `hasEdgeWith`…),
    implementing `filter::SqlFilter`.
  - `connections::{XConnection, XEdge}`; `GeneratedQuery` with `x(where:)` and
    `xs(after, first, before, last, where)` for every entity, plus `node`/`nodes`.
- `domains/<area>.rs` (hand-written): inputs, payload types, mutations,
  subscriptions and custom queries. Follow `domains/tag.rs`:
  - resolvers check auth with `ctx.viewer_id()?`;
  - reusable business logic lives in `planio_core::repo::<area>` and runs in a
    transaction (`db.begin()`);
  - a mutation that other clients must see calls
    `ctx.bus().emit(topic, workspace_id, request_id, scope, &payload)` where `topic`
    is the subscription field name; subscriptions call `subscription::subscribe`
    with `Scope::Workspace(..)` or `Scope::Key(..)`, and skip the sender's own
    `requestId`;
  - errors: `.gql()?` (`context::GqlResult`) maps to GraphQL errors with a `code`.
- Each domain module exports `XQuery`, `XMutation`, `XSubscription` as needed;
  register them in `domains/mod.rs` (nest groups of ≤ 10 in `MergedObject`).

## Auth

Email + password (Argon2id),
15-minute JWT access token, 30-day refresh session stored hashed in `sessions`
(sliding expiry, not rotated, so concurrent refreshes from SSR and the browser
can't race; revoke with `/api/auth/logout` or `/api/auth/revoke_refresh_tokens`).
`/login` and `/signup` are real `<form method="post">`s targeting
`/api/auth/{login,signup}?next=…`: before hydration (or without JS) the server
answers a form post with a 303 to `next` (same-site paths only) or back to the
form with `?error=`, so credentials never end up in a URL. Hydrated, the app
posts JSON instead. Ten failed log-ins per email in 15 minutes return 429
(counted in Postgres, so the limit holds across instances; see "Operations").
Revoking a session (log out, Settings → sessions, password change, account
deletion) takes effect immediately: its access tokens are refused at once on
every instance and its WebSockets are closed.
Page requests with an expired access token are refreshed during SSR by the
server's page middleware, which also turns Leptos `<Redirect>`s into real 302s.
Browser clients use HttpOnly cookies (`planio_access`,
`planio_refresh`); other clients send `Authorization: Bearer`. WebSocket clients
send `{ "authorization": "Bearer …" }` in `connection_init` or rely on the cookie.
Sign-up provisions a personal workspace (`planio_core::onboarding`).

API tokens (`migrations/0005_api_access.sql`, `planio_core::repo::access`):
personal access tokens (`plnio_pat_…`) and OAuth access tokens (`plnio_oat_…`)
are accepted as `Authorization: Bearer` on `/api/graphql`, `/api/subscription`,
`/api/files` and `/mcp`. Such requests also carry a `TokenIdentity` in the
GraphQL data; the `ScopeGuard` extension refuses mutations for tokens without
the `write` scope, and only browser sessions may manage tokens. See
[MCP.md](MCP.md) for the MCP server and the OAuth endpoints.

## Files

Media lives in `planio_core::repo::media` (storage, detection, image processing,
access, link previews, branding, pickers); the server's `files.rs` exposes it over
HTTP and `api/src/domains/media` over GraphQL. Tables: `media_objects`,
`workspace_media`, `project_media`, `task_links`, `task_covers` (migration `0007`;
`0010` adds the `message_image` purpose).

**Storage.** `STORAGE_BACKEND=local` (default, under `UPLOAD_DIR`) or `s3`
(any S3-compatible store through `object_store`: `S3_BUCKET`, `S3_REGION`,
`S3_ENDPOINT`, `S3_ACCESS_KEY_ID`, `S3_SECRET_ACCESS_KEY`, `S3_SESSION_TOKEN`,
`S3_FORCE_PATH_STYLE`, `S3_ALLOW_HTTP`, `S3_PREFIX`; unset values fall back to the
`AWS_*` variables). Keys are generated (`<ulid>.<ext>`, thumbnails
`thumbs/<ulid>-<size>.<ext>`), never taken from clients. Every stored object gets a
`media_objects` row with its purpose and owning workspace. The server installs one
`Media` at startup (`media::install`); resolvers use `media::global()`.

**Uploads.**
- `POST /api/files` (multipart: `file`, `taskId`, `taskFeedId`, optional
  `projectId` and `requestId`, signed in): a task attachment. Accepted: PNG, JPEG,
  GIF, WebP, PDF and UTF-8 text up to `UPLOAD_MAX_BYTES` (10 MiB); the type is
  detected from the bytes; SVG/HTML are refused. Creates an attached `task_files`
  row (same JSON as before) and publishes `taskFileCreated` like `createTaskFile`,
  skipping the uploader's `requestId`.
- `POST /api/media/images` (multipart: `file`,
  `purpose=avatar|workspace_icon|project_cover|message_image`,
  `workspaceId` / `projectId`, optional crop `cropX`, `cropY`, `cropWidth`,
  `cropHeight` in image pixels) → `{ src, key, width, height }`, up to
  `IMAGE_UPLOAD_MAX_BYTES` (5 MiB). Avatars and icons are cropped square and
  scaled to 512 px, covers and message images to 2048 px. Then `setWorkspaceIcon` /
  `setProjectCover` (or `updateMe { image }` for avatars) stores the `src`;
  a message image's `src` goes into the message body as an inline `image` node.

**Images** (`image` 0.25) are decoded with limits (`IMAGE_MAX_PIXELS`, default
40 MP; `IMAGE_MAX_DIMENSION`, 12000 px) so bombs and malformed files are refused,
auto-oriented from EXIF and re-encoded, which strips EXIF/GPS/XMP. Thumbnails for
`IMAGE_THUMBNAIL_SIZES` (64/256/1024) smaller than the image are stored as WebP
(or JPEG when smaller for opaque images). Animated GIF/WebP keep their bytes
(WebP minus EXIF/XMP chunks) and are thumbnailed from the first frame. The original
(sanitized) is what downloads return.

**Downloads.** `GET /uploads/{key}[?w=<size>][&download=1]` only for signed-in
teammates (an expired access token is refreshed from the refresh cookie): avatars
for anyone signed in, everything else for members of the owning workspace (files
from before `media_objects` through their `task_files` row's task). `?w=` serves
the smallest thumbnail at least that large. Responses are `private, max-age=3600`
with an ETag, `nosniff`, a restrictive CSP, `Content-Disposition: attachment` for
non-images (and with `download=1`). With S3 the bytes are streamed through the
server, or with `S3_PRESIGNED_DOWNLOAD_SECS > 0` the authorized request is
redirected to a presigned URL valid that long.

**Deletes.** `deleteTaskFile` removes a file and `undeleteTaskFile` (its Undo) puts
the same row back with its id and timestamps; both publish `taskFileDeleted` /
`taskFileCreated`. Only workspace members may call them, and only the uploader
(author of the story the file is attached to), the task's assignee or the task's
creator. A trigger records every deleted `task_files` row in `deleted_task_files`
(migration `0004`); undelete only restores a file recorded there. The bytes stay for
a day so Undo works: `files::sweep_deleted` then removes them with their thumbnails
and `media_objects` row (unless another row still uses them). The same hourly sweep
removes link attachments deleted more than a day ago.

**Link attachments** (`task_links`): `createTaskLink` takes any http(s) URL; the
server fetches its title, description, site name, OpenGraph image and favicon
through `media::ssrf` (resolves names itself and refuses private, loopback,
link-local/metadata, CGNAT and other reserved IPv4/IPv6 addresses on every hop;
ports 80, 443 or ≥ 1024; ≤ 5 redirects, 8 s, 1 MiB of HTML / 5 MiB per image) and
stores the images re-encoded as workspace media. `linkPreview` previews without
storing. `taskLinks`, `workspaceTaskLinks`, `deleteTaskLink` / `undeleteTaskLink`,
and `taskLinkCreated` / `taskLinkDeleted` keep clients in sync.

**Cloud pickers.** "Attach a file" offers Dropbox (`DROPBOX_APP_KEY`), Google Drive
(`GOOGLE_PICKER_CLIENT_ID` + `GOOGLE_PICKER_API_KEY`, optional
`GOOGLE_PICKER_APP_ID`), Box (`BOX_CLIENT_ID` + `BOX_CLIENT_SECRET`; OAuth redirect
URI `<origin>/api/media/oauth/box`) and OneDrive/SharePoint (`ONEDRIVE_CLIENT_ID`,
optional `ONEDRIVE_ENDPOINT_HINT`; redirect URI `<origin>/api/media/pickers/onedrive`).
Picked files become link attachments (shareable link, name, thumbnail).
`attachmentProviders` says which are configured; unconfigured ones are disabled
with a tooltip. `mediaLimits` reports the upload limits.

**Message images** (`media::messages`): images pasted or dropped into a
workspace message (new thread, reply or edit) are uploaded with
`purpose=message_image` and the workspace id before the message is posted;
any member may upload them (guests too, they reply) and only members of the
workspace may download them. Images no message of the workspace refers to
(never posted, edited out, or their message deleted) are removed by the hourly
sweep after a day.

**Roles.** Attaching files and links and changing project/board covers need a
workspace Member (guests are read-mostly); the workspace icon needs an Admin.
Account deletion removes the teammate's uploaded avatars and the message
images they uploaded that no message uses, and clears their authorship on the
other media rows (images in messages that stay are kept).

**Tasks without a project.** Tasks that are only in My Tasks take attachments too:
their `task_files.project_id` is empty (migration `0007` drops that foreign key).

**Branding.** `workspaceMedia` returns the workspace icon, project covers and board
card covers (`setTaskCover`, an image attachment or link preview of the task);
changes publish `workspaceMediaUpdated`. The UI falls back to the color/icon.

**Front end.** `features::media` (`ImageUpload`, upload tray with per-file
progress and cancel, drop targets, link cards, pickers), drops on the task detail,
list rows and board cards and pastes in the task detail attach files; images pasted
or dropped into an editor inside the task detail are uploaded as attachments and
inserted as inline `image` nodes (same-origin `src` only), and in workspace messages
as message images (`editor::InlineImages::{Task, Workspace}`).

## Front end conventions (crates/app)

- Leptos 0.8 SSR + hydration. Data goes through `api::gql::<T>(DOCUMENT, vars)`;
  during SSR it executes in-process, in the browser it POSTs to `/api/graphql`.
  Each feature keeps its documents in its own `graphql.rs`.
- Live updates: GraphQL subscriptions over `/api/subscription` (graphql-transport-ws)
  with a per-tab `request_id` so a tab ignores its own echoes.
- Global client state lives in Leptos stores/signals
  provided via context, keyed by entity id; mutations update state optimistically
  and roll back on error.
- Styling is plain CSS in `style/` with design tokens as CSS custom properties
  (colors, spacing, radii, font sizes, shadows). Components use
  BEM-ish class names (`.pl-button`, `.pl-button--primary`).
- Icons: inline SVG components (`components/ui/icon_data.rs`).
- Rich text: a vendored ProseMirror bundle (`public/vendor/prosemirror/prosemirror.js`
  plus the adapter `planio-editor.js`; rebuild instructions in that folder's README)
  wrapped in a Leptos component; documents are stored as ProseMirror JSON.
- Folder layout: `components/ui` (primitives),
  `components/layout` (shell), `features/<area>` (task, project, workspace, inbox…),
  `pages/` (routes).

Routes: `/` (home), `/inbox`, `/my_tasks/{list,board,calendar,files}`,
`/projects/:id/{overview,list,board,timeline,calendar,dashboard,files}`,
`/archived_projects`, `/workload`, `/print/projects/:id`, `/print/tasks/:id`,
`/print/my_tasks?workspace=:id`, `/workspaces/:id/overview`,
task detail as `…/task/:taskId` (drawer/modal over the current view),
`…/task/:taskId/feed/:feedId`, `/settings/:tab` (profile, account, appearance,
notifications, shortcuts, workspace, api), plus `/login` and `/signup`.

## Planning and project privacy

Migration `0008_planning.sql` adds task start dates and kinds (task,
milestone, approval), task dependencies, project privacy (`is_private`),
archive (`archived_at`), the trash (`deleted_at`), templates, a default view,
status updates, briefs, links and per-teammate calendar feeds.

- **Visibility** lives in SQL: `planio_project_hidden/visible(project, viewer)`
  (trashed, or private and the viewer is not in `project_teammates`) and
  `planio_task_visible(task, viewer)` (the first task up the parent chain that
  is placed in projects must be in a visible one; a trashed task keeps its
  projects' privacy; assignee, creator and collaborators always see the task).
- `scripts/gen_graphql.py` (`VISIBILITY`) adds these checks to every generated
  read: `x(where:)`, `xs(...)`, `node(s)` and every edge (the DataLoader keys
  carry the viewer, see `EntityRow::push_visible`). Hand-written reads use the
  same functions (mentions/search, Inbox activities, planning views);
  `planio_core::repo::planning::{ensure_project_writable, ensure_task_writable}`
  guard writes (also inside `ensure_task_access`). Hidden rows answer
  `NOT_FOUND`; writes to archived projects answer `FORBIDDEN`.
- Generated filters: `hasX` / `hasXWith` predicates of the where-inputs run an
  `EXISTS` subquery over the related table; for project-scoped tables the
  generator adds the same visibility check inside it (`visible_in_sub`, the
  viewer is passed to `SqlFilter::push_sql`), so a filter can't reveal that a
  hidden project or task exists or is related to a visible row.
- Subscriptions: `api::visibility::VisibilityFilter` (a schema extension) drops
  a subscription response whose root object, or its `projectId`/`taskId`, is
  hidden from the connection's viewer (session data). `projectAccessChanged`
  tells clients to re-read a project whose visibility changed; `projectChanged`
  is a per-project "something changed" signal for server-computed views.
- The trash is purged after 30 days by the server (hourly,
  `planio_core::repo::planning::projects::purge_deleted`). Calendar feeds are
  served at `GET /ical/<token>.ics` (`crates/server/src/planning.rs`): a
  project's (`project_calendar_feeds`) or a teammate's My Tasks in a workspace
  (`my_tasks_calendar_feeds`, migration `0010`: tasks assigned to them with a
  due date that they may see; off when they leave the workspace).
- My Tasks actions (`repo::planning::my_tasks`, API `domains/planning/my_tasks`,
  the `/my_tasks` title menu): `myTasksCalendarFeed`,
  `regenerateMyTasksCalendarFeed`, `revokeMyTasksCalendarFeed`,
  `exportMyTasks(format: CSV|JSON)` (the project export's columns plus
  `Projects`, listing only projects the viewer may see; JSON drives
  `/print/my_tasks`) and `importMyTasksCsv` (tasks assigned to the viewer in
  their My Tasks; "Add tasks via Email" posts the pasted email as one row).

## Preferences and settings

- Storage: `teammate_preferences` (migration `0006`): one JSON document per
  teammate plus `schema_version`; missing keys take their defaults
  (`planio_core::models::Preferences`), so new preferences need no migration.
  `sessions.last_used_at` is bumped on every refresh.
- API (`domains/preferences`): `myPreferences`, `updateMyPreferences` (partial;
  broadcast on `myPreferencesUpdated(requestId:)` to the viewer's other tabs),
  `mySessions`, `revokeMySession`, `revokeMyOtherSessions`, `changeMyPassword`
  (signs out the other sessions), `myAccountDeletionBlockers`,
  `deleteMyAccount` (refused while the viewer is the only owner of a workspace
  with other members; otherwise personal data is removed and the teammate row
  anonymized). The server passes the JWT's session id as `ViewerSession`.
- App (`features/settings`): `PreferencesState` is provided at the app root and
  applied as `data-theme` / `data-accent` / `data-density` / `data-motion` and
  the root font size on `<html>`. A `planio_prefs` cookie mirrors the parts the
  server needs before data loads, so SSR renders the theme, density and landing
  redirect without a flash. Colors are `light-dark()` tokens in `style/main.css`
  (section 1b), resolved by `color-scheme`. Date labels and pickers format
  through `components::ui::dates::DatePrefs` (week start, date format, clock).

## Collaboration and administration

`planio_core::repo::collab` (migration `0009_collab.sql`), API group
`domains/collab`, UI `features/collab`:

- **Roles** (`workspace_teammates.role` = Owner / Admin / Member / Guest; `is_owner`
  mirrors Owner): enforced server-side by `collab::roles` (matrix in its docs).
  Admins invite, change roles and remove non-owners; only owners touch owners and
  delete / restore the workspace; guests can read, reply, like and comment but not
  create portfolios, goals or message threads. The last owner can't leave or be demoted.
- **Invites**: `createWorkspaceInvite` returns a one-time token (only its SHA-256 is
  stored, 7-day expiry); the link is `/invite/:token` (public preview, then sign in
  or sign up and join through `onboarding::join_workspace`). Email is optional:
  set `SMTP_HOST` (+ `SMTP_PORT`, `SMTP_TLS`, `SMTP_USERNAME`, `SMTP_PASSWORD`,
  `SMTP_FROM`) and `PUBLIC_URL`.
- **Delete workspace** is soft: memberships move to `workspace_deletions` (so it
  disappears for everyone) and an owner can restore it for 30 days. After that
  the `workspace_purge` job deletes it for good with everything that belongs to
  it, including stored media (`repo::ops::purge`, see "Operations").
- Pages: `/portfolios[/:id]`, `/goals[/:id]`, `/search[?saved=|?q=]` (+ `/search/task/:id`),
  `/admin`, `/invite/:token`, workspace tabs `/workspaces/:id/{messages,calendar}`.
- Live topics: `workspaceMembersChanged`, `myMembershipChanged`, `portfolioChanged`,
  `goalChanged`, `savedSearchChanged`, `workspaceMessageChanged`.
- **Privacy of computed numbers.** Goal and portfolio progress, status and
  project / task lists are computed per viewer from what they may see: linked
  projects and tasks hidden from them (private projects they're not in, the
  trash) are left out of the lists *and* of the averages and counts, as if they
  weren't linked (a goal driven only by hidden items shows 0 %). So two
  teammates can see different progress for the same goal; nothing about a
  hidden item can be derived from the numbers. `goalChanged` and
  `portfolioChanged` re-read the goal / portfolio for each subscriber instead of
  sending the editor's view.
- **Add to Portfolio** (project menu, `features::collab::portfolio_picker`): the
  workspace's portfolios with the ones containing the project marked, add /
  remove per portfolio and "New portfolio…" (`createPortfolio` with the
  project); only portfolios the viewer may edit can be changed.

## Work management: repeating tasks, rules, time tracking, workload

Migration `0014_automation.sql`, logic `planio_core::repo::automation`
(`recurrence`, `rules`, `engine`, `time`, `workload`, `worker`, `tz`,
`extensions`), shared value types and date math in
`planio_core::models::automation` (they compile to wasm, so the app uses
the same `RepeatRule`, `Trigger`, `Condition`, `Action`), API group
`domains/automation`, UI `features/automation`, MCP tools
`crates/mcp/src/tools/automation.rs`.

- **Time zones.** `Preferences.timeZone` (IANA name) is saved from the
  browser on first load (`Intl.DateTimeFormat`); `updateMyPreferences`
  checks it against `pg_timezone_names`. Server-side date math converts
  through Postgres (`repo::automation::tz`: `AT TIME ZONE`), so there is no
  tz database in the binary and DST is handled by Postgres.
- **Repeating tasks** (`task_recurrences`, one row per series, attached to the
  newest occurrence). `RepeatRule { frequency DAILY|WEEKLY|MONTHLY|YEARLY,
  interval, weekdays, monthly: DAY_OF_MONTH{day} | NTH_WEEKDAY{nth 1-4|-1,
  weekday}, month }` plus `untilDate` / `maxCount`; `anchor_date` fixes the
  phase of "every N". Month ends clamp (31 → Feb 28/29, no drift). The next
  occurrence copies name, description, assignee (same My Tasks section),
  project placements right after the original, tags, collaborators, subtasks
  (optional, reopened) and `extensions::copy_task_extras` (the estimate; custom
  fields go there), and moves start/due dates by whole local days keeping the
  local time of day. Modes: `ON_COMPLETE` (a trigger on `tasks` queues a
  `RECUR` event when it is completed) and `SCHEDULE` (created at 00:00 of the
  current occurrence's due day by the minute scan). Exactly once: the series
  row is locked and must still point at the source task, and
  `task_recurrence_occurrences.source_task_id` is unique; schedulers claim rows
  with `FOR UPDATE SKIP LOCKED`. API: `taskRepeat`, `repeatingTaskIds`,
  `repeatPreview`, `setTaskRepeat`, `clearTaskRepeat`, `taskRepeatChanged`.
- **Rules** (`automation_rules`, per project): trigger (`TASK_ADDED`,
  `MOVED_TO_SECTION`, `COMPLETED`, `UNCOMPLETED`, `ASSIGNEE_CHANGED`,
  `DUE_SOON{hours}`, `OVERDUE`, `TAG_ADDED`, `PRIORITY_CHANGED`,
  `COMMENT_ADDED`, optionally narrowed to a section / person / tag /
  priority), conditions (`SECTION_IS`, `ASSIGNEE_IS`, `HAS_TAG`, `PRIORITY_IS`,
  `DUE_DATE_SET/UNSET`, `CUSTOM_FIELD` via `extensions`) and actions
  (`MOVE_TO_SECTION`, `MARK_COMPLETE/INCOMPLETE`, `ASSIGN`, `UNASSIGN`,
  `SET_DUE_DATE{days}`, `SET_PRIORITY`, `ADD_TAG`, `REMOVE_TAG`,
  `ADD_COLLABORATOR`, `ADD_COMMENT`, `CREATE_SUBTASKS`, `ADD_TO_PROJECT`), stored
  as JSON and exchanged as the `Any` scalar.
  - *Execution.* Triggers on `tasks`, `project_tasks`, `task_tags` and
    `task_feeds` write `automation_events` (only for projects with enabled
    rules) and `NOTIFY planio_automation`, so every write path is seen (GraphQL,
    MCP, imports, bulk actions, other rules). `worker::spawn` (started by the
    server) listens and drains the queue (`engine::process_pending`: one event
    per transaction, `FOR UPDATE SKIP LOCKED`, each rule in a savepoint so a
    failing rule logs an error and doesn't block the others), and every minute
    runs scheduled occurrences and the due-date triggers (`engine::scan_due`,
    once per rule, task and due date through `automation_due_fired`) under a
    session advisory lock. Several server instances are safe.
  - *Loops.* Actions run with `planio.automation_rule` / `planio.automation_depth`
    set; the triggers copy them onto the events they cause. A rule ignores
    events it caused itself, and chains stop at `engine::MAX_DEPTH` (5) with a
    `SKIPPED` run.
  - *Privacy.* Actions run as the system with the rule author's access: the
    rule fails (logged) if the author can no longer see the project; people a
    rule assigns or adds must be members who can see the project; "add to
    another project" needs a live project of the workspace the author may see.
    Ids are checked on save and again when running. Editing a rule makes the
    editor its author. Reading rules needs project access; changing them a
    Member (not Guest) who may change the project.
  - *Attribution and log.* Changes go out on the usual task topics under the
    request id `automation`; `automation_rule_runs` keeps the newest 50 runs per
    rule (status, trigger, changes, errors, depth) and `automationRuleRan`
    streams them. Comments posted by rules are authored by the rule's author and
    recorded in `automation_feed_attributions` (`ruleCommentAttributions`; the
    feed shows "Rule: <name>"); `taskRuleActivity` lists what rules did to a
    task. In the rule's transaction `planio.actor` is the rule's author (the
    notification and task-history triggers of `0011_notifications.sql` attribute
    the change to them; `planio.automation_rule_name` has the rule's name), and
    each successful run adds an `automation_rule` entry to the task history
    (`repo::notify::history::record`, `{rule, ruleId, changes}`). New
    occurrences get a `recurrence` entry and estimate changes an `estimate`
    entry. The due-date rule triggers keep their own scan (per-rule windows,
    deduplicated per rule / task / due date, and broadcasts on the bus), next
    to the notification due-soon alerts (`domains/notify/jobs.rs`), which are
    per-recipient notifications.
  - API: `automationRules`, `automationRuleRuns`, `automationRuleTemplates`,
    `createAutomationRule`, `updateAutomationRule`, `setAutomationRuleEnabled`,
    `deleteAutomationRule`, `createAutomationRuleFromTemplate` (missing sections
    such as "Done" are created), `automationRulesChanged`, `automationRuleRan`.
- **Time tracking** (`task_time_estimates`, `time_entries`): estimates, manual
  entries and timers (a running entry; a unique partial index keeps one per
  teammate, starting one stops the other under an advisory lock). Totals count
  stopped entries; clients add the running timer's elapsed time. Privacy
  follows the task; people edit and delete only their own entries. API:
  `taskTimeEntries`, `taskTimeTotals`, `workspaceTimeTotals` (list column),
  `myRunningTimer`, `myTimeTotals`, `projectTimeReport` (person × week),
  `projectTimeReportCsv`, `setTaskEstimate`, `startTimer`, `stopTimer`,
  `logTime`, `updateTimeEntry`, `deleteTimeEntry`, `timeTrackingChanged`,
  `myTimerChanged`.
- **Workload** (`workload_capacities`, default 10 tasks / week): `workload(
  workspaceId, from, to, projectIds, teammateIds)` returns people with
  capacity, the incomplete assigned tasks with local start/due days, per-day
  loads (a task counts on every day from start to due; its estimate is spread
  over them) and per-week loads with `overloaded`, computed per viewer (hidden
  tasks don't count). `rescheduleWorkloadTask` reassigns and / or moves the due
  day (start moves with it); `setWorkloadCapacity` (own, or anyone's for
  admins). There are no teams in the schema yet, so the view filters by project
  and person.
- **UI** (`features/automation`, state `AutomationState` from the shell):
  the task detail's Repeat row (presets, custom intervals, weekdays, monthly by
  date or nth weekday, ends, mode, preview), Time row (estimate, timer, log,
  entries) and rule activity; a repeat icon on list rows and board cards; the
  list's Time column (tracked / estimate; toggle in Customize); the header
  timer; My Tasks totals; "Customize → Rules / Time report / Workload" in the
  project header; `/workload` (sidebar) with a day / week grid, overload
  highlighting, capacity editing and drag and drop between people and days.
- **Extension points** (`repo::automation::extensions`): `copy_task_extras`
  (custom field values of a repeating task) and `custom_field_condition`
  (rule conditions on custom fields); notifications can listen for
  `automationRuleRan` and the task topics published with request id
  `automation`, and the due-date scan can be shared with reminders.
## Integrations and productivity

`planio_core::repo::integrations` (migration `0015_integrations.sql`), API
group `domains/integrations`, UI `features/integrations`, server routes and
jobs in `crates/server/src/integrations.rs`, MCP tools in
`crates/mcp/src/tools/integrations.rs`. New tables have hand-written row
structs in the repo modules (ids with `0I?` prefixes).

- **Command palette** (`palette`): Ctrl/⌘+K (an `Action::Palette` in
  `features::settings::shortcuts`, which clicks the header's ⌘K button) or
  the header button. Empty query: recent items (`paletteRecent`, stored in
  `palette_recent_items` by `recordPaletteVisit`) and every action / page;
  typing: built-in actions and pages ranked client-side, and
  `paletteSearch` (tasks, projects, people, portfolios, goals, the viewer's
  saved searches, docs). Matching is shared (`planio_core::fuzzy`, compiled for
  wasm too): SQL pre-filters with a subsequence `LIKE`, Rust ranks.
  Privacy is the usual SQL: tasks pass `planio_task_visible` and must be in a
  visible project or the viewer's own My Tasks, projects and project docs pass
  `planio_project_visible`; recent items are re-checked when read. Other
  areas add actions with `PaletteState::register` (extension point, e.g.
  "Start timer").
- **Intake forms** (`forms`): per project; fields (short / long text,
  number, date, single / multi choice, file, email) map to the task's name,
  description, due date, assignee (member by email or name), section (by
  name), tags (existing, by name), or `custom:<fieldId>` through
  `forms::set_custom_field_hook` (the custom-fields area registers its
  `set_field_value` there; without it the answer goes to the description).
  Public link `/forms/:id` (no login; "members only" needs a signed-in
  member), thanks page `/forms/:id/thanks`. The page is a plain multipart
  `<form>` posting to `POST /api/forms/{id}/submit` (works without JS; files
  `file_<fieldId>`, values `f_<fieldId>`), or `submitIntakeForm` over GraphQL
  (no files). Spam: honeypot (`website`, dropped silently), 5 submissions per
  client address per form in 10 minutes (only a SHA-256 of the address is
  stored; `TRUST_PROXY=1` takes `X-Forwarded-For`), 200 per form and hour,
  optional hCaptcha / Turnstile (`FORMS_CAPTCHA_PROVIDER=hcaptcha|turnstile`,
  `FORMS_CAPTCHA_SITE_KEY`, `FORMS_CAPTCHA_SECRET`). Submissions create the
  task as the form's creator (or the signed-in member), store files through
  the media layer as attachments of the task's first story, record
  `intake_form_submissions`, and broadcast the task on the usual topics plus
  `intakeFormSubmitted` (payload `FormSubmitted` with a `notify` list: form
  creator, default assignee, project owners); each of them also gets an
  Inbox entry through `planio_notify` (kind `task_added`, data
  `source: "form"`), on top of the notification triggers' usual entries.
  Forms close while disabled or when the project is archived / trashed.
- **Webhooks** (`webhooks`, see [WEBHOOKS.md](WEBHOOKS.md)): workspace admins;
  events captured from the bus (`spawn_worker`), deduplicated per webhook with
  a deterministic key (several instances enqueue once), delivered by a worker
  that claims rows with `FOR UPDATE SKIP LOCKED`, signed with HMAC-SHA256
  (`X-Planio-Signature: t=…,v1=…`), retried with exponential backoff, logged,
  auto-disabled after 20 failures in a row, targets checked by the media
  layer's SSRF guard (`ssrf::guarded_client`; https in production;
  `WEBHOOK_ALLOW_PRIVATE_TARGETS=1` for local development). **Privacy rule**:
  a webhook only receives events about tasks / projects its creator may see,
  and nothing while the creator isn't an admin. Settings → Webhooks.
- **Importers** (`importers`): Trello / Jira / Asana / Monday CSV presets, a
  generic CSV (the project export's columns) and Trello JSON (lists →
  sections, cards → tasks, checklists → subtasks, labels → tags,
  `commentCard` actions → comments). `previewImport` is the dry run (column
  mapping, sample rows, what would be created, unmatched assignees);
  `startImport` stores the file in `import_jobs` and runs it in the background
  in batches of 100 per transaction, with progress on `importJobUpdated`.
  Re-runs are idempotent: imported rows are recorded in `import_items` under
  `(project, source, external key)` and skipped; re-importing the same file
  answers `CONFLICT` unless `force`. Jobs whose runner was lost are picked up
  by a sweeper (atomic `queued → running` claim). UI: `/import`. Builds on the
  planning area's CSV parser (`planning::text::parse_csv`).
- **Docs** (`docs`): rich-text pages per project (the project's "Docs" tab,
  listed in the overview's key resources) and per workspace (`/docs`), a page
  tree (`parent_id`, `position`), the shared ProseMirror editor (mentions;
  inline images are workspace message images, which the media sweep keeps
  while a doc or doc version refers to them). Access: project docs follow
  `planio_project_visible`; guests read, members write (not in archived
  projects). Every save bumps `version`; a save based on an older version
  answers `CONFLICT` (the UI offers reload / overwrite — last writer wins with
  a warning). Snapshots in `doc_versions` (when someone else edited last, or
  every 10 minutes, or on demand), restore keeps the current content as a
  version first. Live: `docChanged(docId:)`, `docsChanged(workspaceId:)`.
- **MCP**: `list_docs`, `read_doc`, `create_doc`, `update_doc`, `list_forms`,
  `list_form_submissions`, `list_webhook_deliveries` (see [MCP.md](MCP.md)).
- Routes: `/forms/:id`, `/forms/:id/thanks` (outside the app shell),
  `/import`, `/docs`, `/projects/:id/{docs,forms}`, `/settings/webhooks`.

## Operations

Migration `0012_ops.sql`, `planio_core::events`, `planio_core::repo::ops`,
server module `ops` (`crates/server/src/ops/`). Deployment, backups and the
configuration reference are in [DEPLOY.md](DEPLOY.md); query timings in
[PERFORMANCE.md](PERFORMANCE.md).

- **Event bus across instances.** `EventBus::connect(&db)` (the server) keeps
  the in-process `tokio::broadcast` (local subscribers get events immediately)
  and relays every published event through Postgres `NOTIFY planio_events`
  (JSON `{i: instance id, e: event}`; events over 7 900 bytes are stored in the
  unlogged `events` table and only `{i, r: id}` is notified). A listener task per
  instance (one dedicated connection, reconnecting with backoff) re-publishes
  other instances' events locally and ignores its own (no double delivery).
  `EventBus::new()` stays in-process only (tests, tools). `publish`, `emit` and
  `subscribe` are unchanged. `events` rows are pruned after an hour.
- **Session revocation.** A trigger on `sessions` notifies
  `{k: "revoked", s: session id}` on the same channel whenever a live session
  is revoked or deleted; every instance adds it to
  `auth::Revocations` (a small deny-list kept for the access-token lifetime),
  which `AuthKeys::verify_access_token` checks, so revoked access tokens fail
  at once everywhere (the revoking instance also records it synchronously,
  `auth::note_revoked`). The list is reloaded after (re)connecting. GraphQL
  WebSockets close within a second when their session is revoked.
- **Rate limits** (`repo::ops::rate_limit`): sliding windows over the unlogged
  `rate_limit_hits` table (one row per counted event, keys stored as SHA-256):
  log-in failures per email (10 / 15 min), OAuth token/revocation failures per
  client (20 / 10 min), client registrations (60 / 10 min).
- **Jobs** (`repo::ops::jobs::run_exclusive`): a Postgres advisory lock per job
  on a dedicated connection (closed afterwards, so a crash can't leak the lock)
  plus `ops_jobs.last_started_at`, so with N instances a job runs on one at a
  time and about once per interval. Use it for every periodic job. The server's
  jobs (`ops::jobs`): `media_sweep`, `project_trash_purge`, `workspace_purge`,
  `cleanup`, hourly.
- **Workspace purge** (`repo::ops::purge`): after the 30-day restore window, a
  deleted workspace is removed with everything that references it. The purge
  walks the foreign-key graph from the catalog (so new tables are covered
  without changes): seeds are the workspace and its tasks (placed in its My
  Tasks / projects / trash, plus subtasks; tasks placed in another workspace are
  kept), every row referencing a doomed row through a `NO ACTION`, `RESTRICT` or
  `CASCADE` key is doomed too, rows are deleted children first in one
  transaction, and the stored media (originals and thumbnails, plus task files
  no other row uses) are deleted through the media storage layer after commit.
  It aborts if the walk would reach `teammates` or another workspace.
- **Cleanup** (`repo::ops::cleanup`): sessions, OAuth codes/tokens and unaccepted
  invites expired or revoked for 30 days, day-old rate-limit hits, hour-old
  relayed events.
- **HTTP** (`ops::request_context`, outermost middleware): a request id
  (incoming `x-request-id` if sane, else a ULID) on a `request` span and the
  response; the CSRF Origin check; security headers; request metrics. Panics in
  handlers answer 500 (`CatchPanicLayer`). SIGTERM drains in-flight requests.
- **Security headers** (`ops::security`): CSP (`script-src 'self'
  'unsafe-inline' 'wasm-unsafe-eval'` for Leptos hydration and the wasm bundle;
  each cloud picker's SDK hosts only when that picker is configured; Google
  Fonts; `connect-src` self + this host's WebSockets; `frame-ancestors 'none'`),
  `X-Frame-Options: DENY`, `nosniff`, `Referrer-Policy:
  strict-origin-when-cross-origin`, `Permissions-Policy`, HSTS with
  `APP_ENV=production`. Responses that set their own CSP (downloads, consent
  page) keep it; GraphiQL (`/playground`) gets no CSP.
- **CSRF**: cookies are `SameSite=Lax`/`Strict`; in addition a
  POST/PUT/PATCH/DELETE carrying a Planio cookie and no `Authorization` header,
  and every `/api/auth/*` and consent POST, must have an `Origin` (or `Referer`)
  matching `Host`/`X-Forwarded-Host`, `PUBLIC_URL`, `APP_URL` or
  `ALLOWED_ORIGINS`; otherwise 403. Requests with neither header pass
  (non-browser clients).
- **Health and metrics**: `/healthz` (liveness), `/readyz` (DB within 2 s and no
  pending migration, else 503), `/readiness_check` (old probe), `/metrics`
  (Prometheus text; `METRICS_TOKEN` → bearer required): HTTP latency by route
  class/method/status, GraphQL operation timings by operation name (bounded),
  WebSocket connections, DB pool, event-bus counters, revocations, job runs and
  last successes.
- **Logs and errors**: `LOG_FORMAT=json` for JSON lines with the span list
  (`request_id` on every line of a request); `SENTRY_DSN` sends `ERROR` events
  and panics to Sentry through a small built-in envelope client (rate limited,
  off when unset).
- **Container**: `Dockerfile` (distroless, non-root, `HEALTHCHECK` via
  `planio-server healthcheck`; `planio-server seed` loads demo data),
  `docker-compose.prod.yml` (+ `deploy/Caddyfile`), `fly.toml`,
  `scripts/backup.sh`. Browser tests: `e2e/` (Playwright, run in CI against a
  release build).
- **Database-raised events** (notifications, task history: `pg_notify` from
  triggers, turned into bus events by `api::domains::notify::live` on every
  instance) use request id `planio-db` (`events::LOCAL_ONLY_REQUEST_ID`) and are
  not relayed, so each is delivered once.

## Notifications

Migration `0011_notifications.sql`, `planio_core::repo::notify`, API group
`domains/notify`, server `notify.rs`, UI `features/notify` + `features/inbox` +
Settings → Notifications, MCP `tools/notify.rs`.

- **Table.** `notifications` holds one row per recipient: `kind`, `actor_id`,
  `task_id` / `project_id` / `task_feed_id` / `message_id`, `data` (excerpt,
  `actorIds`, `taskIds`, …), `event_count`, `read_at`, `archived_at` and the
  email outbox state. The Inbox's Activity / Archive tabs, filters, read state,
  "Mark all as read" and "Archive all" use it (`notifications`,
  `notificationUnreadCount`, `markNotificationsRead`, `archiveNotifications`).
  The old activity tables and their API stay; the migration (and the seed)
  converts their rows into notifications (`planio_notifications_from_activities`).
- **Generation in the database.** Triggers on `tasks`, `task_feeds`,
  `task_likes`, `task_feed_likes`, `task_collaborators`, `project_tasks`,
  `project_teammates`, `project_status_updates`, `workspace_messages` and
  `workspace_invites` create notifications, so every write path (GraphQL, MCP,
  importers, automations, jobs) is covered. They are deferred to commit
  (constraint triggers), so placements made in the same transaction count and
  trash moves (delete + re-insert of placements) are told apart. Kinds:
  assigned / unassigned, mentioned (descriptions, comments, messages),
  commented (assignee, creator, collaborators), liked, completed and
  due_date_changed (followers), collaborator_added, project_added,
  invite_accepted, status_update and task_added (project members), due_soon /
  overdue and reminder (scheduler). Trigger errors are logged as warnings and
  never fail the write.
- **The actor** is the `planio.actor` connection setting: the `ActorScope`
  schema extension runs each operation inside `planio_core::db::with_actor`,
  and the pool's `after_connect` / `before_acquire` hooks set the setting on
  every connection that task takes (it is cleared otherwise; background jobs
  act as "Planio"). The seed sets `planio.seeding` to skip generation.
- **`planio_notify`** is the single place that creates an entry: it skips the
  actor, non-members of the workspace, recipients who may not see the task or
  project (`planio_task_visible` / `planio_project_visible`), kinds turned off
  in the recipient's Inbox preferences and muted tasks / projects
  (`notification_mutes`; a project mute covers its tasks, a task mute its
  subtasks; reminders ignore mutes). It coalesces bursts into the recipient's
  newest unread entry with the same `coalesce_key` inside a window (comments on
  a task 10 min, due date edits 10 min, likes 1 day, new tasks in a project 1 h);
  "assigned" then "unassigned" within 10 minutes cancel out. Reads re-check
  visibility, so entries about tasks that become hidden disappear.
- **Live.** Every new / changed / removed entry is announced with
  `pg_notify('planio_notify')` at commit; the server's listener
  (`domains::notify::live`) publishes it on the event bus as
  `notificationEvents(workspaceId:, requestId:)` (scoped to the recipient; read /
  archive changes from the viewer's other tabs too). The app's `NotifySync`
  keeps the Inbox nav badge, applies events to an open Inbox and shows desktop
  notifications (Settings → Notifications → Browser notifications).
- **Preferences** (`teammate_preferences`): `inboxNotifications` and
  `emailNotifications` per category (assigned, mentions, comments, likes,
  dueSoon, projectUpdates, taskUpdates, membership, reminders) and
  `emailFrequency` (`INSTANT` / `HOURLY` / `DAILY` / `OFF`). The SQL defaults
  (`planio_notify_pref`) match `InboxNotifications::{default, email_defaults}`.
  Mutes: `setNotificationMute`, `notificationMuted`, `mutedNotificationTargets`
  (task drawer bell, project menu, Settings).
- **Scheduler** (`domains::notify::jobs`, started by the server): every
  `NOTIFY_TICK_SECS` it fires due reminders (`planio_fire_reminders`, claimed
  with `FOR UPDATE SKIP LOCKED`, so each fires once even with several
  instances), every 5 minutes creates due-soon (due within 24 h) and overdue
  alerts (`planio_run_due_alerts`, de-duplicated by `notification_due_alerts`),
  and sends emails. All of it is safe with several server instances.
- **Email** (`domains::notify::mail`, `lettre`; also used for invites): `SMTP_*`
  and `PUBLIC_URL` (see `.env.example`); without `SMTP_HOST` emails are logged
  (dev mode). Instant emails go out `NOTIFY_EMAIL_DELAY_SECS` (120) after an
  entry last changed, only while it is unread; hourly / daily digests collect
  the unread entries per teammate (`notification_digests`). Claims are
  10-minute leases; failures retry with exponential backoff (1, 2, 4, 8 min)
  and give up after 5 attempts. Each email (HTML + text, templates in
  `repo::notify::email`) carries a signed (HMAC-SHA256 with `AUTH_SECRET`)
  `List-Unsubscribe` link with `List-Unsubscribe-Post: List-Unsubscribe=One-Click`:
  `GET /api/notify/unsubscribe?t=…` shows a confirmation page and `POST` (the
  page's button or the mail client) turns off that category's emails, or all
  emails for digests. `notification_emails` logs every email.
- **Reminders** (`task_reminders`): "Remind me" in the task drawer's bell
  (presets, a custom date and time, the pending ones with Cancel);
  `createTaskReminder`, `deleteTaskReminder`, `myTaskReminders`. A reminder
  becomes a `reminder` entry (and an email per preferences).
- **Task history** (`task_history`): triggers record who changed the name,
  description, assignee, due / start date, completion, priority, parent, kind,
  projects (added, removed, moved), sections and tags, plus deletes and
  restores; changes of one field by one person within 5 minutes coalesce (and
  vanish if reverted). Other areas add fields (e.g. custom fields) with the SQL
  function `planio_record_task_change(task, field, old, new)` or
  `repo::notify::history::record`. `taskHistory(taskId:)` (visibility-checked)
  and `taskHistoryChanged(taskId:)` drive the drawer's "All activity" tab,
  which merges the history with comment summaries.
- **MCP:** `list_notifications` (and `list_inbox`), `mark_notifications_read`,
  `archive_notifications`, `set_reminder`, `list_reminders`, `cancel_reminder`,
  `task_history`.

## Security and administration

`planio_core::repo::security` (migration `0016_security.sql`), API group
`domains/security`, HTTP routes in `crates/server/src/security_routes.rs`, UI
`features/security`. Threat model, setup and the security review are in
[SECURITY.md](SECURITY.md).

- **Tenant isolation**: migration 0016 redefines `planio_project_hidden` (non-members of the
  project's workspace, and guests not in `project_teammates`, can't see it) and
  `planio_task_visible` (a task outside projects: members of its workspaces;
  a task placed nowhere: its creator / assignee / collaborators), and adds
  `planio_workspace_member` and `planio_teammate_visible`, which the generator
  (`VISIBILITY` kinds `workspace` and `teammate`) applies to every
  workspace-scoped table, `workspaces` and `teammates`.
- **Log-in flow**: `/api/auth/login` (and the SSO callback) call
  `security_routes::after_first_factor`: a session, or a signed 10-minute
  pending state (`planio_2fa` cookie / `challenge`; purpose `two_factor` or
  `two_factor_setup`) completed at `POST /api/auth/login/2fa` (`/login/2fa`
  page; `GET …/setup`, `POST …/skip` for a required setup). `auth::refresh_session`
  refuses sessions whose required 2FA setup is overdue. Password log-in is
  refused for domains under an SSO-only policy.
- **2FA** (`security::two_factor`): RFC 6238 TOTP, secret encrypted with a key
  derived from `AUTH_SECRET` (`security::crypto::install_secret` at startup),
  last accepted time step stored (no replay), hashed recovery codes and
  trusted-device tokens, 5 wrong codes per 15 minutes.
- **SSO** (`security::sso`): OIDC providers from the environment (`google`,
  `microsoft`, `oidc`; `SsoConfig::install` at startup), `/auth/sso/{p}/start`
  and `/callback`, identities in `sso_identities`, linking rules in the module docs.
- **Audit log** (`security::audit`): `audit::record` / `record_quietly` from
  anywhere; the `domains::security::audit::AuditLog` schema extension records the
  root fields listed in its `RULES` (mutations and export queries of every
  domain) after they succeed, with the request's IP and user agent
  (`RequestMeta`, attached by the server's GraphQL handler). Admin queries
  `auditEvents` / `auditEventsCsv`, personal `mySecurityActivity`; hourly
  retention purge. Other areas: add a rule there, or call `audit::record` with an
  action name `<area>.<verb>`.
- **Exports** (`security::exports`): `data_exports` rows built by a job loop
  (every 3 s, `FOR UPDATE SKIP LOCKED`) into `<id>.zip` in media storage,
  downloaded from `GET /api/exports/{id}/download`, expired after 7 days.
  `register_extension(name, select)` adds tables (custom fields, time entries, docs…).
- **Policies** (`security::policy`): `workspace_security_policies` (require 2FA +
  grace days, SSO domains). **Guests** (`security::guests`): access end dates
  (`guest_access_expirations`; a trigger copies an invite's
  `workspace_invite_guest_expirations` on acceptance), removed hourly.
- API: `myTwoFactor`, `beginTwoFactorEnrollment`, `confirmTwoFactorEnrollment`,
  `disableTwoFactor`, `regenerateRecoveryCodes`, `forgetTrustedDevices`,
  `ssoProviders`, `mySsoIdentities`, `unlinkSsoIdentity`, `changeMyEmail`,
  `workspaceSecurityPolicy`, `updateWorkspaceSecurityPolicy`, `auditEvents`,
  `auditEventsCsv`, `mySecurityActivity`, `requestWorkspaceExport`,
  `workspaceExports`, `requestPersonalExport`, `myDataExports`,
  `workspaceGuests`, `setGuestAccessExpiry`, `setInviteGuestExpiry`.
  Account-security mutations refuse API tokens.
- UI: the two-factor card, sign-in methods, email change, "Download your data"
  and security activity in Settings → Account & security; Admin Console tabs
  `/admin?tab=security` and `/admin?tab=audit`; SSO buttons on `/login` and
  `/signup`; `/login/2fa`.
- Security emails (`domains::security::mail`, through the shared notify
  mailer; `SECURITY_EMAILS=0` turns them off): sign-in from a new browser, 2FA
  turned on / off, new recovery codes, sign-in email changed (to the old address).
- Account deletion also removes 2FA data and SSO identities and expires the
  person's data exports.
- Environment: `GOOGLE_OIDC_*`, `MICROSOFT_OIDC_*`, `OIDC_*`,
  `AUDIT_RETENTION_DAYS`, `TRUST_PROXY_HEADERS`, `PLANIO_INSTANCE_ADMINS`
  (who may edit the shared lookup tables).

## Custom fields, saved views and bulk actions

Migration `0013_fields.sql`, logic `planio_core::repo::fields` (`defs`, `values`,
`views`, `bulk`, `io`), shared types and pure logic `planio_core::models::fields`
(compiled for the server and the wasm app: `FieldType`, `FieldValue`, `FieldFilter`,
`ViewConfig`, `filter_matches`, `compare_values`, `group_keys`, `format_number`),
API group `domains/fields`, UI `features/fields` (+ `task_views/fields_ctx.rs`),
MCP `crates/mcp/src/tools/fields.rs`.

- **Fields** (`custom_fields`): a workspace library field (`project_id` NULL) or a
  project's own field. Types: text, number, currency (ISO code in `unit`), percent,
  date, single/multi select (`custom_field_options`: name, palette color, position,
  archived), person, checkbox, URL; numbers carry `number_format` (`PLAIN` /
  `GROUPED`), `unit` and `decimals`. The type can't change; fields and options can
  be archived (values stay, can't be picked). Library fields need a workspace
  Member; project fields write access to the project.
- **Project fields and columns**: `project_custom_fields` lists a project's fields
  (its own and linked library fields) with the list column (`column_width`,
  `column_order` in the same space as the built-in columns' `order`,
  `column_visible`) and board card (`board_visible`) settings;
  `teammate_custom_field_columns` does the same for a teammate's My Tasks (library
  fields only). The app merges them with the built-in columns as `field:<id>`
  columns (`ViewCtx::merged_columns`), so the Customize drawer, resizing,
  "Move left/right" and hiding work the same.
- **Values** (`task_custom_field_values`, one typed row per task and field; multi
  select options in `task_custom_field_value_options`; clearing deletes the row).
  A value is validated against the field (`values::normalize`): the slot of its type,
  options of that field and not archived, people who are workspace members, http(s)
  URLs, `YYYY-MM-DD` dates, numbers rounded to the field's decimals. A project field
  only applies to tasks of that project (or their subtasks). Values follow the
  task's privacy: every read goes through `planio_task_visible` (and
  `planio_project_visible` for project fields).
- **For other areas** (automations, forms, importers):
  `repo::fields::get_field_values(db, task_id)` (no access check),
  `repo::fields::set_field_value(&mut conn, task_id, field_id, &value, actor)` (in
  the caller's transaction, validates, no permission check) and
  `set_field_value_as(db, viewer, workspace_id, task_id, field_id, &value)` (with the
  task write checks); both record the change in the task history (field
  `custom:<field id>`, values `{fieldId, name, value}` with the value as text,
  people as teammate ids). Intake form answers mapped to `custom:<field id>`
  go through `fields::forms::set_from_text` (registered by the server with
  `integrations::forms::set_custom_field_hook`); answers that don't fit the field
  are appended to the task description. Then broadcast `taskFieldValuesChanged`
  (`api::domains::fields::values::emit_values`).
- **Filters, sort, group** run in the app on loaded values with the shared
  `models::fields` functions (list/board "Filter" and "Group" menus, field entries
  in "Sort", header click on a field column cycles ascending/descending/off);
  `/search` and MCP filter on the server (`values::push_filters` in
  `collab::search::search_tasks`, `TaskSearchInput.fieldFilters`). Grouping by a
  select/person/checkbox field shows one list group / board column per value;
  dropping a card on a column sets the value.
- **Exports/imports/duplication**: project and My Tasks CSV get one column per
  field (values as text), JSON a `customFields` object per task; CSV imports map
  columns named like a field (unknown select options are created, bad cells are
  skipped); duplicating a task copies its values, duplicating a project copies its
  own fields (new ids, options remapped), its library links and the values.
- **Saved views** (`saved_views`): name + view type (`list`, `board`, `calendar`,
  `timeline`) + `config` (`ViewConfig` JSON: completed filter, sort, field sort,
  field filters, group-by, columns `{key, visible, width, order}`, board fields).
  Project views are personal or shared (everyone who can see the project sees it,
  anyone who can change the project may edit it, only the owner (un)shares); My
  Tasks views are personal. The switcher in the project / My Tasks header opens
  `…/<type>?view=<id>`; the list/board apply it (columns of an open view are a
  local override, saved with "Save changes"). **Default view**: a shared view made
  the project default also sets `projects.default_view` (the "Save layout as
  default" tab), and is applied when the project opens on that tab; choosing
  another tab with "Save layout as default" makes it inactive. My Tasks has a
  per-teammate default.
- **Bulk actions** (`bulkUpdateTasks`, ≤ 500 tasks; MCP ≤ 100): assign, due date,
  field value, add/remove tags, move to a section or project, complete/incomplete,
  priority, duplicate (right after each original), delete (to the trash;
  `bulkUndeleteTasks` restores the batch in place). Every task is checked first
  (member, visible, writable): one failure changes nothing; then one transaction.
  Moves append in the given order after the section's last position. One
  `tasksBulkChanged` event per batch, re-read per subscriber (tasks, My Tasks and
  project rows, values they may see). In the app: a checkbox per row (hover), Shift
  for ranges, Cmd/Ctrl-click rows and board cards, "Select all tasks" per section or
  group, Cmd/Ctrl+A, Escape; the bar applies optimistically, rolls back with a
  toast, and a delete shows one Undo toast.
- **Live**: `customFieldsChanged`, `taskFieldValuesChanged` (filtered per
  subscriber), `savedViewsChanged` (personal views reach only their owner),
  `tasksBulkChanged`; `features::fields::FieldsSync` (mounted by the shell) applies
  them to `FieldsState` and the task stores.

## Onboarding and feature bundles

`planio_core::models::features` defines six bundles (views, files_docs, team,
fields, automation, integrations) and the onboarding presets. The choice is a
`workspace_features` row per workspace (migration `0017_workspace_features.sql`;
no row means onboarding is pending), read with `workspaceFeatures` and written
with `setWorkspaceFeatures` (admins and owners) in
`crates/api/src/domains/workspace/features.rs`.

The shell loads it into `GlobalState::features`. `features::onboarding` has the
first-run `OnboardingDialog` (owners and admins of a workspace without a row),
Settings → Features, and the gates: `BundleGate` / `has_bundle` around nav
items, project and workspace tabs, toolbar menus, task detail sections,
palette actions and settings tabs. Gates only hide UI; the API, MCP tools and
background workers run regardless. Workspaces that existed before migration
0017, and the demo seed, have every bundle on.
