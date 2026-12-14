//! Tasks business logic (transactions shared by GraphQL resolvers).
//!
//! Tasks, My Tasks rows, project rows and the trash. Every write runs in one
//! transaction.

mod deleted_task;
mod project_task;
mod task;
mod teammate_task;

pub use deleted_task::*;
pub use project_task::*;
pub use task::*;
pub use teammate_task::*;

use sqlx::PgConnection;

use crate::{Error, Result, db::Db, id::Prefixed, models};

/// The default task description: an empty ProseMirror doc.
pub fn default_description() -> serde_json::Value {
    serde_json::json!({ "type": "doc", "content": [{ "type": "paragraph", "content": null }] })
}

/// Insert a blank task, as every create path does
/// (`isNew: true`, empty name, default description).
pub(crate) async fn insert_blank_task(
    conn: &mut PgConnection,
    created_by: &str,
    assignee_id: Option<&str>,
    task_parent_id: Option<&str>,
) -> Result<models::Task> {
    Ok(sqlx::query_as(
        r#"INSERT INTO tasks (id, created_by, is_new, name, description, assignee_id, task_parent_id)
           VALUES ($1, $2, true, '', $3, $4, $5) RETURNING *"#,
    )
    .bind(models::Task::new_id())
    .bind(created_by)
    .bind(default_description())
    .bind(assignee_id)
    .bind(task_parent_id)
    .fetch_one(conn)
    .await?)
}

/// The first feed entry of a new task (`isFirst: true`).
pub(crate) async fn insert_first_feed(
    conn: &mut PgConnection,
    task_id: &str,
    teammate_id: &str,
) -> Result<()> {
    sqlx::query("INSERT INTO task_feeds (id, description, is_first, task_id, teammate_id) VALUES ($1, $2, true, $3, $4)")
        .bind(models::TaskFeed::new_id())
        .bind(default_description())
        .bind(task_id)
        .bind(teammate_id)
        .execute(conn)
        .await?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Authorization helpers.
// ---------------------------------------------------------------------------

/// Workspaces a task is known to belong to (via teammate tasks, projects and
/// the trash, of the task or any ancestor for subtasks). Empty for a task
/// that is not placed anywhere yet.
pub async fn task_workspace_ids(db: &Db, task_id: &str) -> Result<Vec<String>> {
    Ok(sqlx::query_scalar(
        r#"WITH RECURSIVE anc(id, parent, depth) AS (
               SELECT id, task_parent_id, 0 FROM tasks WHERE id = $1
               UNION
               SELECT t.id, t.task_parent_id, anc.depth + 1 FROM tasks t JOIN anc ON t.id = anc.parent
               WHERE anc.depth < 64
           )
           SELECT tt.workspace_id FROM teammate_tasks tt JOIN anc ON tt.task_id = anc.id
           UNION SELECT p.workspace_id FROM project_tasks pt JOIN projects p ON p.id = pt.project_id JOIN anc ON pt.task_id = anc.id
           UNION SELECT d.workspace_id FROM deleted_tasks d JOIN anc ON d.task_id = anc.id
           UNION SELECT d.workspace_id FROM deleted_teammate_tasks d JOIN anc ON d.task_id = anc.id
           UNION SELECT p.workspace_id FROM deleted_project_tasks dp JOIN projects p ON p.id = dp.project_id JOIN anc ON dp.task_id = anc.id"#,
    )
    .bind(task_id)
    .fetch_all(db)
    .await?)
}

/// The viewer must belong to `workspace_id`, may see the task (private
/// projects) and change it (not only in archived projects), and the task (when
/// it is placed anywhere) must belong to that workspace.
pub async fn ensure_task_access(
    db: &Db,
    viewer: &str,
    task_id: &str,
    workspace_id: &str,
) -> Result<()> {
    super::util::ensure_member(db, viewer, workspace_id).await?;
    // Private projects and archived (read-only) projects.
    super::planning::ensure_task_writable(db, viewer, task_id).await?;
    let ws = task_workspace_ids(db, task_id).await?;
    if ws.iter().any(|w| w == workspace_id) {
        return Ok(());
    }
    if ws.is_empty() {
        // A task placed nowhere (yet) belongs to its creator only.
        let created_by: Option<String> =
            sqlx::query_scalar("SELECT created_by FROM tasks WHERE id = $1")
                .bind(task_id)
                .fetch_optional(db)
                .await?;
        if created_by.is_none_or(|c| c == viewer) {
            return Ok(());
        }
    }
    Err(Error::Forbidden)
}

/// Every other row an `updateTask` input points at must be the viewer's to
/// change too (security review, `docs/SECURITY.md`): new subtasks and parent,
/// the current task of rows moved over (`add*IDs`), and the assignee must be a
/// member of the workspace. The creator can't be changed.
pub async fn ensure_update_task_refs(
    db: &Db,
    viewer: &str,
    workspace_id: &str,
    input: &UpdateTask,
) -> Result<()> {
    if let Some(created_by) = &input.created_by {
        let current: Option<String> =
            sqlx::query_scalar("SELECT created_by FROM tasks WHERE id = $1")
                .bind(&input.id)
                .fetch_optional(db)
                .await?;
        if current.as_deref() != Some(created_by.as_str()) {
            return Err(Error::Forbidden);
        }
    }
    if let Some(assignee) = &input.assignee_id {
        super::util::ensure_member(db, assignee, workspace_id).await?;
    }
    let mut tasks: Vec<String> = input.add_sub_task_ids.clone();
    tasks.extend(input.task_parent_id.clone());
    for (child, ids) in input.add_children.iter().filter(|(_, ids)| !ids.is_empty()) {
        let owners: Vec<String> = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
            r#"SELECT DISTINCT task_id FROM "{}" WHERE id = ANY($1)"#,
            child.table()
        )))
        .bind(ids)
        .fetch_all(db)
        .await?;
        tasks.extend(owners);
    }
    tasks.sort();
    tasks.dedup();
    for task in tasks.iter().filter(|t| **t != input.id) {
        ensure_task_access(db, viewer, task, workspace_id).await?;
    }
    Ok(())
}

/// The project must belong to `workspace_id`.
pub async fn ensure_project_in_workspace(
    db: &Db,
    project_id: &str,
    workspace_id: &str,
) -> Result<()> {
    let ws: Option<String> = sqlx::query_scalar("SELECT workspace_id FROM projects WHERE id = $1")
        .bind(project_id)
        .fetch_optional(db)
        .await?;
    match ws {
        None => Err(Error::NotFound(format!("projects {project_id}"))),
        Some(w) if w == workspace_id => Ok(()),
        Some(_) => Err(Error::Forbidden),
    }
}

/// Workspace of a project task (through its project).
pub async fn project_task_workspace_id(db: &Db, project_task_id: &str) -> Result<String> {
    sqlx::query_scalar(
        "SELECT p.workspace_id FROM project_tasks pt JOIN projects p ON p.id = pt.project_id WHERE pt.id = $1",
    )
    .bind(project_task_id)
    .fetch_optional(db)
    .await?
    .ok_or_else(|| Error::NotFound(format!("project_tasks {project_task_id}")))
}
