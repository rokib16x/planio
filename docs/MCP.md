# Planio MCP server

Planio is a [Model Context Protocol](https://modelcontextprotocol.io) server, so
Claude (claude.ai, Claude Desktop, Claude Code) and other MCP clients can read
and change your workspaces, projects and tasks. Every tool call runs as you:
the same membership checks as the web app apply, and changes show up live in
open browser tabs.

- **Endpoint:** `https://<your-planio>/mcp` (Streamable HTTP; stateless JSON responses).
- **Auth:** `Authorization: Bearer <token>`: a personal access token
  (`plnio_pat_…`, created in Settings → API & MCP) or an OAuth access token
  (`plnio_oat_…`, issued to clients such as claude.ai through Planio's OAuth
  2.1 server). Unauthenticated requests get `401` with
  `WWW-Authenticate: Bearer resource_metadata="https://<your-planio>/.well-known/oauth-protected-resource"`.
- **Scopes:** `read` (queries only) and `write` (also mutations; implies `read`).
  Read-only tokens only see and can only call read tools.
- **stdio:** `planio-mcp-stdio` bridges stdio clients to a running Planio over HTTP.

Code: `crates/mcp` (`planio-mcp`, built on the official Rust SDK `rmcp`),
token storage and OAuth checks in `crates/core/src/repo/access`, the GraphQL
side in `crates/api/src/domains/access`, the settings UI and consent page in
`crates/app/src/features/access`. Schema: `migrations/0005_api_access.sql`.

## Server configuration

| Variable | Purpose |
|----------|---------|
| `PUBLIC_URL` | The public origin, e.g. `https://planio.example.com`. Used as the OAuth issuer and in metadata, and to restrict `/mcp`'s allowed `Host` headers (DNS-rebinding protection). Without it, URLs are derived from the request's `Host` (and `X-Forwarded-Proto`), which is fine for local development. |
| `MCP_ALLOWED_HOSTS` | Extra comma-separated `Host` values accepted by `/mcp` when `PUBLIC_URL` is set. |

claude.ai connects from the internet, so it needs Planio at a public HTTPS URL
(put it behind a TLS-terminating proxy that sets `X-Forwarded-Proto`, or set
`PUBLIC_URL`). Claude Code and Claude Desktop also work against `localhost`.

## Connecting clients

Create a token in **Settings → API & MCP** (choose *Read & write* or *Read
only* and an expiry; the token is shown once). The same page shows these
snippets with your server's URL filled in.

### Claude Code

```bash
claude mcp add --transport http planio https://planio.example.com/mcp \
  --header "Authorization: Bearer plnio_pat_…"
claude mcp list        # planio: … (HTTP) - ✓ Connected
```

Claude Code also supports OAuth: add the server without `--header` and run
`/mcp` in Claude Code to sign in through Planio's consent page.

### Claude Desktop

Edit `claude_desktop_config.json` (Settings → Developer → Edit Config). With
[`mcp-remote`](https://www.npmjs.com/package/mcp-remote) (needs Node.js):

```json
{
  "mcpServers": {
    "planio": {
      "command": "npx",
      "args": ["-y", "mcp-remote", "https://planio.example.com/mcp", "--header", "Authorization:Bearer ${PLANIO_TOKEN}"],
      "env": { "PLANIO_TOKEN": "plnio_pat_…" }
    }
  }
}
```

Or with Planio's own stdio bridge (`cargo build --release -p planio-mcp`, then
use `target/release/planio-mcp-stdio`):

```json
{
  "mcpServers": {
    "planio": {
      "command": "/path/to/planio-mcp-stdio",
      "env": { "PLANIO_URL": "https://planio.example.com", "PLANIO_TOKEN": "plnio_pat_…" }
    }
  }
}
```

The bridge forwards `initialize`, tools, prompts and resources to the server's
`/mcp`, so behavior is identical to a remote connection. It logs to stderr
(`RUST_LOG=info` for more).

### claude.ai (custom connector)

1. Settings → Connectors → **Add custom connector**.
2. Name: `Planio`; URL: `https://planio.example.com/mcp`.
3. **Connect**: claude.ai registers itself (dynamic client registration), sends
   you to Planio's consent page (log in if needed), and gets OAuth tokens after
   you click **Allow access**. No personal token is involved.

Authorized apps are listed under Settings → API & MCP → *Authorized apps*,
where they can be revoked.

### Other clients

Any MCP client that supports Streamable HTTP and either bearer headers or the
MCP authorization spec (OAuth 2.1 with PKCE, RFC 9728 protected-resource
metadata, RFC 8414 server metadata, RFC 7591 dynamic registration) works.

## OAuth endpoints

| Endpoint | |
|----------|---|
| `GET /.well-known/oauth-protected-resource` (also `…/mcp`) | Protected-resource metadata for `/mcp` (RFC 9728). |
| `GET /.well-known/oauth-authorization-server` | Authorization-server metadata (RFC 8414). |
| `POST /oauth/register` | Dynamic client registration (RFC 7591). Public clients (`token_endpoint_auth_method: none`, the default) or confidential ones (`client_secret_post` / `client_secret_basic`, a `plnio_ocs_…` secret is returned once). |
| `GET /oauth/authorize` | Consent page (Leptos). Requires `response_type=code`, a registered `redirect_uri` (exact match), `code_challenge` with `code_challenge_method=S256`; optional `scope` (`read`, `write`), `state`, `resource`. Signed-out visitors are sent to `/login?next=…` and back. |
| `POST /oauth/authorize/decision` | The consent form's Allow/Deny; redirects to the client with `code`, `state`, `iss` (or `error=access_denied`). |
| `POST /oauth/token` | `authorization_code` (with `code_verifier`) and `refresh_token` grants. Access tokens live 1 hour; refresh tokens 30 days and rotate on every use. |
| `POST /oauth/revoke` | Token revocation (RFC 7009). Revoking a refresh token ends the whole grant. |

## Tools

Read tools (available with `read`):

| Tool | What it does |
|------|--------------|
| `whoami` | Your teammate id, name, email, workspaces and the token's scopes. |
| `list_workspaces` | Workspaces you belong to. |
| `list_projects` | Projects of a workspace. |
| `list_sections` | A project's sections, or your My Tasks sections. |
| `list_teammates` | Teammates of a workspace. |
| `list_tags` | Tags of a workspace. |
| `search` | Tasks, projects and people by name. |
| `get_task` | A task with Markdown description, subtasks, comments, attachments, tags, collaborators, likes, projects. |
| `list_my_tasks` | Your My Tasks, filtered by completion and a due-date range. |
| `list_project_tasks` | A project's tasks in order, by section. |
| `list_inbox` / `list_notifications` | Your notifications (assignments, @mentions, comments, likes, due dates, reminders, project updates), newest first; `list_notifications` filters unread / archived. |
| `list_reminders` | Your pending "Remind me" reminders. |
| `task_history` | Who changed what on a task, and when. |
| `list_attachments` | Files attached to a task, with download URLs. |
| `list_fields` | A project's custom fields (with options), or the workspace's field library. |
| `get_task_fields` | A task's custom fields and values (option and people names). |
| `list_saved_views` | A project's saved views (shared and yours) or your My Tasks views. |
| `apply_saved_view` | The tasks a saved view shows (its completed filter, field filters and sort). |
| `list_rules` | A project's rules (trigger, conditions, actions, run counts, last runs) and the rule templates. |
| `workload_summary` | Per person and week: assigned open tasks against capacity, overloaded weeks flagged. |
| `list_docs` / `read_doc` | A project's docs (or the workspace's own docs) and one doc as Markdown, with its version and last editor. |
| `list_forms` / `list_form_submissions` | A project's intake forms (link, fields and their task mapping) and a form's submissions with the tasks they created. |
| `list_webhook_deliveries` | Recent webhook deliveries of a workspace (workspace admins and owners only). |

Write tools (need `write`):

| Tool | What it does |
|------|--------------|
| `create_task` | In My Tasks or a project section; name, Markdown description (with `@Name` mentions), assignee, due date/time, priority, tags, parent. |
| `add_subtask` | A subtask under a task. |
| `update_task` | Rename, replace description, (un)assign, due date/time, priority, complete/reopen. |
| `move_task` | To a project or My Tasks section, optionally before/after another task. |
| `delete_task` / `undelete_task` | Trash and restore. |
| `add_comment` / `edit_comment` / `delete_comment` | Comments in Markdown with `@Name` mentions. |
| `like` | Like or unlike a task or a comment. |
| `add_tag` / `remove_tag` | Tags by name (created when missing). |
| `add_collaborator` / `remove_collaborator` | Task collaborators. |
| `create_project` / `update_project` | Projects (name, Markdown description, due date). |
| `create_section` / `rename_section` / `delete_section` | Project or My Tasks sections (deleting keeps the tasks unless asked). |
| `upload_attachment` | Downloads a public URL on the server and attaches it to a task in a project. |
| `set_field_values` | Set or clear custom field values of a task (fields by name or id; options by name; people as `me`/email/name; `null` clears). |
| `bulk_update_tasks` | Up to 100 tasks at once, all or nothing: assign/unassign, due date, a custom field, tags, move to a section or project, complete/reopen, priority, duplicate, delete. |
| `set_repeat` / `clear_repeat` | Repeat a task (daily, weekdays, weekly on days, every N, monthly by date or "2nd Tuesday", yearly; until a date or N times; on completion or on schedule). |
| `create_rule` / `toggle_rule` | Project rules from a template or a trigger, conditions and actions; enable / disable. |
| `start_timer` / `stop_timer` / `log_time` | Time tracking (one running timer per person; durations like `1h 30m`). |
| `create_doc` / `update_doc` | Docs from Markdown (in a project's Docs tab or the workspace); update replaces or appends, and the previous content stays in the doc's version history. |
| `mark_notifications_read` / `archive_notifications` | Read / unread, archive / unarchive notifications (or all of them). |
| `set_reminder` / `cancel_reminder` | "Remind me" on a task at a time (RFC 3339, or a day + `HH:MM` + `utc_offset`). |

Dates are `YYYY-MM-DD` (due dates mean the end of that day) with an optional
`utc_offset` such as `+06:00`; people are given as `me`, an id, an email or a
name. Markdown is converted to Planio's ProseMirror documents (headings,
lists, quotes, code, tables, links, bold/italic/strikethrough/code marks) and
back to Markdown when reading.

**Prompts:** `plan_my_day` (review overdue/due/open tasks and propose a plan),
`summarize_project` (status report for a project).

**Resources:** `planio://projects/{id}` (a project and its open tasks by
section; listed for every project you can see) and `planio://tasks/{id}`.

## Security notes

- Every secret (personal tokens, OAuth codes, access and refresh tokens, client
  secrets) is 256 random bits, stored only as a SHA-256 hash and shown once.
  Credentials are `plnio_<kind>_<row id>_<secret>`: rows are looked up by id and
  the hash compared in constant time. Tokens are never logged.
- Scopes are enforced in the GraphQL layer: a request authenticated with a
  token without `write` can't run any mutation (the whole document is refused),
  and MCP hides and refuses write tools for it. Tokens can't create or revoke
  tokens or OAuth apps: that needs a browser session.
- Personal tokens can expire (1–366 days) and be revoked; `last_used_at` is
  tracked (to the minute). Revocation takes effect immediately.
- OAuth: PKCE `S256` only; redirect URIs must be registered and match exactly
  (https, loopback http for native apps, or private-use schemes; no
  fragments); codes are single use and expire after 2 minutes, and replaying
  one revokes the tokens it produced; refresh tokens rotate and reusing an old
  one revokes the grant. Failed token/revocation requests are rate limited per
  client (20 per 10 minutes), registrations globally. The consent decision
  accepts same-origin posts only (session cookies are `SameSite=Lax`) and the
  consent page can't be framed.
- `/mcp` accepts only `Authorization: Bearer` (no cookies).
- `upload_attachment` fetches only `http`/`https` URLs without credentials,
  resolves the host itself and refuses private, loopback, link-local, CGNAT,
  multicast and other non-public addresses (also after redirects, at most 5),
  uses no proxy, times out, and stops at the upload size limit.
- API tokens also work for `/api/graphql`, `/api/subscription` (send
  `{"authorization": "Bearer …"}` in `connection_init`) and `POST /api/files`.

## Development

```bash
# Tests (create and drop their own planio_mcp_* databases)
PLANIO_TEST_DATABASE_URL=postgres://planio:planio@localhost:5433/postgres \
  cargo test -p planio-api --test access -p planio-mcp

# Talk to a local server by hand
TOKEN=plnio_pat_…   # Settings → API & MCP
curl -s http://127.0.0.1:3000/mcp -H "Authorization: Bearer $TOKEN" \
  -H 'Accept: application/json, text/event-stream' -H 'Content-Type: application/json' \
  -d '{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"whoami","arguments":{}}}'
```
