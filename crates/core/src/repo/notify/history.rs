//! Per-task change history ("who changed what and when").
//!
//! Recorded by triggers on `tasks`, `project_tasks`, `task_tags` and
//! `deleted_tasks` (migration `0011`), so every write path is covered; the
//! actor is the request's teammate ([`crate::db::with_actor`]). Bursts of
//! changes to the same field by the same person within 5 minutes are one entry.
//!
//! Other areas add their own fields through [`record`] (or the SQL function
//! `planio_record_task_change` from a trigger), e.g. custom field values.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::{Result, db::Db, repo::planning::ensure_task_visible};

/// One `task_history` row. `old_value` / `new_value` depend on `field`:
/// strings (`name`, `description` as plain text, `kind`), booleans
/// (`completed`), timestamps (`startDate`), `{dueDate, dueTime}`, references
/// `{id, name}` (`assignee`, `priority`, `parent`, `tag`) and
/// `{id, name, sectionId, sectionName}` (`project`, `section`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct HistoryEntry {
    pub id: String,
    pub task_id: String,
    pub actor_id: Option<String>,
    pub field: String,
    pub old_value: Option<serde_json::Value>,
    pub new_value: Option<serde_json::Value>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// The task's history, oldest first. `NotFound` when the viewer may not see the task.
pub async fn list(db: &Db, viewer: &str, task_id: &str) -> Result<Vec<HistoryEntry>> {
    ensure_task_visible(db, viewer, task_id).await?;
    let exists: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM tasks WHERE id = $1)")
        .bind(task_id)
        .fetch_one(db)
        .await?;
    if !exists {
        return Err(crate::Error::NotFound(format!("tasks {task_id}")));
    }
    Ok(sqlx::query_as(
        "SELECT * FROM task_history WHERE task_id = $1 ORDER BY created_at, id LIMIT 1000",
    )
    .bind(task_id)
    .fetch_all(db)
    .await?)
}

/// Record a change from Rust code (generic hook for fields that live outside
/// `tasks`). Coalesces like the triggers. Runs on the given connection so it can
/// join the caller's transaction.
pub async fn record(
    conn: &mut sqlx::PgConnection,
    task_id: &str,
    field: &str,
    old: Option<serde_json::Value>,
    new: Option<serde_json::Value>,
) -> Result<()> {
    sqlx::query("SELECT planio_record_task_change($1, $2, $3, $4)")
        .bind(task_id)
        .bind(field)
        .bind(old)
        .bind(new)
        .execute(conn)
        .await?;
    Ok(())
}
