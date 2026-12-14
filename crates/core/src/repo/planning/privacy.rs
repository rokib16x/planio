//! Project privacy and read-only (archived) checks, shared by every domain.
//!
//! The rules live in SQL (`planio_project_hidden`, `planio_task_visible`,
//! migrations/0008_planning.sql) so queries, the generated API and these
//! checks agree. A hidden project or task is reported as `NotFound`, so its
//! existence does not leak; a write to an archived project is `Forbidden`.

use crate::{Error, Result, db::Db};

/// Whether the viewer may see the project (false for trashed projects and for
/// private projects they are not a member of; true for unknown ids).
pub async fn project_visible(db: &Db, viewer: &str, project_id: &str) -> Result<bool> {
    Ok(
        sqlx::query_scalar("SELECT planio_project_visible($1::text, $2::text)")
            .bind(project_id)
            .bind(viewer)
            .fetch_one(db)
            .await?,
    )
}

/// Whether the viewer may see the task (see migrations/0008_planning.sql).
pub async fn task_visible(db: &Db, viewer: &str, task_id: &str) -> Result<bool> {
    Ok(
        sqlx::query_scalar("SELECT planio_task_visible($1::text, $2::text)")
            .bind(task_id)
            .bind(viewer)
            .fetch_one(db)
            .await?,
    )
}

/// `NotFound` unless the project exists and the viewer may see it.
pub async fn ensure_project_visible(db: &Db, viewer: &str, project_id: &str) -> Result<()> {
    let ok: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM projects WHERE id = $1) AND planio_project_visible($1::text, $2::text)",
    )
    .bind(project_id)
    .bind(viewer)
    .fetch_one(db)
    .await?;
    if ok {
        Ok(())
    } else {
        Err(Error::NotFound(format!("projects {project_id}")))
    }
}

/// [`ensure_project_visible`], and the project is not archived (`Forbidden`).
pub async fn ensure_project_writable(db: &Db, viewer: &str, project_id: &str) -> Result<()> {
    ensure_project_visible(db, viewer, project_id).await?;
    let archived: bool =
        sqlx::query_scalar("SELECT archived_at IS NOT NULL FROM projects WHERE id = $1")
            .bind(project_id)
            .fetch_one(db)
            .await?;
    if archived {
        Err(Error::Forbidden)
    } else {
        Ok(())
    }
}

/// `NotFound` when the task exists and the viewer may not see it.
pub async fn ensure_task_visible(db: &Db, viewer: &str, task_id: &str) -> Result<()> {
    if task_visible(db, viewer, task_id).await? {
        Ok(())
    } else {
        Err(Error::NotFound(format!("tasks {task_id}")))
    }
}

/// [`ensure_task_visible`], and the task is not read-only: a task placed in
/// projects that are all archived cannot be changed (`Forbidden`).
pub async fn ensure_task_writable(db: &Db, viewer: &str, task_id: &str) -> Result<()> {
    ensure_task_visible(db, viewer, task_id).await?;
    let read_only: bool = sqlx::query_scalar(
        r#"SELECT EXISTS (SELECT 1 FROM project_tasks WHERE task_id = $1)
              AND NOT EXISTS (SELECT 1 FROM project_tasks pt JOIN projects p ON p.id = pt.project_id
                              WHERE pt.task_id = $1 AND p.archived_at IS NULL)"#,
    )
    .bind(task_id)
    .fetch_one(db)
    .await?;
    if read_only {
        Err(Error::Forbidden)
    } else {
        Ok(())
    }
}
