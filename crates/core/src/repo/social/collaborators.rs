//! Task collaborators.

use super::{delete_row, ensure_member, find_for_update, task_workspace, write_err};
use crate::{Result, db::Db, id::Prefixed, models::TaskCollaborator};

pub struct CreateTaskCollaborator {
    pub task_id: String,
    pub teammate_id: String,
    pub workspace_id: String,
}

pub struct UpdateTaskCollaborator {
    pub id: String,
    pub task_id: Option<String>,
    pub teammate_id: Option<String>,
    pub workspace_id: String,
}

/// Add a collaborator. Any workspace member may add any other member.
pub async fn create(
    db: &Db,
    viewer: &str,
    input: CreateTaskCollaborator,
) -> Result<TaskCollaborator> {
    let mut tx = db.begin().await?;
    task_workspace(&mut tx, viewer, &input.task_id, Some(&input.workspace_id)).await?;
    ensure_member(&mut tx, &input.teammate_id, &input.workspace_id).await?;
    let row: TaskCollaborator = sqlx::query_as(
        "INSERT INTO task_collaborators (id, task_id, teammate_id) VALUES ($1, $2, $3) RETURNING *",
    )
    .bind(TaskCollaborator::new_id())
    .bind(&input.task_id)
    .bind(&input.teammate_id)
    .fetch_one(&mut *tx)
    .await
    .map_err(write_err)?;
    tx.commit().await?;
    Ok(row)
}

pub async fn update(
    db: &Db,
    viewer: &str,
    input: UpdateTaskCollaborator,
) -> Result<TaskCollaborator> {
    let mut tx = db.begin().await?;
    let cur: TaskCollaborator = find_for_update(&mut tx, &input.id).await?;
    task_workspace(&mut tx, viewer, &cur.task_id, Some(&input.workspace_id)).await?;
    if let Some(task) = &input.task_id {
        task_workspace(&mut tx, viewer, task, Some(&input.workspace_id)).await?;
    }
    if let Some(t) = &input.teammate_id {
        ensure_member(&mut tx, t, &input.workspace_id).await?;
    }
    let row: TaskCollaborator = sqlx::query_as(
        r#"UPDATE task_collaborators SET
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

/// Remove a collaborator; returns the deleted row.
pub async fn delete(
    db: &Db,
    viewer: &str,
    id: &str,
    workspace_id: &str,
) -> Result<TaskCollaborator> {
    let mut tx = db.begin().await?;
    let cur: TaskCollaborator = find_for_update(&mut tx, id).await?;
    task_workspace(&mut tx, viewer, &cur.task_id, Some(workspace_id)).await?;
    delete_row::<TaskCollaborator>(&mut tx, id).await?;
    tx.commit().await?;
    Ok(cur)
}
