//! Social / task-detail business logic: likes, feed (comments), feed likes,
//! collaborators, task tags, task files (+ upload storage), mentions and `me`.
//!
//! Every write runs in one transaction. The viewer must belong to the workspace
//! the task lives in, and some writes are limited to the row's author (see each
//! function).

use sqlx::PgConnection;

use crate::{Error, Result};

pub mod collaborators;
pub mod feed_likes;
pub mod feeds;
pub mod files;
pub mod likes;
pub mod me;
pub mod mentions;
pub mod task_files;
pub mod task_tags;

/// The workspace a task belongs to in which `viewer` is a member, or
/// `Forbidden`. A task belongs to a workspace through `teammate_tasks`,
/// `project_tasks` (via the project), `deleted_tasks`, or any ancestor task
/// (subtasks). With `workspace = Some(ws)`, only that workspace qualifies.
/// Tasks of private projects the viewer is not a member of are `Forbidden`.
pub async fn task_workspace(
    conn: &mut PgConnection,
    viewer: &str,
    task_id: &str,
    workspace: Option<&str>,
) -> Result<String> {
    let ws: Option<String> = sqlx::query_scalar(
        r#"WITH RECURSIVE anc(id, parent) AS (
               SELECT id, task_parent_id FROM tasks WHERE id = $1
               UNION
               SELECT t.id, t.task_parent_id FROM tasks t JOIN anc ON t.id = anc.parent
           ),
           ws(workspace_id) AS (
               SELECT tt.workspace_id FROM teammate_tasks tt JOIN anc ON tt.task_id = anc.id
               UNION
               SELECT p.workspace_id FROM project_tasks pt
                 JOIN projects p ON p.id = pt.project_id
                 JOIN anc ON pt.task_id = anc.id
               UNION
               SELECT d.workspace_id FROM deleted_tasks d JOIN anc ON d.task_id = anc.id
           )
           SELECT ws.workspace_id FROM ws
             JOIN workspace_teammates wt ON wt.workspace_id = ws.workspace_id AND wt.teammate_id = $2
           WHERE ($3::text IS NULL OR ws.workspace_id = $3)
             AND planio_task_visible($1, $2) -- private projects (planning)
           ORDER BY ws.workspace_id
           LIMIT 1"#,
    )
    .bind(task_id)
    .bind(viewer)
    .bind(workspace)
    .fetch_optional(&mut *conn)
    .await?;
    ws.ok_or(Error::Forbidden)
}

/// [`task_workspace`] on a pooled connection (for subscriptions scoped to a task).
pub async fn viewer_task_workspace(
    db: &crate::db::Db,
    viewer: &str,
    task_id: &str,
) -> Result<String> {
    let mut conn = db.acquire().await?;
    task_workspace(&mut conn, viewer, task_id, None).await
}

/// The workspace of a task file the viewer may see (for `taskFileUpdated`).
pub async fn viewer_task_file_workspace(
    db: &crate::db::Db,
    viewer: &str,
    file_id: &str,
) -> Result<String> {
    let mut conn = db.acquire().await?;
    let task_id: Option<String> =
        sqlx::query_scalar("SELECT task_id FROM task_files WHERE id = $1")
            .bind(file_id)
            .fetch_optional(&mut *conn)
            .await?;
    let task_id = task_id.ok_or_else(|| Error::NotFound(format!("task_files {file_id}")))?;
    task_workspace(&mut conn, viewer, &task_id, None).await
}

/// `Forbidden` unless `teammate_id` belongs to `workspace_id`.
pub async fn ensure_member(
    conn: &mut PgConnection,
    teammate_id: &str,
    workspace_id: &str,
) -> Result<()> {
    let ok: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM workspace_teammates WHERE teammate_id = $1 AND workspace_id = $2)",
    )
    .bind(teammate_id)
    .bind(workspace_id)
    .fetch_one(&mut *conn)
    .await?;
    if ok { Ok(()) } else { Err(Error::Forbidden) }
}

/// `Forbidden` unless the viewer is the row's author.
pub(crate) fn ensure_self(viewer: &str, teammate_id: &str) -> Result<()> {
    if viewer == teammate_id {
        Ok(())
    } else {
        Err(Error::Forbidden)
    }
}

/// Lock and fetch a row by id inside a transaction, or `NotFound`.
pub(crate) async fn find_for_update<T>(conn: &mut PgConnection, id: &str) -> Result<T>
where
    T: crate::id::Prefixed + for<'r> sqlx::FromRow<'r, sqlx::postgres::PgRow> + Send + Unpin,
{
    let sql = format!(r#"SELECT * FROM "{}" WHERE id = $1 FOR UPDATE"#, T::TABLE);
    sqlx::query_as::<_, T>(sqlx::AssertSqlSafe(sql))
        .bind(id)
        .fetch_optional(&mut *conn)
        .await?
        .ok_or_else(|| Error::NotFound(format!("{} {id}", T::TABLE)))
}

/// Map a write error: a foreign-key violation means the input named a row that
/// does not exist (`BAD_USER_INPUT`); anything else goes through `From`.
pub(crate) fn write_err(e: sqlx::Error) -> Error {
    if let sqlx::Error::Database(db) = &e
        && db.is_foreign_key_violation()
    {
        return Error::Invalid(format!(
            "unknown reference ({})",
            db.constraint().unwrap_or("foreign key")
        ));
    }
    e.into()
}

/// Delete a row by id inside a transaction.
pub(crate) async fn delete_row<T: crate::id::Prefixed>(
    conn: &mut PgConnection,
    id: &str,
) -> Result<()> {
    let sql = format!(r#"DELETE FROM "{}" WHERE id = $1"#, T::TABLE);
    sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(id)
        .execute(&mut *conn)
        .await?;
    Ok(())
}
