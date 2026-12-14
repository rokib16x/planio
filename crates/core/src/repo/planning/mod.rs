//! Planning business logic: the project timeline and dashboard, project
//! privacy, archive, trash and duplication, exports and the iCalendar feed,
//! status updates, briefs and links, and task actions (dates, kinds,
//! dependencies, duplicate, follow-up, make a subtask, convert to a project,
//! merge).
//!
//! Every write checks workspace membership and privacy
//! ([`privacy::ensure_project_writable`] / [`privacy::ensure_task_writable`])
//! and runs in one transaction; resolvers broadcast the result.

pub mod export;
pub mod ical;
pub mod my_tasks;
pub mod privacy;
pub mod projects;
pub mod tasks;
pub mod text;
pub mod views;

pub use privacy::*;

use crate::{Error, Result, db::Db};

/// Days a trashed project stays restorable before [`projects::purge_deleted`]
/// removes it for good.
pub const TRASH_DAYS: i64 = 30;

/// The project's workspace; the viewer must be a member and may see it.
pub async fn project_access(db: &Db, viewer: &str, project_id: &str) -> Result<String> {
    let ws: Option<String> = sqlx::query_scalar("SELECT workspace_id FROM projects WHERE id = $1")
        .bind(project_id)
        .fetch_optional(db)
        .await?;
    let ws = ws.ok_or_else(|| Error::NotFound(format!("projects {project_id}")))?;
    super::util::ensure_member(db, viewer, &ws).await?;
    ensure_project_visible(db, viewer, project_id).await?;
    Ok(ws)
}

/// [`project_access`] for a change: the project must not be archived either.
pub async fn project_write_access(db: &Db, viewer: &str, project_id: &str) -> Result<String> {
    let ws = project_access(db, viewer, project_id).await?;
    ensure_project_writable(db, viewer, project_id).await?;
    Ok(ws)
}

/// The workspace of a task the viewer may change (see
/// [`super::tasks::ensure_task_access`]); `workspace_id` is the caller's.
pub async fn task_write_access(
    db: &Db,
    viewer: &str,
    task_id: &str,
    workspace_id: &str,
) -> Result<()> {
    let exists: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM tasks WHERE id = $1)")
        .bind(task_id)
        .fetch_one(db)
        .await?;
    if !exists {
        return Err(Error::NotFound(format!("tasks {task_id}")));
    }
    super::tasks::ensure_task_access(db, viewer, task_id, workspace_id).await
}

/// A random URL-safe secret (64 hex characters).
pub(crate) fn random_token() -> Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| Error::Internal(format!("rng: {e}")))?;
    Ok(hex::encode(bytes))
}
