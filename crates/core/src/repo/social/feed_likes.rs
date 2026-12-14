//! Likes on feed comments.

use super::{delete_row, ensure_self, find_for_update, task_workspace, write_err};
use crate::{
    Error, Result,
    db::Db,
    id::Prefixed,
    models::{TaskFeed, TaskFeedLike},
};

pub struct CreateTaskFeedLike {
    pub task_id: String,
    pub teammate_id: String,
    pub task_feed_id: String,
    pub workspace_id: String,
}

pub struct UpdateTaskFeedLike {
    pub id: String,
    pub task_id: Option<String>,
    pub teammate_id: Option<String>,
    pub task_feed_id: Option<String>,
    pub workspace_id: String,
}

/// `Invalid` unless the feed exists and is on `task_id`.
async fn ensure_feed_on_task(
    conn: &mut sqlx::PgConnection,
    feed_id: &str,
    task_id: &str,
) -> Result<()> {
    let feed: Option<TaskFeed> = sqlx::query_as("SELECT * FROM task_feeds WHERE id = $1")
        .bind(feed_id)
        .fetch_optional(&mut *conn)
        .await?;
    match feed {
        Some(f) if f.task_id == task_id => Ok(()),
        Some(_) => Err(Error::Invalid("taskFeedId is not a feed of taskId".into())),
        None => Err(Error::NotFound(format!("task_feeds {feed_id}"))),
    }
}

/// Like a comment, as yourself.
pub async fn create(db: &Db, viewer: &str, input: CreateTaskFeedLike) -> Result<TaskFeedLike> {
    ensure_self(viewer, &input.teammate_id)?;
    let mut tx = db.begin().await?;
    task_workspace(&mut tx, viewer, &input.task_id, Some(&input.workspace_id)).await?;
    ensure_feed_on_task(&mut tx, &input.task_feed_id, &input.task_id).await?;
    let row: TaskFeedLike = sqlx::query_as(
        r#"INSERT INTO task_feed_likes (id, task_id, task_feed_id, teammate_id)
           VALUES ($1, $2, $3, $4) RETURNING *"#,
    )
    .bind(TaskFeedLike::new_id())
    .bind(&input.task_id)
    .bind(&input.task_feed_id)
    .bind(&input.teammate_id)
    .fetch_one(&mut *tx)
    .await
    .map_err(write_err)?;
    tx.commit().await?;
    Ok(row)
}

/// Update one of your own comment likes.
pub async fn update(db: &Db, viewer: &str, input: UpdateTaskFeedLike) -> Result<TaskFeedLike> {
    let mut tx = db.begin().await?;
    let cur: TaskFeedLike = find_for_update(&mut tx, &input.id).await?;
    ensure_self(viewer, &cur.teammate_id)?;
    if let Some(t) = &input.teammate_id {
        ensure_self(viewer, t)?;
    }
    let task_id = input.task_id.clone().unwrap_or_else(|| cur.task_id.clone());
    let feed_id = input
        .task_feed_id
        .clone()
        .unwrap_or_else(|| cur.task_feed_id.clone());
    task_workspace(&mut tx, viewer, &cur.task_id, Some(&input.workspace_id)).await?;
    task_workspace(&mut tx, viewer, &task_id, Some(&input.workspace_id)).await?;
    ensure_feed_on_task(&mut tx, &feed_id, &task_id).await?;
    let row: TaskFeedLike = sqlx::query_as(
        r#"UPDATE task_feed_likes SET
             task_id = $2,
             task_feed_id = $3,
             teammate_id = COALESCE($4, teammate_id),
             updated_at = now()
           WHERE id = $1 RETURNING *"#,
    )
    .bind(&input.id)
    .bind(&task_id)
    .bind(&feed_id)
    .bind(input.teammate_id.as_deref())
    .fetch_one(&mut *tx)
    .await
    .map_err(write_err)?;
    tx.commit().await?;
    Ok(row)
}

/// Remove one of your own comment likes; returns the deleted row.
pub async fn delete(db: &Db, viewer: &str, id: &str, workspace_id: &str) -> Result<TaskFeedLike> {
    let mut tx = db.begin().await?;
    let cur: TaskFeedLike = find_for_update(&mut tx, id).await?;
    ensure_self(viewer, &cur.teammate_id)?;
    task_workspace(&mut tx, viewer, &cur.task_id, Some(workspace_id)).await?;
    delete_row::<TaskFeedLike>(&mut tx, id).await?;
    tx.commit().await?;
    Ok(cur)
}
