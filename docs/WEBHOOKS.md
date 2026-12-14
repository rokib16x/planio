# Webhooks

Planio can send workspace events to your own services as signed JSON `POST`
requests. Workspace **Admins and Owners** manage webhooks in
**Settings → Webhooks** (or through the GraphQL API: `webhooks`,
`createWebhook`, `updateWebhook`, `deleteWebhook`, `rotateWebhookSecret`,
`sendTestWebhook`, `webhookDeliveries`, `redeliverWebhookDelivery`).

Code: `planio_core::repo::integrations::webhooks` (capture, signing,
delivery), `planio_api::domains::integrations::webhooks` (GraphQL),
`features/integrations/webhooks.rs` (settings UI).

## Events

| type              | when                                                      | `data`                                  |
|-------------------|-----------------------------------------------------------|-----------------------------------------|
| `task.created`    | a task was created (in a project or in My Tasks)          | `task`, `projectIds`                    |
| `task.updated`    | a task's fields changed                                   | `task`, `projectIds`                    |
| `task.completed`  | a task was marked complete                                | `task`, `projectIds`                    |
| `task.deleted`    | a task went to the trash                                  | `task`, `projectIds`                    |
| `comment.added`   | a comment was posted on a task                            | `comment`, `projectIds`                 |
| `project.created` | a project was created                                     | `project`                               |
| `project.updated` | a project's details, members, privacy or archive changed  | `project`                               |
| `member.joined`   | someone joined the workspace                              | `member`                                |
| `form.submitted`  | an intake form was submitted (the task is `task.created`) | `formId`, `formTitle`, `projectId`, `submissionId`, `taskId`, `submitterEmail` |
| `ping`            | "Send test event" (always sent, whatever you subscribed)  | `webhookId`                             |

Objects:

```jsonc
// task
{ "id": "0BA01J…", "name": "Fix login", "completed": false, "completedAt": null,
  "dueDate": "2026-12-01T00:00:00Z", "startDate": null, "assigneeId": "0AC01J…",
  "parentTaskId": null, "createdBy": "0AC01J…", "createdAt": "…", "updatedAt": "…",
  "description": "Plain text of the description" }
// comment
{ "id": "0BH01J…", "taskId": "0BA01J…", "authorId": "0AC01J…", "text": "LGTM", "createdAt": "…" }
// project
{ "id": "0AT01J…", "name": "Launch", "isPrivate": false, "archivedAt": null,
  "dueDate": null, "createdBy": "0AC01J…", "createdAt": "…", "updatedAt": "…" }
// member
{ "teammateId": "0AC01J…", "name": "Ann", "email": "ann@example.com", "role": "Member" }
```

## Request

```http
POST /your/endpoint HTTP/1.1
Content-Type: application/json
User-Agent: Planio-Webhooks/1.0
X-Planio-Event: task.created
X-Planio-Delivery: 0ID01JD9…          (unique per delivery attempt chain)
X-Planio-Webhook: 0IW01JD9…
X-Planio-Signature: t=1764400000,v1=5f2b9c…

{
  "id": "evt_3c4f0a91b2d7e6f8a0b1c2d3",
  "type": "task.created",
  "createdAt": "2026-11-22T10:15:00.000Z",
  "workspaceId": "0AD01J…",
  "data": {
    "task": { "id": "0BA01J…", "name": "Fix login", "completed": false, "...": "..." },
    "projectIds": ["0AT01J…"]
  }
}
```

`id` identifies the event: it is the same for every delivery and redelivery
of that event (use it to make your handler idempotent).

Answer with any `2xx` status within 10 seconds. Redirects are not followed.

## Verifying the signature

`X-Planio-Signature` is `t=<unix seconds>,v1=<hex HMAC-SHA256>` where the
HMAC is computed with the webhook's secret (`whsec_…`, shown once when the
webhook is created or its secret rotated) over the string
`"<t>.<raw request body>"`. Compute it over the **raw** body bytes, compare in
constant time, and reject timestamps more than a few minutes old (replays).
Be ready for several `v1=` values in one header and accept the request if any
matches (Planio sends one today; rotating the secret takes effect
for the next attempt).

Node.js:

```js
import crypto from "node:crypto";

function verify(secret, header, rawBody, toleranceSecs = 300) {
  const parts = Object.fromEntries(header.split(",").map((p) => p.trim().split("=")));
  const t = Number(parts.t);
  if (!t || Math.abs(Date.now() / 1000 - t) > toleranceSecs) return false;
  const expected = crypto.createHmac("sha256", secret).update(`${t}.${rawBody}`).digest("hex");
  const given = Buffer.from(parts.v1 ?? "", "hex");
  const want = Buffer.from(expected, "hex");
  return given.length === want.length && crypto.timingSafeEqual(given, want);
}
```

Python:

```python
import hashlib, hmac, time

def verify(secret: str, header: str, raw_body: bytes, tolerance: int = 300) -> bool:
    parts = dict(p.strip().split("=", 1) for p in header.split(","))
    t = int(parts.get("t", "0"))
    if abs(time.time() - t) > tolerance:
        return False
    expected = hmac.new(secret.encode(), f"{t}.".encode() + raw_body, hashlib.sha256).hexdigest()
    return hmac.compare_digest(expected, parts.get("v1", ""))
```

Rust (`planio_core::repo::integrations::webhooks::verify_signature` does the same):

```rust
use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;

fn verify(secret: &str, header: &str, body: &[u8], now: i64) -> bool {
    let (mut t, mut v1) = (None, None);
    for part in header.split(',') {
        match part.trim().split_once('=') {
            Some(("t", v)) => t = v.parse::<i64>().ok(),
            Some(("v1", v)) => v1 = hex::decode(v).ok(),
            _ => {}
        }
    }
    let (Some(t), Some(v1)) = (t, v1) else { return false };
    if (now - t).abs() > 300 {
        return false;
    }
    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).unwrap();
    mac.update(format!("{t}.").as_bytes());
    mac.update(body);
    mac.verify_slice(&v1).is_ok()
}
```

## Retries, the delivery log and auto-disable

- A delivery fails on a non-`2xx` answer, a timeout, a connection error or a
  refused target. It is retried with exponential backoff: 30 s, 1 min, 2 min,
  4 min, … (capped at 6 h), at most 8 attempts in all.
- Every attempt updates the delivery log (Settings → Webhooks →
  Deliveries): status (`pending`, `sending`, `succeeded`, `failed`), attempts,
  HTTP status, latency, the first 2 000 characters of the response and the
  error. **Redeliver** queues a copy of any delivery (same event id and
  payload). Logs are kept for 30 days.
- After **20 failed attempts in a row** the webhook is disabled
  (`disabledReason` says why). Enabling it again resets the count.

## Which events a webhook receives (privacy rule)

A webhook sees what the admin who saved it sees:

- events about a task, comment or project are only sent when the webhook's
  creator may see that task / project at that moment (the same
  `planio_task_visible` / `planio_project_visible` rules as the app and the
  API). Tasks in a **private project** reach a webhook only if its creator is
  a member of that project; trashed projects never do;
- if the creator is no longer an Admin or Owner of the workspace, the webhook
  receives nothing until an admin edits it (saving makes that admin the
  creator).

## Targets (SSRF protection)

Webhook URLs go through the media layer's SSRF guard
(`planio_core::repo::media::ssrf`): `http`/`https` only, no credentials in the
URL, ports 80, 443 or ≥ 1024, and the host must resolve to public addresses
only (no private, loopback, link-local / cloud metadata, CGNAT or other
reserved IPv4/IPv6 ranges). The URL is checked when saved, and every
connection resolves and checks the addresses again (DNS rebinding can't point
a saved webhook at an internal service). With `APP_ENV=production`, URLs must
use `https`.

For local development only, `WEBHOOK_ALLOW_PRIVATE_TARGETS=1` admits private
and loopback targets and plain `http` (e.g. `http://127.0.0.1:9000/hook`).

## Delivery mechanics

- The server subscribes to the event bus and turns events into webhook
  events (`webhooks::capture`). Each event has a deterministic key; the
  delivery table is unique on `(webhook, key)`, so when several server
  instances see the same event it is still enqueued once.
- A worker claims due deliveries with `FOR UPDATE SKIP LOCKED` (safe with
  several instances); a claim expires after two minutes, so deliveries of a
  crashed instance are retried by another one. Log pruning runs under a
  Postgres advisory lock.
