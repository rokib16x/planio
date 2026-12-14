//! Outgoing webhooks (workspace admins). See `docs/WEBHOOKS.md` for payloads
//! and signature verification.
//!
//! **Capture.** [`capture`] turns event-bus events into webhook events
//! ([`EVENT_TYPES`]) and enqueues one `webhook_deliveries` row per matching
//! enabled webhook. Each event has a deterministic `dedupe_key`, and the table
//! is unique on `(webhook_id, dedupe_key)`, so when several server instances
//! see the same event (the bus fans out to every instance) it is enqueued
//! once.
//!
//! **Privacy rule.** A webhook sees what its creator sees: an event about a
//! task, comment or project is only enqueued when the webhook's creator may
//! see that task / project at that moment (`planio_task_visible`,
//! `planio_project_visible`), so private projects never reach webhooks of
//! admins who are not members of them. Webhooks whose creator is no longer an
//! Admin or Owner of the workspace receive nothing until an admin re-saves
//! them (which makes that admin the creator).
//!
//! **Delivery.** [`deliver_due`] claims due rows with `FOR UPDATE SKIP LOCKED`
//! (safe with several instances; a claim expires after two minutes so a
//! crashed instance's rows are retried), POSTs the JSON payload through the
//! media layer's SSRF guard ([`crate::repo::media::ssrf`]: public addresses
//! only, no redirects) with an `X-Planio-Signature: t=<unix>,v1=<hex>` header
//! (HMAC-SHA256 of `"<t>.<body>"` with the webhook's secret). Non-2xx answers,
//! timeouts and refused targets are retried with exponential backoff
//! ([`backoff`]) up to [`WebhookConfig::max_attempts`]; after
//! [`WebhookConfig::auto_disable_after`] consecutive failed attempts the
//! webhook is disabled. Every attempt updates the delivery log (status,
//! response code, latency, error); `redeliver` queues a copy.
//!
//! **Targets** must be `https` in production (`APP_ENV=production`) and pass
//! [`ssrf::check_url`] when saved; the resolver checks every address again at
//! delivery time. `WEBHOOK_ALLOW_PRIVATE_TARGETS=1` (development only) admits
//! private / loopback targets and plain http.

use std::{
    collections::HashSet,
    net::IpAddr,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use chrono::{DateTime, Utc};
use hmac::{Hmac, KeyInit, Mac};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::Sha256;
use url::Url;

use super::{clip, events::FORM_SUBMITTED, random_hex, sha256_hex};
use crate::{
    Error, Result,
    db::Db,
    events::{Event, EventBus},
    id::new_id,
    repo::{
        collab::roles::{Role, require_role, role_of},
        media::ssrf::{self, Policy},
        planning::text::doc_text,
    },
};

/// `(type, description)` of every event a webhook can subscribe to.
pub const EVENT_TYPES: &[(&str, &str)] = &[
    (
        "task.created",
        "A task was created in a project or in My Tasks",
    ),
    ("task.updated", "A task's fields changed"),
    ("task.completed", "A task was marked complete"),
    ("task.deleted", "A task was moved to the trash"),
    ("comment.added", "A comment was posted on a task"),
    ("project.created", "A project was created"),
    (
        "project.updated",
        "A project's details, members or status changed",
    ),
    ("member.joined", "Someone joined the workspace"),
    ("form.submitted", "An intake form was submitted"),
];

/// Sent by "Send test event" regardless of the subscribed events.
pub const PING: &str = "ping";

/// Delivery settings.
#[derive(Clone)]
pub struct WebhookConfig {
    pub policy: Policy,
    pub require_https: bool,
    pub max_attempts: i32,
    pub auto_disable_after: i32,
    pub timeout: Duration,
    /// First retry delay; doubles per attempt (capped at six hours).
    pub retry_base: Duration,
}

impl Default for WebhookConfig {
    fn default() -> Self {
        Self {
            policy: Policy::default(),
            require_https: false,
            max_attempts: 8,
            auto_disable_after: 20,
            timeout: Duration::from_secs(10),
            retry_base: Duration::from_secs(30),
        }
    }
}

impl WebhookConfig {
    /// From the environment: https required with `APP_ENV=production`;
    /// `WEBHOOK_ALLOW_PRIVATE_TARGETS=1` admits private targets and http.
    pub fn from_env() -> Self {
        let allow_private = std::env::var("WEBHOOK_ALLOW_PRIVATE_TARGETS")
            .is_ok_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
        let production = std::env::var("APP_ENV").is_ok_and(|v| v == "production");
        let mut c = Self {
            require_https: production && !allow_private,
            ..Self::default()
        };
        if allow_private {
            c.policy = allow_all();
        }
        c
    }
}

/// A policy that admits every address (tests and local development).
pub fn allow_all() -> Policy {
    Policy {
        allow: Some(Arc::new(|_: IpAddr| true)),
    }
}

/// Exponential backoff after `attempts` failed attempts: base, 2×, 4×, …
/// capped at six hours.
pub fn backoff(base: Duration, attempts: i32) -> Duration {
    let exp = attempts.clamp(1, 20) as u32 - 1;
    base.saturating_mul(2u32.saturating_pow(exp))
        .min(Duration::from_secs(6 * 3600))
}

// ---------------------------------------------------------------------------
// Signatures
// ---------------------------------------------------------------------------

/// The `X-Planio-Signature` value for `body` sent at `timestamp` (unix seconds).
pub fn signature_header(secret: &str, timestamp: i64, body: &[u8]) -> String {
    format!("t={timestamp},v1={}", sign(secret, timestamp, body))
}

fn sign(secret: &str, timestamp: i64, body: &[u8]) -> String {
    let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(secret.as_bytes())
        .expect("HMAC takes keys of any length");
    mac.update(timestamp.to_string().as_bytes());
    mac.update(b".");
    mac.update(body);
    hex::encode(mac.finalize().into_bytes())
}

/// Verify a signature header as a receiver would: the HMAC matches (constant
/// time) and the timestamp is within `tolerance` of `now`.
pub fn verify_signature(
    secret: &str,
    header: &str,
    body: &[u8],
    now: i64,
    tolerance: Duration,
) -> bool {
    let mut t = None;
    let mut sigs = Vec::new();
    for part in header.split(',') {
        match part.trim().split_once('=') {
            Some(("t", v)) => t = v.parse::<i64>().ok(),
            Some(("v1", v)) => sigs.push(v.to_owned()),
            _ => {}
        }
    }
    let Some(t) = t else { return false };
    if (now - t).unsigned_abs() > tolerance.as_secs() {
        return false;
    }
    let Ok(mut mac) = <Hmac<Sha256> as KeyInit>::new_from_slice(secret.as_bytes()) else {
        return false;
    };
    mac.update(t.to_string().as_bytes());
    mac.update(b".");
    mac.update(body);
    sigs.iter()
        .any(|s| hex::decode(s).is_ok_and(|bytes| mac.clone().verify_slice(&bytes).is_ok()))
}

// ---------------------------------------------------------------------------
// Management
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Webhook {
    pub id: String,
    pub workspace_id: String,
    pub created_by: String,
    pub url: String,
    pub description: String,
    pub events: Vec<String>,
    #[serde(skip)]
    pub secret: String,
    pub is_enabled: bool,
    pub consecutive_failures: i32,
    pub disabled_reason: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl Webhook {
    /// `whsec_…1a2b`: enough to tell secrets apart.
    pub fn secret_hint(&self) -> String {
        let tail: String = self
            .secret
            .chars()
            .rev()
            .take(4)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        format!("whsec_…{tail}")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Delivery {
    pub id: String,
    pub webhook_id: String,
    pub event_type: String,
    pub payload: Value,
    pub status: String,
    pub attempts: i32,
    pub next_attempt_at: DateTime<Utc>,
    pub response_code: Option<i32>,
    pub response_body: String,
    pub latency_ms: Option<i32>,
    pub error: String,
    pub created_at: DateTime<Utc>,
    pub delivered_at: Option<DateTime<Utc>>,
}

const DELIVERY_COLS: &str = "id, webhook_id, event_type, payload, status, attempts, next_attempt_at, response_code, response_body, latency_ms, error, created_at, delivered_at";

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct WebhookInput {
    pub url: Option<String>,
    pub description: Option<String>,
    pub events: Option<Vec<String>>,
    pub is_enabled: Option<bool>,
}

/// Bumped when webhooks change, so the capture loop refreshes its cache.
static GENERATION: AtomicU64 = AtomicU64::new(0);

fn changed() {
    GENERATION.fetch_add(1, Ordering::Relaxed);
}

/// Check a target URL (see the module docs).
pub fn validate_url(url: &str, cfg: &WebhookConfig) -> Result<String> {
    let url = url.trim();
    if url.len() > 2000 {
        return Err(Error::Invalid("the URL is too long".into()));
    }
    let parsed = Url::parse(url).map_err(|_| Error::Invalid("not a valid URL".into()))?;
    if cfg.require_https && parsed.scheme() != "https" {
        return Err(Error::Invalid("webhook URLs must use https".into()));
    }
    ssrf::check_url(&parsed, &cfg.policy).map_err(|e| {
        Error::Invalid(e.to_string().replace(
            "this link can't be fetched",
            "this URL can't receive webhooks",
        ))
    })?;
    Ok(parsed.to_string())
}

fn validate_events(events: Vec<String>) -> Result<Vec<String>> {
    let mut out: Vec<String> = Vec::new();
    for e in events {
        let e = e.trim().to_owned();
        if !EVENT_TYPES.iter().any(|(t, _)| *t == e) {
            return Err(Error::Invalid(format!("unknown event {e:?}")));
        }
        if !out.contains(&e) {
            out.push(e);
        }
    }
    if out.is_empty() {
        return Err(Error::Invalid("choose at least one event".into()));
    }
    Ok(out)
}

fn new_secret() -> Result<String> {
    Ok(format!("whsec_{}", random_hex(24)?))
}

async fn admin(db: &Db, viewer: &str, ws: &str) -> Result<()> {
    require_role(db, viewer, ws, Role::Admin).await.map(|_| ())
}

async fn load(db: &Db, id: &str) -> Result<Webhook> {
    sqlx::query_as("SELECT * FROM webhooks WHERE id = $1")
        .bind(id)
        .fetch_optional(db)
        .await?
        .ok_or_else(|| Error::NotFound(format!("webhook {id}")))
}

/// A webhook of a workspace the viewer administers.
pub async fn get(db: &Db, viewer: &str, id: &str) -> Result<Webhook> {
    let w = load(db, id).await?;
    admin(db, viewer, &w.workspace_id)
        .await
        .map_err(|_| Error::NotFound(format!("webhook {id}")))?;
    Ok(w)
}

pub async fn list(db: &Db, viewer: &str, workspace_id: &str) -> Result<Vec<Webhook>> {
    admin(db, viewer, workspace_id).await?;
    Ok(
        sqlx::query_as("SELECT * FROM webhooks WHERE workspace_id = $1 ORDER BY created_at, id")
            .bind(workspace_id)
            .fetch_all(db)
            .await?,
    )
}

/// `createWebhook`: returns the webhook; its secret is shown once.
pub async fn create(
    db: &Db,
    viewer: &str,
    workspace_id: &str,
    input: WebhookInput,
    cfg: &WebhookConfig,
) -> Result<Webhook> {
    admin(db, viewer, workspace_id).await?;
    let url = validate_url(input.url.as_deref().unwrap_or_default(), cfg)?;
    let events = validate_events(input.events.unwrap_or_default())?;
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM webhooks WHERE workspace_id = $1")
        .bind(workspace_id)
        .fetch_one(db)
        .await?;
    if count >= 25 {
        return Err(Error::Invalid("at most 25 webhooks per workspace".into()));
    }
    let w = sqlx::query_as(
        r#"INSERT INTO webhooks (id, workspace_id, created_by, url, description, events, secret, is_enabled)
           VALUES ($1, $2, $3, $4, $5, $6, $7, $8) RETURNING *"#,
    )
    .bind(new_id("0IW"))
    .bind(workspace_id)
    .bind(viewer)
    .bind(url)
    .bind(clip(input.description.as_deref().unwrap_or_default(), 500))
    .bind(&events)
    .bind(new_secret()?)
    .bind(input.is_enabled.unwrap_or(true))
    .fetch_one(db)
    .await?;
    changed();
    Ok(w)
}

/// `updateWebhook`. Saving makes the viewer the creator (whose visibility
/// the webhook follows); enabling resets the failure count.
pub async fn update(
    db: &Db,
    viewer: &str,
    id: &str,
    input: WebhookInput,
    cfg: &WebhookConfig,
) -> Result<Webhook> {
    let cur = get(db, viewer, id).await?;
    let url = match input.url {
        Some(u) => validate_url(&u, cfg)?,
        None => cur.url.clone(),
    };
    let events = match input.events {
        Some(e) => validate_events(e)?,
        None => cur.events.clone(),
    };
    let enable = input.is_enabled.unwrap_or(cur.is_enabled);
    let w = sqlx::query_as(
        r#"UPDATE webhooks SET url = $2, description = $3, events = $4, is_enabled = $5, created_by = $6,
             consecutive_failures = CASE WHEN $5 AND NOT is_enabled THEN 0 ELSE consecutive_failures END,
             disabled_reason = CASE WHEN $5 THEN '' ELSE disabled_reason END,
             updated_at = now()
           WHERE id = $1 RETURNING *"#,
    )
    .bind(id)
    .bind(url)
    .bind(match input.description {
        Some(d) => clip(&d, 500),
        None => cur.description.clone(),
    })
    .bind(&events)
    .bind(enable)
    .bind(viewer)
    .fetch_one(db)
    .await?;
    changed();
    Ok(w)
}

/// `rotateWebhookSecret`: a new secret (shown once).
pub async fn rotate_secret(db: &Db, viewer: &str, id: &str) -> Result<Webhook> {
    get(db, viewer, id).await?;
    let w = sqlx::query_as(
        "UPDATE webhooks SET secret = $2, updated_at = now() WHERE id = $1 RETURNING *",
    )
    .bind(id)
    .bind(new_secret()?)
    .fetch_one(db)
    .await?;
    Ok(w)
}

pub async fn delete(db: &Db, viewer: &str, id: &str) -> Result<Webhook> {
    let w = get(db, viewer, id).await?;
    sqlx::query("DELETE FROM webhooks WHERE id = $1")
        .bind(id)
        .execute(db)
        .await?;
    changed();
    Ok(w)
}

/// The webhook's delivery log, newest first.
pub async fn deliveries(
    db: &Db,
    viewer: &str,
    webhook_id: &str,
    limit: i64,
) -> Result<Vec<Delivery>> {
    get(db, viewer, webhook_id).await?;
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {DELIVERY_COLS} FROM webhook_deliveries WHERE webhook_id = $1 ORDER BY created_at DESC, id DESC LIMIT $2"
    )))
    .bind(webhook_id)
    .bind(limit.clamp(1, 200))
    .fetch_all(db)
    .await?)
}

/// Recent deliveries of all the workspace's webhooks (MCP, admin console).
pub async fn workspace_deliveries(
    db: &Db,
    viewer: &str,
    workspace_id: &str,
    limit: i64,
) -> Result<Vec<Delivery>> {
    admin(db, viewer, workspace_id).await?;
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        r#"SELECT {} FROM webhook_deliveries d JOIN webhooks w ON w.id = d.webhook_id
           WHERE w.workspace_id = $1 ORDER BY d.created_at DESC, d.id DESC LIMIT $2"#,
        DELIVERY_COLS
            .split(", ")
            .map(|c| format!("d.{c}"))
            .collect::<Vec<_>>()
            .join(", ")
    )))
    .bind(workspace_id)
    .bind(limit.clamp(1, 200))
    .fetch_all(db)
    .await?)
}

async fn insert_delivery(
    db: &Db,
    webhook_id: &str,
    event_type: &str,
    dedupe_key: &str,
    payload: &Value,
) -> Result<Option<Delivery>> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        r#"INSERT INTO webhook_deliveries (id, webhook_id, event_type, dedupe_key, payload)
           VALUES ($1, $2, $3, $4, $5)
           ON CONFLICT (webhook_id, dedupe_key) DO NOTHING RETURNING {DELIVERY_COLS}"#
    )))
    .bind(new_id("0ID"))
    .bind(webhook_id)
    .bind(event_type)
    .bind(dedupe_key)
    .bind(payload)
    .fetch_optional(db)
    .await?)
}

/// `redeliverWebhookDelivery`: queue a copy of a delivery (same event id and
/// payload) to be sent now.
pub async fn redeliver(db: &Db, viewer: &str, delivery_id: &str) -> Result<Delivery> {
    let (webhook_id, event_type, payload, key): (String, String, Value, String) = sqlx::query_as(
        "SELECT webhook_id, event_type, payload, dedupe_key FROM webhook_deliveries WHERE id = $1",
    )
    .bind(delivery_id)
    .fetch_optional(db)
    .await?
    .ok_or_else(|| Error::NotFound(format!("delivery {delivery_id}")))?;
    get(db, viewer, &webhook_id)
        .await
        .map_err(|_| Error::NotFound(format!("delivery {delivery_id}")))?;
    let key = format!("{key}#redeliver:{}", new_id(""));
    insert_delivery(db, &webhook_id, &event_type, &key, &payload)
        .await?
        .ok_or_else(|| Error::Internal("could not queue the delivery".into()))
}

/// `sendTestWebhook`: queue a `ping` event.
pub async fn send_test(db: &Db, viewer: &str, webhook_id: &str) -> Result<Delivery> {
    let w = get(db, viewer, webhook_id).await?;
    let key = format!("ping:{}", new_id(""));
    let payload = envelope(&w.workspace_id, PING, &key, json!({ "webhookId": w.id }));
    insert_delivery(db, &w.id, PING, &key, &payload)
        .await?
        .ok_or_else(|| Error::Internal("could not queue the delivery".into()))
}

// ---------------------------------------------------------------------------
// Capture: bus events → deliveries
// ---------------------------------------------------------------------------

/// What an event is about, for the privacy rule.
#[derive(Debug, Clone, PartialEq)]
pub enum Subject {
    Workspace,
    Project(String),
    Task(String),
    /// A trashed task with the projects it was in.
    DeletedTask(String, Vec<String>),
}

/// A webhook event derived from a bus event.
#[derive(Debug, Clone, PartialEq)]
pub struct WebhookEvent {
    pub event_type: &'static str,
    pub dedupe_key: String,
    pub subject: Subject,
    pub data: Value,
}

fn ts(v: &Value, key: &str) -> Option<DateTime<Utc>> {
    v.get(key)
        .and_then(Value::as_str)
        .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
        .map(|d| d.with_timezone(&Utc))
}

fn st<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// The API-shaped task object for payloads.
fn task_data(t: &Value) -> Value {
    json!({
        "id": t.get("id"),
        "name": t.get("name"),
        "completed": t.get("completed"),
        "completedAt": t.get("completedAt"),
        "dueDate": t.get("dueDate"),
        "startDate": t.get("startDate"),
        "assigneeId": t.get("assigneeId"),
        "parentTaskId": t.get("taskParentId"),
        "createdBy": t.get("createdBy"),
        "createdAt": t.get("createdAt"),
        "updatedAt": t.get("updatedAt"),
        "description": t.get("description").map(doc_text),
    })
}

fn project_data(p: &Value) -> Value {
    json!({
        "id": p.get("id"),
        "name": p.get("name"),
        "isPrivate": p.get("isPrivate"),
        "archivedAt": p.get("archivedAt"),
        "dueDate": p.get("dueDate"),
        "createdBy": p.get("createdBy"),
        "createdAt": p.get("createdAt"),
        "updatedAt": p.get("updatedAt"),
    })
}

async fn task_row(db: &Db, task_id: &str) -> Result<Option<Value>> {
    let t: Option<crate::models::Task> = sqlx::query_as("SELECT * FROM tasks WHERE id = $1")
        .bind(task_id)
        .fetch_optional(db)
        .await?;
    Ok(t.map(|t| serde_json::to_value(t).unwrap_or_default()))
}

async fn task_projects(db: &Db, task_id: &str) -> Result<Vec<String>> {
    Ok(sqlx::query_scalar(
        "SELECT DISTINCT project_id FROM project_tasks WHERE task_id = $1 ORDER BY project_id",
    )
    .bind(task_id)
    .fetch_all(db)
    .await?)
}

const RECENT: chrono::TimeDelta = chrono::TimeDelta::minutes(5);

/// The webhook events of a bus event (most produce none).
pub async fn events_for(db: &Db, ev: &Event) -> Result<Vec<WebhookEvent>> {
    let p = &ev.payload;
    let now = Utc::now();
    let mut out = Vec::new();
    match ev.topic.as_str() {
        "projectTaskCreated" | "teammateTaskCreated" => {
            let task_id = st(p, "taskId");
            let Some(task) = task_row(db, task_id).await? else {
                return Ok(out);
            };
            // Adding an existing task to another project is not a creation.
            if ts(&task, "createdAt").is_none_or(|c| now - c > RECENT) {
                return Ok(out);
            }
            let mut data = json!({ "task": task_data(&task) });
            data["projectIds"] = json!(task_projects(db, task_id).await?);
            out.push(WebhookEvent {
                event_type: "task.created",
                dedupe_key: format!("task.created:{task_id}"),
                subject: Subject::Task(task_id.to_owned()),
                data,
            });
        }
        "taskUpdated" => {
            let id = st(p, "id");
            let (Some(created), Some(updated)) = (ts(p, "createdAt"), ts(p, "updatedAt")) else {
                return Ok(out);
            };
            let projects = task_projects(db, id).await?;
            // The broadcast of a new task is `task.created`, not an update.
            if updated - created > chrono::TimeDelta::seconds(2) {
                out.push(WebhookEvent {
                    event_type: "task.updated",
                    dedupe_key: format!("task.updated:{id}:{}", st(p, "updatedAt")),
                    subject: Subject::Task(id.to_owned()),
                    data: json!({ "task": task_data(p), "projectIds": projects }),
                });
            }
            if p.get("completed").and_then(Value::as_bool) == Some(true)
                && let Some(done) = ts(p, "completedAt")
                && now - done < RECENT
            {
                out.push(WebhookEvent {
                    event_type: "task.completed",
                    dedupe_key: format!("task.completed:{id}:{}", st(p, "completedAt")),
                    subject: Subject::Task(id.to_owned()),
                    data: json!({ "task": task_data(p), "projectIds": projects }),
                });
            }
        }
        "taskDeleted" => {
            let deleted = p.get("deletedTask").cloned().unwrap_or_default();
            let task_id = st(&deleted, "taskId").to_owned();
            if task_id.is_empty() {
                return Ok(out);
            }
            let projects: Vec<String> = p
                .get("projectTasks")
                .and_then(Value::as_array)
                .map(|a| a.iter().map(|x| st(x, "projectId").to_owned()).collect())
                .unwrap_or_default();
            let task = task_row(db, &task_id).await?.unwrap_or_default();
            out.push(WebhookEvent {
                event_type: "task.deleted",
                dedupe_key: format!("task.deleted:{task_id}:{}", st(&deleted, "id")),
                subject: Subject::DeletedTask(task_id.clone(), projects.clone()),
                data: json!({ "task": task_data(&task), "projectIds": projects }),
            });
        }
        "taskFeedCreated" => {
            if p.get("isFirst").and_then(Value::as_bool) == Some(true) {
                return Ok(out);
            }
            let task_id = st(p, "taskId");
            out.push(WebhookEvent {
                event_type: "comment.added",
                dedupe_key: format!("comment.added:{}", st(p, "id")),
                subject: Subject::Task(task_id.to_owned()),
                data: json!({
                    "comment": {
                        "id": p.get("id"),
                        "taskId": task_id,
                        "authorId": p.get("teammateId"),
                        "text": p.get("description").map(doc_text),
                        "createdAt": p.get("createdAt"),
                    },
                    "projectIds": task_projects(db, task_id).await?,
                }),
            });
        }
        "projectUpdated" => {
            let id = st(p, "id");
            let (Some(created), Some(updated)) = (ts(p, "createdAt"), ts(p, "updatedAt")) else {
                return Ok(out);
            };
            let fresh = updated - created < chrono::TimeDelta::seconds(2);
            out.push(if fresh {
                WebhookEvent {
                    event_type: "project.created",
                    dedupe_key: format!("project.created:{id}"),
                    subject: Subject::Project(id.to_owned()),
                    data: json!({ "project": project_data(p) }),
                }
            } else {
                WebhookEvent {
                    event_type: "project.updated",
                    dedupe_key: format!("project.updated:{id}:{}", st(p, "updatedAt")),
                    subject: Subject::Project(id.to_owned()),
                    data: json!({ "project": project_data(p) }),
                }
            });
        }
        "workspaceMembersChanged" if st(p, "kind") == "JOINED" => {
            let member = p.get("member").cloned().unwrap_or_default();
            out.push(WebhookEvent {
                event_type: "member.joined",
                dedupe_key: format!(
                    "member.joined:{}",
                    sha256_hex(serde_json::to_string(p).unwrap_or_default().as_bytes())
                ),
                subject: Subject::Workspace,
                data: json!({
                    "member": {
                        "teammateId": p.get("teammateId"),
                        "name": member.get("name"),
                        "email": member.get("email"),
                        "role": member.get("role"),
                    }
                }),
            });
        }
        t if t == FORM_SUBMITTED => {
            out.push(WebhookEvent {
                event_type: "form.submitted",
                dedupe_key: format!("form.submitted:{}", st(p, "submissionId")),
                subject: Subject::Project(st(p, "projectId").to_owned()),
                data: json!({
                    "formId": p.get("formId"),
                    "formTitle": p.get("formTitle"),
                    "projectId": p.get("projectId"),
                    "submissionId": p.get("submissionId"),
                    "taskId": p.get("taskId"),
                    "submitterEmail": p.get("submitterEmail"),
                }),
            });
        }
        _ => {}
    }
    Ok(out)
}

/// Whether `teammate` may see the subject (the privacy rule).
pub async fn may_see(db: &Db, teammate: &str, subject: &Subject) -> Result<bool> {
    Ok(match subject {
        Subject::Workspace => true,
        Subject::Project(p) => {
            sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM projects WHERE id = $1) AND planio_project_visible($1::text, $2::text)",
            )
            .bind(p)
            .bind(teammate)
            .fetch_one(db)
            .await?
        }
        Subject::Task(t) => crate::repo::planning::task_visible(db, teammate, t).await?,
        Subject::DeletedTask(t, projects) => {
            if projects.is_empty() {
                crate::repo::planning::task_visible(db, teammate, t).await?
            } else {
                sqlx::query_scalar::<_, Option<bool>>(
                    "SELECT bool_or(planio_project_visible(p, $2::text)) FROM unnest($1::text[]) AS p",
                )
                .bind(projects)
                .bind(teammate)
                .fetch_one(db)
                .await?
                .unwrap_or(false)
            }
        }
    })
}

/// The JSON body of a webhook event.
pub fn envelope(workspace_id: &str, event_type: &str, dedupe_key: &str, data: Value) -> Value {
    json!({
        "id": format!("evt_{}", &sha256_hex(format!("{workspace_id}:{dedupe_key}").as_bytes())[..24]),
        "type": event_type,
        "createdAt": Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        "workspaceId": workspace_id,
        "data": data,
    })
}

/// Enqueue deliveries for one bus event. Returns the new deliveries.
pub async fn capture(db: &Db, ev: &Event) -> Result<Vec<Delivery>> {
    if ev.workspace_id.is_empty() {
        return Ok(vec![]);
    }
    let hooks: Vec<Webhook> =
        sqlx::query_as("SELECT * FROM webhooks WHERE workspace_id = $1 AND is_enabled ORDER BY id")
            .bind(&ev.workspace_id)
            .fetch_all(db)
            .await?;
    if hooks.is_empty() {
        return Ok(vec![]);
    }
    let events = events_for(db, ev).await?;
    let mut out = Vec::new();
    for we in &events {
        let payload = envelope(
            &ev.workspace_id,
            we.event_type,
            &we.dedupe_key,
            we.data.clone(),
        );
        for h in hooks
            .iter()
            .filter(|h| h.events.iter().any(|e| e == we.event_type))
        {
            let creator_admin = role_of(db, &h.created_by, &h.workspace_id)
                .await?
                .is_some_and(Role::is_admin);
            if !creator_admin || !may_see(db, &h.created_by, &we.subject).await? {
                continue;
            }
            if let Some(d) =
                insert_delivery(db, &h.id, we.event_type, &we.dedupe_key, &payload).await?
            {
                out.push(d);
            }
        }
    }
    Ok(out)
}

/// Workspaces with enabled webhooks (cache for the capture loop).
async fn hooked_workspaces(db: &Db) -> Result<HashSet<String>> {
    let rows: Vec<String> =
        sqlx::query_scalar("SELECT DISTINCT workspace_id FROM webhooks WHERE is_enabled")
            .fetch_all(db)
            .await?;
    Ok(rows.into_iter().collect())
}

// ---------------------------------------------------------------------------
// Delivery
// ---------------------------------------------------------------------------

struct Attempt {
    code: Option<i32>,
    body: String,
    latency_ms: i32,
    error: String,
}

impl Attempt {
    fn ok(&self) -> bool {
        self.code.is_some_and(|c| (200..300).contains(&c))
    }
}

async fn send(cfg: &WebhookConfig, hook: &Webhook, d: &Delivery) -> Attempt {
    let started = Instant::now();
    let fail = |error: String, started: Instant| Attempt {
        code: None,
        body: String::new(),
        latency_ms: started.elapsed().as_millis().min(i32::MAX as u128) as i32,
        error,
    };
    let url = match Url::parse(&hook.url) {
        Ok(u) => u,
        Err(_) => return fail("invalid URL".into(), started),
    };
    if cfg.require_https && url.scheme() != "https" {
        return fail("webhook URLs must use https".into(), started);
    }
    if let Err(e) = ssrf::check_url(&url, &cfg.policy) {
        return fail(e.to_string(), started);
    }
    let client = match ssrf::guarded_client(&cfg.policy, cfg.timeout) {
        Ok(c) => c,
        Err(e) => return fail(e.to_string(), started),
    };
    let body = serde_json::to_vec(&d.payload).unwrap_or_default();
    let now = Utc::now().timestamp();
    let res = client
        .post(url)
        .header("content-type", "application/json")
        .header("user-agent", "Planio-Webhooks/1.0")
        .header("x-planio-event", &d.event_type)
        .header("x-planio-delivery", &d.id)
        .header("x-planio-webhook", &hook.id)
        .header(
            "x-planio-signature",
            signature_header(&hook.secret, now, &body),
        )
        .body(body)
        .send()
        .await;
    match res {
        Ok(r) => {
            let code = r.status().as_u16() as i32;
            let text = r.text().await.unwrap_or_default();
            Attempt {
                code: Some(code),
                body: text.chars().take(2000).collect(),
                latency_ms: started.elapsed().as_millis().min(i32::MAX as u128) as i32,
                error: if (200..300).contains(&code) {
                    String::new()
                } else {
                    format!("the endpoint answered {code}")
                },
            }
        }
        Err(e) => {
            let mut msg = e.to_string();
            let mut src = std::error::Error::source(&e);
            while let Some(s) = src {
                msg = format!("{msg}: {s}");
                src = s.source();
            }
            fail(msg, started)
        }
    }
}

/// Send the deliveries that are due at `now` (at most `batch`); returns how
/// many were attempted. Safe to run on several instances at once.
pub async fn deliver_due(
    db: &Db,
    cfg: &WebhookConfig,
    now: DateTime<Utc>,
    batch: i64,
) -> Result<usize> {
    let claimed: Vec<Delivery> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        r#"UPDATE webhook_deliveries SET status = 'sending', attempts = attempts + 1,
             locked_until = $1 + interval '2 minutes'
           WHERE id IN (
             SELECT id FROM webhook_deliveries
             WHERE (status = 'pending' AND next_attempt_at <= $1)
                OR (status = 'sending' AND locked_until < $1)
             ORDER BY next_attempt_at, id
             LIMIT $2 FOR UPDATE SKIP LOCKED)
           RETURNING {DELIVERY_COLS}"#
    )))
    .bind(now)
    .bind(batch)
    .fetch_all(db)
    .await?;
    let n = claimed.len();
    let jobs = claimed.into_iter().map(|d| async move {
        if let Err(e) = attempt(db, cfg, now, d).await {
            tracing::warn!(error = %e, "webhook delivery bookkeeping failed");
        }
    });
    futures::future::join_all(jobs).await;
    Ok(n)
}

async fn attempt(db: &Db, cfg: &WebhookConfig, now: DateTime<Utc>, d: Delivery) -> Result<()> {
    let hook: Option<Webhook> = sqlx::query_as("SELECT * FROM webhooks WHERE id = $1")
        .bind(&d.webhook_id)
        .fetch_optional(db)
        .await?;
    let Some(hook) = hook else { return Ok(()) };
    if !hook.is_enabled {
        sqlx::query(
            "UPDATE webhook_deliveries SET status = 'failed', locked_until = NULL, error = 'the webhook is disabled' WHERE id = $1",
        )
        .bind(&d.id)
        .execute(db)
        .await?;
        return Ok(());
    }
    let a = send(cfg, &hook, &d).await;
    if a.ok() {
        sqlx::query(
            r#"UPDATE webhook_deliveries SET status = 'succeeded', locked_until = NULL, response_code = $2,
                 response_body = $3, latency_ms = $4, error = '', delivered_at = now()
               WHERE id = $1"#,
        )
        .bind(&d.id)
        .bind(a.code)
        .bind(&a.body)
        .bind(a.latency_ms)
        .execute(db)
        .await?;
        sqlx::query("UPDATE webhooks SET consecutive_failures = 0 WHERE id = $1")
            .bind(&hook.id)
            .execute(db)
            .await?;
        return Ok(());
    }
    let last = d.attempts >= cfg.max_attempts;
    let next = now
        + chrono::Duration::from_std(backoff(cfg.retry_base, d.attempts))
            .unwrap_or(chrono::Duration::hours(6));
    sqlx::query(
        r#"UPDATE webhook_deliveries SET status = $2, locked_until = NULL, next_attempt_at = $3,
             response_code = $4, response_body = $5, latency_ms = $6, error = $7
           WHERE id = $1"#,
    )
    .bind(&d.id)
    .bind(if last { "failed" } else { "pending" })
    .bind(next)
    .bind(a.code)
    .bind(&a.body)
    .bind(a.latency_ms)
    .bind(&a.error)
    .execute(db)
    .await?;
    let failures: i32 = sqlx::query_scalar(
        "UPDATE webhooks SET consecutive_failures = consecutive_failures + 1 WHERE id = $1 RETURNING consecutive_failures",
    )
    .bind(&hook.id)
    .fetch_one(db)
    .await?;
    if failures >= cfg.auto_disable_after {
        sqlx::query(
            r#"UPDATE webhooks SET is_enabled = false, updated_at = now(),
                 disabled_reason = $2 WHERE id = $1 AND is_enabled"#,
        )
        .bind(&hook.id)
        .bind(format!(
            "Disabled after {failures} failed delivery attempts in a row (last: {})",
            a.error
        ))
        .execute(db)
        .await?;
        changed();
    }
    Ok(())
}

/// Delete delivery logs older than `days`.
pub async fn prune(db: &Db, days: i32) -> Result<u64> {
    Ok(sqlx::query(
        "DELETE FROM webhook_deliveries WHERE created_at < now() - make_interval(days => $1) AND status IN ('succeeded', 'failed')",
    )
    .bind(days)
    .execute(db)
    .await?
    .rows_affected())
}

/// Background work: enqueue deliveries from the bus and send them. Call once
/// per server instance.
pub fn spawn_worker(db: Db, bus: EventBus, cfg: WebhookConfig) {
    let capture_db = db.clone();
    tokio::spawn(async move {
        let mut rx = bus.subscribe();
        let mut cache: Option<(HashSet<String>, u64, Instant)> = None;
        loop {
            let ev = match rx.recv().await {
                Ok(ev) => ev,
                Err(tokio::sync::broadcast::error::RecvError::Lagged(n)) => {
                    tracing::warn!(skipped = n, "webhook capture lagged behind the event bus");
                    continue;
                }
                Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
            };
            let generation = GENERATION.load(Ordering::Relaxed);
            let stale = cache.as_ref().is_none_or(|(_, g, at)| {
                *g != generation || at.elapsed() > Duration::from_secs(30)
            });
            if stale {
                match hooked_workspaces(&capture_db).await {
                    Ok(set) => cache = Some((set, generation, Instant::now())),
                    Err(e) => {
                        tracing::warn!(error = %e, "webhook capture: listing webhooks failed")
                    }
                }
            }
            if cache
                .as_ref()
                .is_some_and(|(set, _, _)| !set.contains(&ev.workspace_id))
            {
                continue;
            }
            if let Err(e) = capture(&capture_db, &ev).await {
                tracing::warn!(error = %e, topic = %ev.topic, "webhook capture failed");
            }
        }
    });
    tokio::spawn(async move {
        let mut last_prune = Instant::now() - Duration::from_secs(86_400);
        loop {
            match deliver_due(&db, &cfg, Utc::now(), 20).await {
                Ok(20) => continue,
                Ok(_) => {}
                Err(e) => tracing::warn!(error = %e, "webhook delivery failed"),
            }
            if last_prune.elapsed() > Duration::from_secs(3600) {
                last_prune = Instant::now();
                // One instance prunes at a time.
                let locked: bool = sqlx::query_scalar("SELECT pg_try_advisory_lock(72015001)")
                    .fetch_one(&db)
                    .await
                    .unwrap_or(false);
                if locked {
                    let _ = prune(&db, 30).await;
                    let _ = sqlx::query("SELECT pg_advisory_unlock(72015001)")
                        .execute(&db)
                        .await;
                }
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signatures() {
        let body = br#"{"type":"ping"}"#;
        let h = signature_header("whsec_abc", 1_700_000_000, body);
        assert!(h.starts_with("t=1700000000,v1="));
        let tol = Duration::from_secs(300);
        assert!(verify_signature("whsec_abc", &h, body, 1_700_000_100, tol));
        assert!(!verify_signature("whsec_abd", &h, body, 1_700_000_100, tol));
        assert!(!verify_signature(
            "whsec_abc",
            &h,
            b"{}",
            1_700_000_100,
            tol
        ));
        assert!(
            !verify_signature("whsec_abc", &h, body, 1_700_001_000, tol),
            "too old"
        );
        assert!(!verify_signature(
            "whsec_abc",
            "garbage",
            body,
            1_700_000_000,
            tol
        ));
        // Known vector: HMAC-SHA256("key", "1.{}").
        assert_eq!(
            sign("key", 1, b"{}"),
            "1ba6b8171186efc613e8bcc0cbdab2748f24984d7c5a84faa2637afa0e40d224"
        );
    }

    #[test]
    fn backoff_doubles_and_caps() {
        let b = Duration::from_secs(30);
        assert_eq!(backoff(b, 1), Duration::from_secs(30));
        assert_eq!(backoff(b, 2), Duration::from_secs(60));
        assert_eq!(backoff(b, 4), Duration::from_secs(240));
        assert_eq!(backoff(b, 30), Duration::from_secs(6 * 3600));
    }

    #[test]
    fn urls() {
        let cfg = WebhookConfig::default();
        assert!(validate_url("https://example.com/hook", &cfg).is_ok());
        assert!(validate_url("http://127.0.0.1:8080/hook", &cfg).is_err());
        assert!(validate_url("http://localhost:8080/hook", &cfg).is_err());
        assert!(validate_url("http://169.254.169.254/latest", &cfg).is_err());
        assert!(validate_url("ftp://example.com", &cfg).is_err());
        let prod = WebhookConfig {
            require_https: true,
            ..WebhookConfig::default()
        };
        assert!(validate_url("http://example.com/hook", &prod).is_err());
        let dev = WebhookConfig {
            policy: allow_all(),
            ..WebhookConfig::default()
        };
        assert!(validate_url("http://127.0.0.1:8080/hook", &dev).is_ok());
    }

    #[test]
    fn event_types_validate() {
        assert!(
            validate_events(vec!["task.created".into(), "task.created".into()])
                .unwrap()
                .len()
                == 1
        );
        assert!(validate_events(vec!["task.exploded".into()]).is_err());
        assert!(validate_events(vec![]).is_err());
    }
}
