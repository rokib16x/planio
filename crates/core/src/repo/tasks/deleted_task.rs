//! The trash (`deleted_tasks` rows).

use crate::{Error, Result, db::Db, id::Prefixed, models};

/// `createDeletedTask`: put a task in a workspace's trash.
///
/// Records the task named by the input.
pub async fn create_deleted_task(
    db: &Db,
    task_id: &str,
    workspace_id: &str,
) -> Result<models::DeletedTask> {
    let mut tx = db.begin().await?;
    let row = sqlx::query_as(
        "INSERT INTO deleted_tasks (id, task_id, workspace_id) VALUES ($1, $2, $3) RETURNING *",
    )
    .bind(models::DeletedTask::new_id())
    .bind(task_id)
    .bind(workspace_id)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(row)
}

/// `updateDeletedTask`.
pub async fn update_deleted_task(
    db: &Db,
    id: &str,
    task_id: Option<&str>,
    workspace_id: Option<&str>,
) -> Result<models::DeletedTask> {
    let mut tx = db.begin().await?;
    let row = sqlx::query_as(
        r#"UPDATE deleted_tasks SET
             task_id = COALESCE($2, task_id),
             workspace_id = COALESCE($3, workspace_id),
             updated_at = now()
           WHERE id = $1 RETURNING *"#,
    )
    .bind(id)
    .bind(task_id)
    .bind(workspace_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| Error::NotFound(format!("deleted_tasks {id}")))?;
    tx.commit().await?;
    Ok(row)
}

/// The trash rows of a task, oldest first.
pub async fn deleted_tasks_of_task(db: &Db, task_id: &str) -> Result<Vec<models::DeletedTask>> {
    Ok(
        sqlx::query_as("SELECT * FROM deleted_tasks WHERE task_id = $1 ORDER BY created_at, id")
            .bind(task_id)
            .fetch_all(db)
            .await?,
    )
}

/// `undeleteDeletedTask`: remove a task's trash rows and return them. This only
/// empties the trash entry; `undeleteTask` is the full
/// restore.
pub async fn undelete_deleted_task(db: &Db, task_id: &str) -> Result<Vec<models::DeletedTask>> {
    let mut tx = db.begin().await?;
    let mut rows: Vec<models::DeletedTask> =
        sqlx::query_as("DELETE FROM deleted_tasks WHERE task_id = $1 RETURNING *")
            .bind(task_id)
            .fetch_all(&mut *tx)
            .await?;
    rows.sort_by(|a, b| (a.created_at, &a.id).cmp(&(b.created_at, &b.id)));
    tx.commit().await?;
    Ok(rows)
}
