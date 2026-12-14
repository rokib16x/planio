//! Task files: rows in `task_files`. Storing the bytes
//! of an upload is in [`super::files`].

use sqlx::PgConnection;

use super::{find_for_update, task_workspace, write_err};
use crate::{
    Error, Result,
    db::Db,
    id::Prefixed,
    models::{TaskFeed, TaskFile},
};

pub struct CreateTaskFile {
    pub name: String,
    pub src: String,
    pub task_id: String,
    pub project_id: String,
    pub task_feed_id: String,
    pub file_type_id: String,
    pub attached: bool,
}

pub struct UpdateTaskFile {
    pub id: String,
    pub name: Option<String>,
    pub src: Option<String>,
    pub task_id: Option<String>,
    pub project_id: Option<String>,
    pub task_feed_id: Option<String>,
    pub file_type_id: Option<String>,
    pub attached: Option<bool>,
}

/// `Invalid` unless the project is in the workspace. An empty `project_id`
/// is a task that is only in My Tasks (no project; migration `0007` dropped
/// the foreign key so such tasks can have attachments too).
pub(crate) async fn ensure_project_in(
    conn: &mut PgConnection,
    project_id: &str,
    workspace_id: &str,
) -> Result<()> {
    if project_id.is_empty() {
        return Ok(());
    }
    let ws: Option<String> = sqlx::query_scalar("SELECT workspace_id FROM projects WHERE id = $1")
        .bind(project_id)
        .fetch_optional(&mut *conn)
        .await?;
    match ws {
        Some(w) if w == workspace_id => Ok(()),
        Some(_) => Err(Error::Invalid(
            "project belongs to another workspace".into(),
        )),
        None => Err(Error::NotFound(format!("projects {project_id}"))),
    }
}

async fn ensure_feed_on_task(conn: &mut PgConnection, feed_id: &str, task_id: &str) -> Result<()> {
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

/// `src` must be a same-origin absolute path (`/uploads/…`, `/seed/…`) or an
/// http(s) URL, so a stored `src` can never be a `javascript:`/`data:` URL or
/// escape with `..`.
pub fn validate_src(src: &str) -> Result<()> {
    let bad = || Error::Invalid("src must be an absolute path or an http(s) URL".into());
    if src.is_empty() || src.len() > 255 || src.chars().any(|c| c.is_control() || c == '\\') {
        return Err(bad());
    }
    let path = if let Some(rest) = src
        .strip_prefix("https://")
        .or_else(|| src.strip_prefix("http://"))
    {
        if rest.is_empty() || rest.starts_with('/') {
            return Err(bad());
        }
        return Ok(());
    } else if src.starts_with('/') && !src.starts_with("//") {
        src
    } else {
        return Err(bad());
    };
    if path
        .split(['/', '?', '#'])
        .any(|seg| seg == ".." || seg == ".")
    {
        return Err(bad());
    }
    Ok(())
}

fn validate_name(name: &str) -> Result<()> {
    if name.trim().is_empty() || name.chars().count() > 255 || name.chars().any(char::is_control) {
        return Err(Error::Invalid(
            "name must be 1-255 printable characters".into(),
        ));
    }
    Ok(())
}

/// Insert a `task_files` row. The task must be in a workspace the viewer
/// belongs to, the project in the same workspace and the feed on the task.
/// Returns the row and that workspace.
pub async fn create(db: &Db, viewer: &str, input: CreateTaskFile) -> Result<(TaskFile, String)> {
    validate_name(&input.name)?;
    validate_src(&input.src)?;
    let mut tx = db.begin().await?;
    let ws = task_workspace(&mut tx, viewer, &input.task_id, None).await?;
    ensure_project_in(&mut tx, &input.project_id, &ws).await?;
    ensure_feed_on_task(&mut tx, &input.task_feed_id, &input.task_id).await?;
    let row = insert(&mut tx, &input).await?;
    tx.commit().await?;
    Ok((row, ws))
}

pub(crate) async fn insert(conn: &mut PgConnection, input: &CreateTaskFile) -> Result<TaskFile> {
    sqlx::query_as(
        r#"INSERT INTO task_files (id, name, src, attached, file_type_id, project_id, task_id, task_feed_id)
           VALUES ($1, $2, $3, $4, $5, $6, $7, $8) RETURNING *"#,
    )
    .bind(TaskFile::new_id())
    .bind(&input.name)
    .bind(&input.src)
    .bind(input.attached)
    .bind(&input.file_type_id)
    .bind(&input.project_id)
    .bind(&input.task_id)
    .bind(&input.task_feed_id)
    .fetch_one(&mut *conn)
    .await
    .map_err(write_err)
}

/// Update a file row (e.g. `attached`). Returns the row and its workspace.
pub async fn update(db: &Db, viewer: &str, input: UpdateTaskFile) -> Result<(TaskFile, String)> {
    if let Some(n) = &input.name {
        validate_name(n)?;
    }
    if let Some(s) = &input.src {
        validate_src(s)?;
    }
    let mut tx = db.begin().await?;
    let cur: TaskFile = find_for_update(&mut tx, &input.id).await?;
    let ws = task_workspace(&mut tx, viewer, &cur.task_id, None).await?;
    let task_id = input.task_id.clone().unwrap_or_else(|| cur.task_id.clone());
    let project_id = input
        .project_id
        .clone()
        .unwrap_or_else(|| cur.project_id.clone());
    let feed_id = input
        .task_feed_id
        .clone()
        .unwrap_or_else(|| cur.task_feed_id.clone());
    if task_id != cur.task_id {
        task_workspace(&mut tx, viewer, &task_id, Some(&ws)).await?;
    }
    if project_id != cur.project_id {
        ensure_project_in(&mut tx, &project_id, &ws).await?;
    }
    if task_id != cur.task_id || feed_id != cur.task_feed_id {
        ensure_feed_on_task(&mut tx, &feed_id, &task_id).await?;
    }
    let row: TaskFile = sqlx::query_as(
        r#"UPDATE task_files SET
             name = COALESCE($2, name),
             src = COALESCE($3, src),
             task_id = $4,
             project_id = $5,
             task_feed_id = $6,
             file_type_id = COALESCE($7, file_type_id),
             attached = COALESCE($8, attached),
             updated_at = now()
           WHERE id = $1 RETURNING *"#,
    )
    .bind(&input.id)
    .bind(input.name.as_deref())
    .bind(input.src.as_deref())
    .bind(&task_id)
    .bind(&project_id)
    .bind(&feed_id)
    .bind(input.file_type_id.as_deref())
    .bind(input.attached)
    .fetch_one(&mut *tx)
    .await
    .map_err(write_err)?;
    tx.commit().await?;
    Ok((row, ws))
}

/// `Forbidden` unless `viewer` may remove (or restore) files of `task_id`
/// attached to `task_feed_id`: the uploader (the author of the story the file
/// is attached to), the task's assignee or the task's creator. Membership of the
/// task's workspace is checked separately.
async fn ensure_can_remove(
    conn: &mut PgConnection,
    viewer: &str,
    task_id: &str,
    task_feed_id: &str,
) -> Result<()> {
    let allowed: bool = sqlx::query_scalar(
        r#"SELECT EXISTS (SELECT 1 FROM task_feeds WHERE id = $2 AND teammate_id = $3)
               OR EXISTS (SELECT 1 FROM tasks WHERE id = $1 AND (assignee_id = $3 OR created_by = $3))"#,
    )
    .bind(task_id)
    .bind(task_feed_id)
    .bind(viewer)
    .fetch_one(&mut *conn)
    .await?;
    if allowed {
        Ok(())
    } else {
        Err(Error::Forbidden)
    }
}

/// Delete a file row (`deleteTaskFile`). The viewer must belong to
/// `workspace_id`, which must be the task's, and be the uploader, the task's
/// assignee or its creator. The stored bytes stay (the `task_files_deleted`
/// trigger records the row in `deleted_task_files`) so [`undelete`] can restore
/// it; [`super::files::sweep_deleted`] removes them a day later. Returns the
/// removed row.
pub async fn delete(db: &Db, viewer: &str, id: &str, workspace_id: &str) -> Result<TaskFile> {
    let mut tx = db.begin().await?;
    let cur: TaskFile = find_for_update(&mut tx, id).await?;
    task_workspace(&mut tx, viewer, &cur.task_id, Some(workspace_id)).await?;
    ensure_can_remove(&mut tx, viewer, &cur.task_id, &cur.task_feed_id).await?;
    sqlx::query("DELETE FROM task_files WHERE id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(cur)
}

/// Restore a file deleted by [`delete`] (or with its story) with its id and
/// timestamps (`undeleteTaskFile`). Only a file whose deletion is still on
/// record (its bytes were not swept yet) can be restored, and the input must
/// match that record (`src`, task, story, project); same permissions as
/// [`delete`]. `NotFound` when there is nothing to restore (already restored,
/// or too late).
pub async fn undelete(
    db: &Db,
    viewer: &str,
    workspace_id: &str,
    file: TaskFile,
) -> Result<TaskFile> {
    validate_name(&file.name)?;
    validate_src(&file.src)?;
    let mut tx = db.begin().await?;
    let record: Option<(String, String, String, String)> = sqlx::query_as(
        r#"SELECT src, task_id, task_feed_id, project_id FROM deleted_task_files
           WHERE task_file_id = $1 FOR UPDATE"#,
    )
    .bind(&file.id)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(record) = record else {
        return Err(Error::NotFound(format!("deleted task file {}", file.id)));
    };
    let given = (
        file.src.clone(),
        file.task_id.clone(),
        file.task_feed_id.clone(),
        file.project_id.clone(),
    );
    if record != given {
        return Err(Error::Invalid(
            "the file does not match the deleted file".into(),
        ));
    }
    task_workspace(&mut tx, viewer, &file.task_id, Some(workspace_id)).await?;
    ensure_can_remove(&mut tx, viewer, &file.task_id, &file.task_feed_id).await?;
    let row: TaskFile = sqlx::query_as(
        r#"INSERT INTO task_files
             (id, name, src, attached, file_type_id, project_id, task_id, task_feed_id, created_at, updated_at)
           VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10) RETURNING *"#,
    )
    .bind(&file.id)
    .bind(&file.name)
    .bind(&file.src)
    .bind(file.attached)
    .bind(&file.file_type_id)
    .bind(&file.project_id)
    .bind(&file.task_id)
    .bind(&file.task_feed_id)
    .bind(file.created_at)
    .bind(file.updated_at)
    .fetch_one(&mut *tx)
    .await
    .map_err(write_err)?;
    tx.commit().await?;
    Ok(row)
}

#[cfg(test)]
mod tests {
    use super::validate_src;

    #[test]
    fn src_validation() {
        for ok in [
            "/uploads/01abc.png",
            "/seed/files/sample.pdf",
            "https://example.com/a.png",
        ] {
            assert!(validate_src(ok).is_ok(), "{ok}");
        }
        for bad in [
            "",
            "javascript:alert(1)",
            "data:text/html,x",
            "//evil.com/x",
            "/uploads/../secret",
            "uploads/x.png",
            "https:///x",
            "/a\\b",
        ] {
            assert!(validate_src(bad).is_err(), "{bad}");
        }
    }
}
