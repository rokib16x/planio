//! Task feed (comments / stories).

use serde::{Deserialize, Serialize};

use super::{delete_row, ensure_self, find_for_update, task_workspace, write_err};
use crate::{
    Error, Result,
    db::Db,
    id::Prefixed,
    models::{TaskFeed, TaskFeedLike, TaskFile},
};

pub struct CreateTaskFeed {
    pub task_id: String,
    pub teammate_id: String,
    /// ProseMirror JSON document, stored as `jsonb` unchanged.
    pub description: serde_json::Value,
    pub workspace_id: String,
}

pub struct UpdateTaskFeed {
    pub id: String,
    pub task_id: Option<String>,
    pub teammate_id: Option<String>,
    pub description: Option<serde_json::Value>,
    pub is_first: Option<bool>,
    pub is_pinned: Option<bool>,
    pub workspace_id: String,
}

/// A feed with the likes and files that were removed (or restored) with it
/// (`DeleteTaskFeedInputPayload` / `UndeleteTaskFeedInputPayload`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskFeedBundle {
    pub task_feed: TaskFeed,
    pub task_feed_likes: Vec<TaskFeedLike>,
    pub task_files: Vec<TaskFile>,
}

/// Post a comment. Only as yourself, on a task of a workspace you belong to.
pub async fn create(db: &Db, viewer: &str, input: CreateTaskFeed) -> Result<TaskFeed> {
    ensure_self(viewer, &input.teammate_id)?;
    let mut tx = db.begin().await?;
    task_workspace(&mut tx, viewer, &input.task_id, Some(&input.workspace_id)).await?;
    let row: TaskFeed = sqlx::query_as(
        "INSERT INTO task_feeds (id, task_id, teammate_id, description) VALUES ($1, $2, $3, $4) RETURNING *",
    )
    .bind(TaskFeed::new_id())
    .bind(&input.task_id)
    .bind(&input.teammate_id)
    .bind(&input.description)
    .fetch_one(&mut *tx)
    .await
    .map_err(write_err)?;
    tx.commit().await?;
    Ok(row)
}

/// Update a feed. Any workspace member may pin/unpin it (`isPinned`, `isFirst`);
/// changing its text, task or author is limited to the author.
pub async fn update(db: &Db, viewer: &str, input: UpdateTaskFeed) -> Result<TaskFeed> {
    let mut tx = db.begin().await?;
    let cur: TaskFeed = find_for_update(&mut tx, &input.id).await?;
    task_workspace(&mut tx, viewer, &cur.task_id, Some(&input.workspace_id)).await?;
    if input.description.is_some() || input.task_id.is_some() || input.teammate_id.is_some() {
        ensure_self(viewer, &cur.teammate_id)?;
    }
    if let Some(t) = &input.teammate_id {
        ensure_self(viewer, t)?;
    }
    if let Some(task) = &input.task_id {
        task_workspace(&mut tx, viewer, task, Some(&input.workspace_id)).await?;
    }
    let row: TaskFeed = sqlx::query_as(
        r#"UPDATE task_feeds SET
             task_id = COALESCE($2, task_id),
             teammate_id = COALESCE($3, teammate_id),
             description = COALESCE($4, description),
             is_first = COALESCE($5, is_first),
             is_pinned = COALESCE($6, is_pinned),
             updated_at = now()
           WHERE id = $1 RETURNING *"#,
    )
    .bind(&input.id)
    .bind(input.task_id.as_deref())
    .bind(input.teammate_id.as_deref())
    .bind(input.description.as_ref())
    .bind(input.is_first)
    .bind(input.is_pinned)
    .fetch_one(&mut *tx)
    .await
    .map_err(write_err)?;
    tx.commit().await?;
    Ok(row)
}

/// Delete one of your own comments together with its likes and files (rows
/// only: stored upload bytes stay so `undelete` can restore them). Returns
/// everything removed, which the client keeps for undo.
pub async fn delete(db: &Db, viewer: &str, id: &str, workspace_id: &str) -> Result<TaskFeedBundle> {
    let mut tx = db.begin().await?;
    let task_feed: TaskFeed = find_for_update(&mut tx, id).await?;
    ensure_self(viewer, &task_feed.teammate_id)?;
    task_workspace(&mut tx, viewer, &task_feed.task_id, Some(workspace_id)).await?;
    let task_feed_likes: Vec<TaskFeedLike> =
        sqlx::query_as("DELETE FROM task_feed_likes WHERE task_feed_id = $1 RETURNING *")
            .bind(id)
            .fetch_all(&mut *tx)
            .await?;
    let task_files: Vec<TaskFile> =
        sqlx::query_as("DELETE FROM task_files WHERE task_feed_id = $1 RETURNING *")
            .bind(id)
            .fetch_all(&mut *tx)
            .await?;
    delete_row::<TaskFeed>(&mut tx, id).await?;
    tx.commit().await?;
    let mut bundle = TaskFeedBundle {
        task_feed,
        task_feed_likes,
        task_files,
    };
    bundle
        .task_feed_likes
        .sort_by(|a, b| (a.created_at, &a.id).cmp(&(b.created_at, &b.id)));
    bundle
        .task_files
        .sort_by(|a, b| (a.created_at, &a.id).cmp(&(b.created_at, &b.id)));
    Ok(bundle)
}

/// Re-create a deleted comment with its original ids and timestamps, plus its
/// likes and files. The restored rows must all belong to that feed and task,
/// and the comment must be the viewer's own.
pub async fn undelete(
    db: &Db,
    viewer: &str,
    workspace_id: &str,
    input: TaskFeedBundle,
) -> Result<TaskFeedBundle> {
    let TaskFeedBundle {
        task_feed: f,
        task_feed_likes,
        task_files,
    } = input;
    ensure_self(viewer, &f.teammate_id)?;
    check_prefix::<TaskFeed>(&f.id)?;
    for l in &task_feed_likes {
        check_prefix::<TaskFeedLike>(&l.id)?;
        if l.task_feed_id != f.id || l.task_id != f.task_id {
            return Err(Error::Invalid(
                "taskFeedLikes must belong to the restored feed".into(),
            ));
        }
    }
    for file in &task_files {
        check_prefix::<TaskFile>(&file.id)?;
        super::task_files::validate_src(&file.src)?;
        if file.task_feed_id != f.id || file.task_id != f.task_id {
            return Err(Error::Invalid(
                "taskFiles must belong to the restored feed".into(),
            ));
        }
    }

    let mut tx = db.begin().await?;
    task_workspace(&mut tx, viewer, &f.task_id, Some(workspace_id)).await?;
    for file in &task_files {
        super::task_files::ensure_project_in(&mut tx, &file.project_id, workspace_id).await?;
    }
    let task_feed: TaskFeed = sqlx::query_as(
        r#"INSERT INTO task_feeds (id, task_id, teammate_id, description, is_first, is_pinned, created_at, updated_at)
           VALUES ($1, $2, $3, $4, $5, $6, $7, $8) RETURNING *"#,
    )
    .bind(&f.id)
    .bind(&f.task_id)
    .bind(&f.teammate_id)
    .bind(&f.description)
    .bind(f.is_first)
    .bind(f.is_pinned)
    .bind(f.created_at)
    .bind(f.updated_at)
    .fetch_one(&mut *tx)
    .await
    .map_err(write_err)?;

    let mut likes = Vec::with_capacity(task_feed_likes.len());
    for l in &task_feed_likes {
        let row: TaskFeedLike = sqlx::query_as(
            r#"INSERT INTO task_feed_likes (id, task_id, task_feed_id, teammate_id, created_at, updated_at)
               VALUES ($1, $2, $3, $4, $5, $6) RETURNING *"#,
        )
        .bind(&l.id)
        .bind(&l.task_id)
        .bind(&l.task_feed_id)
        .bind(&l.teammate_id)
        .bind(l.created_at)
        .bind(l.updated_at)
        .fetch_one(&mut *tx)
        .await
        .map_err(write_err)?;
        likes.push(row);
    }

    let mut files = Vec::with_capacity(task_files.len());
    for t in &task_files {
        let row: TaskFile = sqlx::query_as(
            r#"INSERT INTO task_files
                 (id, name, src, attached, file_type_id, project_id, task_id, task_feed_id, created_at, updated_at)
               VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10) RETURNING *"#,
        )
        .bind(&t.id)
        .bind(&t.name)
        .bind(&t.src)
        .bind(t.attached)
        .bind(&t.file_type_id)
        .bind(&t.project_id)
        .bind(&t.task_id)
        .bind(&t.task_feed_id)
        .bind(t.created_at)
        .bind(t.updated_at)
        .fetch_one(&mut *tx)
        .await
        .map_err(write_err)?;
        files.push(row);
    }
    tx.commit().await?;
    Ok(TaskFeedBundle {
        task_feed,
        task_feed_likes: likes,
        task_files: files,
    })
}

fn check_prefix<T: Prefixed>(id: &str) -> Result<()> {
    if id.starts_with(T::PREFIX) && id.len() <= 64 {
        Ok(())
    } else {
        Err(Error::Invalid(format!("{id} is not a {} id", T::TABLE)))
    }
}
