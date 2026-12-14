//! Tags on tasks.

use sqlx::PgConnection;

use super::{delete_row, find_for_update, task_workspace, write_err};
use crate::{Error, Result, db::Db, id::Prefixed, models::TaskTag};

pub struct CreateTaskTag {
    pub task_id: String,
    pub tag_id: String,
    pub workspace_id: String,
}

pub struct UpdateTaskTag {
    pub id: String,
    pub task_id: Option<String>,
    pub tag_id: Option<String>,
}

/// What changed, for the resolver's events: the row, the workspace it was
/// changed in, and the task's tags after the change (`taskTagsUpdated`).
#[derive(Debug, Clone)]
pub struct TaskTagChange {
    pub task_tag: TaskTag,
    pub workspace_id: String,
    pub task_tags: Vec<TaskTag>,
}

async fn ensure_tag_in(conn: &mut PgConnection, tag_id: &str, workspace_id: &str) -> Result<()> {
    let ws: Option<String> = sqlx::query_scalar("SELECT workspace_id FROM tags WHERE id = $1")
        .bind(tag_id)
        .fetch_optional(&mut *conn)
        .await?;
    match ws {
        Some(w) if w == workspace_id => Ok(()),
        Some(_) => Err(Error::Invalid("tag belongs to another workspace".into())),
        None => Err(Error::NotFound(format!("tags {tag_id}"))),
    }
}

/// All tags of a task, oldest first.
pub async fn of_task(conn: &mut PgConnection, task_id: &str) -> Result<Vec<TaskTag>> {
    Ok(
        sqlx::query_as("SELECT * FROM task_tags WHERE task_id = $1 ORDER BY created_at, id")
            .bind(task_id)
            .fetch_all(&mut *conn)
            .await?,
    )
}

/// Tag a task with a tag of the same workspace.
pub async fn create(db: &Db, viewer: &str, input: CreateTaskTag) -> Result<TaskTagChange> {
    let mut tx = db.begin().await?;
    task_workspace(&mut tx, viewer, &input.task_id, Some(&input.workspace_id)).await?;
    ensure_tag_in(&mut tx, &input.tag_id, &input.workspace_id).await?;
    let task_tag: TaskTag = sqlx::query_as(
        "INSERT INTO task_tags (id, task_id, tag_id) VALUES ($1, $2, $3) RETURNING *",
    )
    .bind(TaskTag::new_id())
    .bind(&input.task_id)
    .bind(&input.tag_id)
    .fetch_one(&mut *tx)
    .await
    .map_err(write_err)?;
    let task_tags = of_task(&mut tx, &input.task_id).await?;
    tx.commit().await?;
    Ok(TaskTagChange {
        task_tag,
        workspace_id: input.workspace_id,
        task_tags,
    })
}

/// `UpdateTaskTagInput` has no workspace: it is taken from the task's tag.
pub async fn update(db: &Db, viewer: &str, input: UpdateTaskTag) -> Result<TaskTagChange> {
    let mut tx = db.begin().await?;
    let cur: TaskTag = find_for_update(&mut tx, &input.id).await?;
    let ws: String = sqlx::query_scalar("SELECT workspace_id FROM tags WHERE id = $1")
        .bind(&cur.tag_id)
        .fetch_one(&mut *tx)
        .await?;
    task_workspace(&mut tx, viewer, &cur.task_id, Some(&ws)).await?;
    if let Some(task) = &input.task_id {
        task_workspace(&mut tx, viewer, task, Some(&ws)).await?;
    }
    if let Some(tag) = &input.tag_id {
        ensure_tag_in(&mut tx, tag, &ws).await?;
    }
    let task_tag: TaskTag = sqlx::query_as(
        r#"UPDATE task_tags SET
             task_id = COALESCE($2, task_id),
             tag_id = COALESCE($3, tag_id),
             updated_at = now()
           WHERE id = $1 RETURNING *"#,
    )
    .bind(&input.id)
    .bind(input.task_id.as_deref())
    .bind(input.tag_id.as_deref())
    .fetch_one(&mut *tx)
    .await
    .map_err(write_err)?;
    let task_tags = of_task(&mut tx, &task_tag.task_id).await?;
    tx.commit().await?;
    Ok(TaskTagChange {
        task_tag,
        workspace_id: ws,
        task_tags,
    })
}

/// Untag a task; returns the deleted row.
pub async fn delete(db: &Db, viewer: &str, id: &str, workspace_id: &str) -> Result<TaskTagChange> {
    let mut tx = db.begin().await?;
    let cur: TaskTag = find_for_update(&mut tx, id).await?;
    task_workspace(&mut tx, viewer, &cur.task_id, Some(workspace_id)).await?;
    delete_row::<TaskTag>(&mut tx, id).await?;
    let task_tags = of_task(&mut tx, &cur.task_id).await?;
    tx.commit().await?;
    Ok(TaskTagChange {
        task_tag: cur,
        workspace_id: workspace_id.to_owned(),
        task_tags,
    })
}
