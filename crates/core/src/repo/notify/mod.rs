//! Notifications: per-recipient Inbox entries (migration `0011_notifications.sql`).
//!
//! Notifications are *created* by database triggers (see the migration's
//! header): every write path produces them, the actor comes from
//! [`crate::db::with_actor`], and privacy, preferences, mutes and coalescing
//! are applied in `planio_notify`. This module reads them and changes their
//! read / archived state, and holds the other parts of the area:
//!
//! - [`mutes`]: "Mute this task / project";
//! - [`reminders`]: "Remind me" on a task;
//! - [`history`]: the per-task change history;
//! - [`jobs`]: the scheduler's database work (due alerts, reminders, the email outbox);
//! - [`email`]: email templates (instant and digest) and the signed
//!   one-click unsubscribe tokens.
//!
//! Every read re-checks visibility (`planio_task_visible` /
//! `planio_project_visible`): an entry about a task the recipient can no longer
//! see is not listed or counted.

pub mod email;
pub mod history;
pub mod jobs;
pub mod mutes;
pub mod reminders;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::{Result, db::Db, repo::util::ensure_member};

/// Every notification kind (`notifications.kind`).
pub const KINDS: &[&str] = &[
    "assigned",
    "unassigned",
    "mentioned",
    "commented",
    "liked",
    "completed",
    "due_date_changed",
    "collaborator_added",
    "project_added",
    "invite_accepted",
    "due_soon",
    "overdue",
    "status_update",
    "task_added",
    "reminder",
];

/// The preference category of a kind (keys of `InboxNotifications`, see
/// `planio_notify_category` in the migration).
pub fn category(kind: &str) -> &'static str {
    match kind {
        "assigned" | "unassigned" => "assigned",
        "mentioned" => "mentions",
        "commented" => "comments",
        "liked" => "likes",
        "completed" | "due_date_changed" => "taskUpdates",
        "collaborator_added" | "project_added" | "invite_accepted" => "membership",
        "due_soon" | "overdue" => "dueSoon",
        "status_update" | "task_added" => "projectUpdates",
        "reminder" => "reminders",
        _ => "other",
    }
}

/// One `notifications` row.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Notification {
    pub id: String,
    pub workspace_id: String,
    pub recipient_id: String,
    pub actor_id: Option<String>,
    pub kind: String,
    pub task_id: Option<String>,
    pub project_id: Option<String>,
    pub task_feed_id: Option<String>,
    pub message_id: Option<String>,
    pub data: serde_json::Value,
    pub coalesce_key: String,
    pub event_count: i32,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub read_at: Option<DateTime<Utc>>,
    pub archived_at: Option<DateTime<Utc>>,
    pub email_state: String,
    pub email_attempts: i32,
    pub email_next_at: DateTime<Utc>,
    pub emailed_at: Option<DateTime<Utc>>,
}

/// Rows the viewer may still see: their own, and the task / project visible.
const VISIBLE: &str = r#"n.recipient_id = $1
  AND (n.task_id IS NULL OR planio_task_visible(n.task_id, $1))
  AND (n.project_id IS NULL OR planio_project_visible(n.project_id, $1))"#;

/// Filter of [`list`].
#[derive(Debug, Clone, Default)]
pub struct ListFilter {
    /// Archived entries (the Archive tab) instead of the Inbox.
    pub archived: bool,
    pub unread_only: bool,
    /// Only these kinds (empty: all).
    pub kinds: Vec<String>,
    /// At most this many (default 200, max 500).
    pub limit: Option<i64>,
    /// Entries updated before this time (paging).
    pub before: Option<DateTime<Utc>>,
}

/// The viewer's notifications in a workspace, most recently updated first.
pub async fn list(
    db: &Db,
    viewer: &str,
    workspace_id: &str,
    filter: &ListFilter,
) -> Result<Vec<Notification>> {
    ensure_member(db, viewer, workspace_id).await?;
    let sql = format!(
        r#"SELECT n.* FROM notifications n
           WHERE {VISIBLE} AND n.workspace_id = $2
             AND (n.archived_at IS NOT NULL) = $3
             AND (NOT $4 OR n.read_at IS NULL)
             AND (cardinality($5::text[]) = 0 OR n.kind = ANY($5))
             AND ($6::timestamptz IS NULL OR n.updated_at < $6)
           ORDER BY n.updated_at DESC, n.id DESC
           LIMIT $7"#
    );
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(viewer)
        .bind(workspace_id)
        .bind(filter.archived)
        .bind(filter.unread_only)
        .bind(&filter.kinds)
        .bind(filter.before)
        .bind(filter.limit.unwrap_or(200).clamp(1, 500))
        .fetch_all(db)
        .await?)
}

/// One notification of the viewer (`None` when not theirs or no longer visible).
pub async fn get(db: &Db, viewer: &str, id: &str) -> Result<Option<Notification>> {
    let sql = format!("SELECT n.* FROM notifications n WHERE {VISIBLE} AND n.id = $2");
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(viewer)
        .bind(id)
        .fetch_optional(db)
        .await?)
}

/// A notification by id, for the server's live delivery (no viewer check).
pub async fn by_id(db: &Db, id: &str) -> Result<Option<Notification>> {
    Ok(sqlx::query_as("SELECT * FROM notifications WHERE id = $1")
        .bind(id)
        .fetch_optional(db)
        .await?)
}

/// Unread, unarchived entries of the viewer: in one workspace, or in all of
/// their workspaces (`None`).
pub async fn unread_count(db: &Db, viewer: &str, workspace_id: Option<&str>) -> Result<i64> {
    let sql = format!(
        r#"SELECT count(*) FROM notifications n
           WHERE {VISIBLE} AND n.read_at IS NULL AND n.archived_at IS NULL
             AND ($2::text IS NULL OR n.workspace_id = $2)
             AND EXISTS (SELECT 1 FROM workspace_teammates w
                         WHERE w.workspace_id = n.workspace_id AND w.teammate_id = $1)"#
    );
    Ok(sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
        .bind(viewer)
        .bind(workspace_id)
        .fetch_one(db)
        .await?)
}

/// Mark entries read (or unread). `ids: None` marks every unread entry of the
/// workspace read. Ids that are not the viewer's are ignored. Returns the ids changed.
pub async fn set_read(
    db: &Db,
    viewer: &str,
    workspace_id: &str,
    ids: Option<&[String]>,
    read: bool,
) -> Result<Vec<String>> {
    ensure_member(db, viewer, workspace_id).await?;
    let all = ids.is_none();
    let ids = ids.unwrap_or_default();
    Ok(sqlx::query_scalar(
        r#"UPDATE notifications SET read_at = CASE WHEN $4 THEN now() END
           WHERE recipient_id = $1 AND workspace_id = $2
             AND ($3 OR id = ANY($5))
             AND (read_at IS NULL) = $4
             AND ($4 OR NOT $3)
           RETURNING id"#,
    )
    .bind(viewer)
    .bind(workspace_id)
    .bind(all)
    .bind(read)
    .bind(ids)
    .fetch_all(db)
    .await?)
}

/// Archive (or unarchive) entries. `ids: None` archives every Inbox entry of
/// the workspace ("Archive all"). Archiving also marks them read. Returns the ids changed.
pub async fn set_archived(
    db: &Db,
    viewer: &str,
    workspace_id: &str,
    ids: Option<&[String]>,
    archived: bool,
) -> Result<Vec<String>> {
    ensure_member(db, viewer, workspace_id).await?;
    let all = ids.is_none();
    let ids = ids.unwrap_or_default();
    Ok(sqlx::query_scalar(
        r#"UPDATE notifications SET
             archived_at = CASE WHEN $4 THEN now() END,
             read_at = CASE WHEN $4 THEN coalesce(read_at, now()) ELSE read_at END,
             updated_at = CASE WHEN $4 THEN updated_at ELSE now() END
           WHERE recipient_id = $1 AND workspace_id = $2
             AND ($3 OR id = ANY($5))
             AND (archived_at IS NULL) = $4
             AND ($4 OR NOT $3)
           RETURNING id"#,
    )
    .bind(viewer)
    .bind(workspace_id)
    .bind(all)
    .bind(archived)
    .bind(ids)
    .fetch_all(db)
    .await?)
}

/// The workspace a task belongs to (`planio_task_workspace`).
pub async fn task_workspace(db: &Db, task_id: &str) -> Result<Option<String>> {
    Ok(sqlx::query_scalar("SELECT planio_task_workspace($1)")
        .bind(task_id)
        .fetch_one(db)
        .await?)
}
