//! "Remind me" on a task: at `remind_at` the scheduler turns the reminder into a
//! `reminder` notification (and an email, per preferences), exactly once
//! (`planio_fire_reminders`). Reminders are private to the teammate who set them.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::{
    Error, Result,
    db::Db,
    id::new_id,
    repo::{planning::ensure_task_visible, util::ensure_member},
};

/// One `task_reminders` row.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Reminder {
    pub id: String,
    pub task_id: String,
    pub teammate_id: String,
    pub workspace_id: String,
    pub remind_at: DateTime<Utc>,
    pub note: String,
    pub fired_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

/// At most this many pending reminders per teammate and task.
pub const MAX_PER_TASK: i64 = 20;

/// Set a reminder on a task the viewer can see in the workspace.
pub async fn create(
    db: &Db,
    viewer: &str,
    workspace_id: &str,
    task_id: &str,
    remind_at: DateTime<Utc>,
    note: &str,
) -> Result<Reminder> {
    ensure_member(db, viewer, workspace_id).await?;
    ensure_task_visible(db, viewer, task_id).await?;
    match super::task_workspace(db, task_id).await? {
        Some(w) if w == workspace_id => {}
        Some(_) => return Err(Error::Forbidden),
        None => return Err(Error::NotFound(format!("tasks {task_id}"))),
    }
    if remind_at < Utc::now() - chrono::Duration::minutes(1) {
        return Err(Error::Invalid("the reminder time is in the past".into()));
    }
    if note.chars().count() > 500 {
        return Err(Error::Invalid(
            "the note is too long (500 characters max)".into(),
        ));
    }
    let pending: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM task_reminders WHERE teammate_id = $1 AND task_id = $2 AND fired_at IS NULL",
    )
    .bind(viewer)
    .bind(task_id)
    .fetch_one(db)
    .await?;
    if pending >= MAX_PER_TASK {
        return Err(Error::Invalid("too many reminders on this task".into()));
    }
    Ok(sqlx::query_as(
        r#"INSERT INTO task_reminders (id, task_id, teammate_id, workspace_id, remind_at, note)
           VALUES ($1, $2, $3, $4, $5, $6) RETURNING *"#,
    )
    .bind(new_id("0NB"))
    .bind(task_id)
    .bind(viewer)
    .bind(workspace_id)
    .bind(remind_at)
    .bind(note.trim())
    .fetch_one(db)
    .await?)
}

/// Cancel one of the viewer's reminders. Returns the removed reminder.
pub async fn delete(db: &Db, viewer: &str, id: &str) -> Result<Reminder> {
    sqlx::query_as("DELETE FROM task_reminders WHERE id = $1 AND teammate_id = $2 RETURNING *")
        .bind(id)
        .bind(viewer)
        .fetch_optional(db)
        .await?
        .ok_or_else(|| Error::NotFound(format!("task_reminders {id}")))
}

/// The viewer's pending reminders: on one task, or in a workspace (soonest first).
pub async fn pending(
    db: &Db,
    viewer: &str,
    task_id: Option<&str>,
    workspace_id: Option<&str>,
) -> Result<Vec<Reminder>> {
    Ok(sqlx::query_as(
        r#"SELECT * FROM task_reminders
           WHERE teammate_id = $1 AND fired_at IS NULL
             AND ($2::text IS NULL OR task_id = $2)
             AND ($3::text IS NULL OR workspace_id = $3)
             AND planio_task_visible(task_id, $1)
           ORDER BY remind_at, id"#,
    )
    .bind(viewer)
    .bind(task_id)
    .bind(workspace_id)
    .fetch_all(db)
    .await?)
}
