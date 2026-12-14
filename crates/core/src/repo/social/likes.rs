//! Task likes.

use super::{delete_row, ensure_self, find_for_update, task_workspace, write_err};
use crate::{Result, db::Db, id::Prefixed, models::TaskLike};

pub struct CreateTaskLike {
    pub task_id: String,
    pub teammate_id: String,
    pub workspace_id: String,
}

pub struct UpdateTaskLike {
    pub id: String,
    pub task_id: Option<String>,
    pub teammate_id: Option<String>,
    pub workspace_id: String,
}

/// Like a task. Only as yourself, on a task of a workspace you belong to.
pub async fn create(db: &Db, viewer: &str, input: CreateTaskLike) -> Result<TaskLike> {
    ensure_self(viewer, &input.teammate_id)?;
    let mut tx = db.begin().await?;
    task_workspace(&mut tx, viewer, &input.task_id, Some(&input.workspace_id)).await?;
    let row: TaskLike = sqlx::query_as(
        "INSERT INTO task_likes (id, task_id, teammate_id, workspace_id) VALUES ($1, $2, $3, $4) RETURNING *",
    )
    .bind(TaskLike::new_id())
    .bind(&input.task_id)
    .bind(&input.teammate_id)
    .bind(&input.workspace_id)
    .fetch_one(&mut *tx)
    .await
    .map_err(write_err)?;
    tx.commit().await?;
    Ok(row)
}

/// Update one of your own likes.
pub async fn update(db: &Db, viewer: &str, input: UpdateTaskLike) -> Result<TaskLike> {
    let mut tx = db.begin().await?;
    let cur: TaskLike = find_for_update(&mut tx, &input.id).await?;
    ensure_self(viewer, &cur.teammate_id)?;
    if let Some(t) = &input.teammate_id {
        ensure_self(viewer, t)?;
    }
    task_workspace(&mut tx, viewer, &cur.task_id, Some(&cur.workspace_id)).await?;
    if let Some(task) = &input.task_id {
        task_workspace(&mut tx, viewer, task, Some(&cur.workspace_id)).await?;
    }
    let row: TaskLike = sqlx::query_as(
        r#"UPDATE task_likes SET
             task_id = COALESCE($2, task_id),
             teammate_id = COALESCE($3, teammate_id),
             updated_at = now()
           WHERE id = $1 RETURNING *"#,
    )
    .bind(&input.id)
    .bind(input.task_id.as_deref())
    .bind(input.teammate_id.as_deref())
    .fetch_one(&mut *tx)
    .await
    .map_err(write_err)?;
    tx.commit().await?;
    Ok(row)
}

/// Remove one of your own likes; returns the deleted row.
pub async fn delete(db: &Db, viewer: &str, id: &str, workspace_id: &str) -> Result<TaskLike> {
    let mut tx = db.begin().await?;
    let cur: TaskLike = find_for_update(&mut tx, id).await?;
    ensure_self(viewer, &cur.teammate_id)?;
    task_workspace(&mut tx, viewer, &cur.task_id, Some(workspace_id)).await?;
    delete_row::<TaskLike>(&mut tx, id).await?;
    tx.commit().await?;
    Ok(cur)
}
