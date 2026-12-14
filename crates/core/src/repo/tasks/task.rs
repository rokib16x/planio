//! Tasks: create/update, delete/undelete (with archiving into the
//! `deleted_*` tables), assign/unassign.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{PgConnection, Postgres, QueryBuilder};

use super::insert_blank_task;
use crate::{Error, Result, db::Db, id::Prefixed, models};

/// `createTask`. The new task is always blank
/// (`isNew: true`, empty name, default description) whatever the input says.
pub async fn create_task(
    db: &Db,
    created_by: &str,
    task_parent_id: Option<&str>,
) -> Result<models::Task> {
    let mut tx = db.begin().await?;
    let task = insert_blank_task(&mut tx, created_by, None, task_parent_id).await?;
    tx.commit().await?;
    Ok(task)
}

/// Child tables of a task (`O2M` edges with a required `task_id`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskChild {
    TeammateTasks,
    ProjectTasks,
    TaskLikes,
    TaskTags,
    TaskCollaborators,
    TaskFeeds,
    TaskFeedLikes,
    TaskFiles,
}

impl TaskChild {
    pub fn table(self) -> &'static str {
        match self {
            Self::TeammateTasks => "teammate_tasks",
            Self::ProjectTasks => "project_tasks",
            Self::TaskLikes => "task_likes",
            Self::TaskTags => "task_tags",
            Self::TaskCollaborators => "task_collaborators",
            Self::TaskFeeds => "task_feeds",
            Self::TaskFeedLikes => "task_feed_likes",
            Self::TaskFiles => "task_files",
        }
    }
}

/// `UpdateTaskInput` (`clearX` is applied first, then `x`, so a value wins
/// over its clear flag).
#[derive(Debug, Clone, Default)]
pub struct UpdateTask {
    pub id: String,
    pub name: Option<String>,
    pub description: Option<serde_json::Value>,
    pub task_parent_id: Option<String>,
    pub task_priority_id: Option<String>,
    pub assignee_id: Option<String>,
    pub created_by: Option<String>,
    pub completed: Option<bool>,
    pub completed_at: Option<DateTime<Utc>>,
    pub is_new: Option<bool>,
    pub due_date: Option<DateTime<Utc>>,
    pub due_time: Option<DateTime<Utc>>,
    pub clear_completed_at: bool,
    pub clear_due_date: bool,
    pub clear_due_time: bool,
    pub clear_task_priority: bool,
    pub clear_parent_task: bool,
    pub clear_teammate: bool,
    pub add_sub_task_ids: Vec<String>,
    pub remove_sub_task_ids: Vec<String>,
    pub add_children: Vec<(TaskChild, Vec<String>)>,
    pub remove_children: Vec<(TaskChild, Vec<String>)>,
}

fn set_opt<T>(qb: &mut QueryBuilder<Postgres>, col: &str, value: Option<T>, clear: bool)
where
    T: for<'q> sqlx::Encode<'q, Postgres> + sqlx::Type<Postgres> + Send + 'static,
{
    match value {
        Some(v) => {
            qb.push(format!(r#", "{col}" = "#)).push_bind(v);
        }
        None if clear => {
            qb.push(format!(r#", "{col}" = NULL"#));
        }
        None => {}
    }
}

/// `updateTask`.
pub async fn update_task(db: &Db, input: UpdateTask) -> Result<models::Task> {
    let mut tx = db.begin().await?;
    let mut qb = QueryBuilder::<Postgres>::new("UPDATE tasks SET updated_at = now()");
    set_opt(&mut qb, "created_by", input.created_by, false);
    set_opt(&mut qb, "completed", input.completed, false);
    set_opt(
        &mut qb,
        "completed_at",
        input.completed_at,
        input.clear_completed_at,
    );
    set_opt(&mut qb, "is_new", input.is_new, false);
    set_opt(&mut qb, "name", input.name, false);
    set_opt(&mut qb, "due_date", input.due_date, input.clear_due_date);
    set_opt(&mut qb, "due_time", input.due_time, input.clear_due_time);
    set_opt(&mut qb, "description", input.description, false);
    set_opt(
        &mut qb,
        "assignee_id",
        input.assignee_id,
        input.clear_teammate,
    );
    set_opt(
        &mut qb,
        "task_priority_id",
        input.task_priority_id,
        input.clear_task_priority,
    );
    set_opt(
        &mut qb,
        "task_parent_id",
        input.task_parent_id,
        input.clear_parent_task,
    );
    qb.push(" WHERE id = ")
        .push_bind(input.id.clone())
        .push(" RETURNING *");
    let task: models::Task = qb
        .build_query_as()
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| Error::NotFound(format!("tasks {}", input.id)))?;

    // Edges: removals first, then additions.
    if !input.remove_sub_task_ids.is_empty() {
        sqlx::query("UPDATE tasks SET task_parent_id = NULL, updated_at = now() WHERE task_parent_id = $1 AND id = ANY($2)")
            .bind(&task.id)
            .bind(&input.remove_sub_task_ids)
            .execute(&mut *tx)
            .await?;
    }
    for (child, ids) in input
        .remove_children
        .iter()
        .filter(|(_, ids)| !ids.is_empty())
    {
        // `task_id` is required on every child table, so a child removed from
        // its task cannot survive on its own.
        let sql = format!(
            r#"DELETE FROM "{}" WHERE task_id = $1 AND id = ANY($2)"#,
            child.table()
        );
        sqlx::query(sqlx::AssertSqlSafe(sql))
            .bind(&task.id)
            .bind(ids)
            .execute(&mut *tx)
            .await?;
    }
    if !input.add_sub_task_ids.is_empty() {
        sqlx::query("UPDATE tasks SET task_parent_id = $1, updated_at = now() WHERE id = ANY($2)")
            .bind(&task.id)
            .bind(&input.add_sub_task_ids)
            .execute(&mut *tx)
            .await?;
    }
    for (child, ids) in input.add_children.iter().filter(|(_, ids)| !ids.is_empty()) {
        let sql = format!(
            r#"UPDATE "{}" SET task_id = $1, updated_at = now() WHERE id = ANY($2)"#,
            child.table()
        );
        sqlx::query(sqlx::AssertSqlSafe(sql))
            .bind(&task.id)
            .bind(ids)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(task)
}

// ---------------------------------------------------------------------------
// Delete / undelete
// ---------------------------------------------------------------------------

/// `DeleteTaskPayload`. `teammate_task` is `None` when the task was not in
/// anyone's My Tasks.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteTaskResult {
    pub teammate_task: Option<models::TeammateTask>,
    pub project_tasks: Vec<models::ProjectTask>,
    pub deleted_task: models::DeletedTask,
}

/// `DeleteAllTaskPayload`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteAllTaskResult {
    pub teammate_tasks: Vec<models::TeammateTask>,
    pub project_tasks: Vec<models::ProjectTask>,
    pub deleted_tasks: Vec<models::DeletedTask>,
}

/// `UndeleteTaskPayload`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UndeleteTaskResult {
    pub teammate_task: Option<models::TeammateTask>,
    pub project_tasks: Vec<models::ProjectTask>,
    pub deleted_task: models::DeletedTask,
}

pub(crate) struct Removed {
    pub(crate) teammate_tasks: Vec<models::TeammateTask>,
    pub(crate) project_tasks: Vec<models::ProjectTask>,
}

/// Detach tasks from My Tasks, projects and activity feeds. When `archive` says
/// so for a task, the removed rows are copied to the `deleted_*` tables so
/// that undelete can restore them with their ids and timestamps.
pub(crate) async fn detach_tasks(
    conn: &mut PgConnection,
    task_ids: &[String],
    archive: impl Fn(&str) -> bool,
) -> Result<Removed> {
    let mut teammate_tasks: Vec<models::TeammateTask> =
        sqlx::query_as("DELETE FROM teammate_tasks WHERE task_id = ANY($1) RETURNING *")
            .bind(task_ids)
            .fetch_all(&mut *conn)
            .await?;
    teammate_tasks.sort_by(|a, b| a.id.cmp(&b.id));
    for t in teammate_tasks.iter().filter(|t| archive(&t.task_id)) {
        sqlx::query(
            r#"INSERT INTO deleted_teammate_tasks
                 (id, teammate_task_id, task_id, teammate_id, workspace_id, teammate_task_section_id,
                  teammate_task_created_at, teammate_task_updated_at, teammate_task_position)
               VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)"#,
        )
        .bind(models::DeletedTeammateTask::new_id())
        .bind(&t.id)
        .bind(&t.task_id)
        .bind(&t.teammate_id)
        .bind(&t.workspace_id)
        .bind(&t.teammate_task_section_id)
        .bind(t.created_at)
        .bind(t.updated_at)
        .bind(t.position)
        .execute(&mut *conn)
        .await?;
    }

    let mut project_tasks: Vec<models::ProjectTask> =
        sqlx::query_as("DELETE FROM project_tasks WHERE task_id = ANY($1) RETURNING *")
            .bind(task_ids)
            .fetch_all(&mut *conn)
            .await?;
    project_tasks.sort_by(|a, b| a.id.cmp(&b.id));
    for p in project_tasks.iter().filter(|p| archive(&p.task_id)) {
        sqlx::query(
            r#"INSERT INTO deleted_project_tasks
                 (id, project_task_id, project_id, task_id, project_task_section_id,
                  project_task_created_at, project_task_updated_at, project_task_position)
               VALUES ($1, $2, $3, $4, $5, $6, $7, $8)"#,
        )
        .bind(models::DeletedProjectTask::new_id())
        .bind(&p.id)
        .bind(&p.project_id)
        .bind(&p.task_id)
        .bind(&p.project_task_section_id)
        .bind(p.created_at)
        .bind(p.updated_at)
        .bind(p.position)
        .execute(&mut *conn)
        .await?;
    }

    let activity: Vec<models::TaskActivityTask> =
        sqlx::query_as("DELETE FROM task_activity_tasks WHERE task_id = ANY($1) RETURNING *")
            .bind(task_ids)
            .fetch_all(&mut *conn)
            .await?;
    for t in activity.iter().filter(|t| archive(&t.task_id)) {
        sqlx::query(
            r#"INSERT INTO deleted_task_activity_tasks
                 (id, task_id, task_activity_id, task_activity_task_id,
                  task_activity_task_created_at, task_activity_task_updated_at)
               VALUES ($1, $2, $3, $4, $5, $6)"#,
        )
        .bind(models::DeletedTaskActivityTask::new_id())
        .bind(&t.task_id)
        .bind(&t.task_activity_id)
        .bind(&t.id)
        .bind(t.created_at)
        .bind(t.updated_at)
        .execute(&mut *conn)
        .await?;
    }

    let ws_activity: Vec<models::WorkspaceActivityTask> =
        sqlx::query_as("DELETE FROM workspace_activity_tasks WHERE task_id = ANY($1) RETURNING *")
            .bind(task_ids)
            .fetch_all(&mut *conn)
            .await?;
    for t in ws_activity.iter().filter(|t| archive(&t.task_id)) {
        sqlx::query(
            r#"INSERT INTO deleted_workspace_activity_tasks
                 (id, task_id, workspace_activity_id, workspace_activity_task_id,
                  workspace_activity_task_created_at, workspace_activity_task_updated_at)
               VALUES ($1, $2, $3, $4, $5, $6)"#,
        )
        .bind(models::DeletedWorkspaceActivityTask::new_id())
        .bind(&t.task_id)
        .bind(&t.workspace_activity_id)
        .bind(&t.id)
        .bind(t.created_at)
        .bind(t.updated_at)
        .execute(&mut *conn)
        .await?;
    }

    Ok(Removed {
        teammate_tasks,
        project_tasks,
    })
}

pub(crate) async fn insert_deleted_task(
    conn: &mut PgConnection,
    task_id: &str,
    workspace_id: &str,
) -> Result<models::DeletedTask> {
    Ok(sqlx::query_as(
        "INSERT INTO deleted_tasks (id, task_id, workspace_id) VALUES ($1, $2, $3) RETURNING *",
    )
    .bind(models::DeletedTask::new_id())
    .bind(task_id)
    .bind(workspace_id)
    .fetch_one(conn)
    .await?)
}

/// `deleteTask`: move a task to the trash. The task row stays; its placements
/// (My Tasks, projects, activity) are removed and, unless the task is still
/// `isNew` (never edited), archived for `undeleteTask`.
pub async fn delete_task(db: &Db, task_id: &str, workspace_id: &str) -> Result<DeleteTaskResult> {
    let mut tx = db.begin().await?;
    let task: models::Task = sqlx::query_as("SELECT * FROM tasks WHERE id = $1 FOR UPDATE")
        .bind(task_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| Error::NotFound(format!("tasks {task_id}")))?;
    let removed = detach_tasks(&mut tx, std::slice::from_ref(&task.id), |_| !task.is_new).await?;
    let deleted_task = insert_deleted_task(&mut tx, &task.id, workspace_id).await?;
    tx.commit().await?;
    Ok(DeleteTaskResult {
        teammate_task: removed.teammate_tasks.into_iter().next(),
        project_tasks: removed.project_tasks,
        deleted_task,
    })
}

/// `deleteAllTask`: like `deleteTask` for several tasks; always archives (the
/// bulk path ignores `isNew`). Unknown ids are skipped.
pub async fn delete_all_tasks(
    db: &Db,
    task_ids: &[String],
    workspace_id: &str,
) -> Result<DeleteAllTaskResult> {
    let mut tx = db.begin().await?;
    let ids: Vec<String> =
        sqlx::query_scalar("SELECT id FROM tasks WHERE id = ANY($1) ORDER BY id FOR UPDATE")
            .bind(task_ids)
            .fetch_all(&mut *tx)
            .await?;
    let removed = detach_tasks(&mut tx, &ids, |_| true).await?;
    let mut deleted_tasks = Vec::with_capacity(ids.len());
    for id in &ids {
        deleted_tasks.push(insert_deleted_task(&mut tx, id, workspace_id).await?);
    }
    tx.commit().await?;
    Ok(DeleteAllTaskResult {
        teammate_tasks: removed.teammate_tasks,
        project_tasks: removed.project_tasks,
        deleted_tasks,
    })
}

/// `undeleteTask`: restore everything `deleteTask` archived (same ids and
/// timestamps) and take the task out of the trash.
pub async fn undelete_task(db: &Db, task_id: &str) -> Result<UndeleteTaskResult> {
    let mut tx = db.begin().await?;
    let res = undelete_task_in(&mut tx, task_id).await?;
    tx.commit().await?;
    Ok(res)
}

/// [`undelete_task`] inside the caller's transaction (bulk undo).
pub(crate) async fn undelete_task_in(
    tx: &mut PgConnection,
    task_id: &str,
) -> Result<UndeleteTaskResult> {
    let deleted: Vec<models::DeletedTask> = sqlx::query_as(
        "SELECT * FROM deleted_tasks WHERE task_id = $1 ORDER BY created_at, id FOR UPDATE",
    )
    .bind(task_id)
    .fetch_all(&mut *tx)
    .await?;
    let Some(deleted_task) = deleted.into_iter().next() else {
        return Err(Error::NotFound(format!("deleted_tasks for task {task_id}")));
    };

    let dtt: Vec<models::DeletedTeammateTask> =
        sqlx::query_as("DELETE FROM deleted_teammate_tasks WHERE task_id = $1 RETURNING *")
            .bind(task_id)
            .fetch_all(&mut *tx)
            .await?;
    let mut teammate_tasks = Vec::with_capacity(dtt.len());
    for d in &dtt {
        let t: models::TeammateTask = sqlx::query_as(
            r#"INSERT INTO teammate_tasks
                 (id, task_id, teammate_id, workspace_id, teammate_task_section_id, created_at, updated_at, position)
               VALUES ($1, $2, $3, $4, $5, $6, $7, $8) RETURNING *"#,
        )
        .bind(&d.teammate_task_id)
        .bind(&d.task_id)
        .bind(&d.teammate_id)
        .bind(&d.workspace_id)
        .bind(&d.teammate_task_section_id)
        .bind(d.teammate_task_created_at)
        .bind(d.teammate_task_updated_at)
        .bind(d.teammate_task_position)
        .fetch_one(&mut *tx)
        .await?;
        teammate_tasks.push(t);
    }

    let dpt: Vec<models::DeletedProjectTask> =
        sqlx::query_as("DELETE FROM deleted_project_tasks WHERE task_id = $1 RETURNING *")
            .bind(task_id)
            .fetch_all(&mut *tx)
            .await?;
    let mut project_tasks = Vec::with_capacity(dpt.len());
    for d in &dpt {
        let p: models::ProjectTask = sqlx::query_as(
            r#"INSERT INTO project_tasks
                 (id, project_id, task_id, project_task_section_id, created_at, updated_at, position)
               VALUES ($1, $2, $3, $4, $5, $6, $7) RETURNING *"#,
        )
        .bind(&d.project_task_id)
        .bind(&d.project_id)
        .bind(&d.task_id)
        .bind(&d.project_task_section_id)
        .bind(d.project_task_created_at)
        .bind(d.project_task_updated_at)
        .bind(d.project_task_position)
        .fetch_one(&mut *tx)
        .await?;
        project_tasks.push(p);
    }
    project_tasks.sort_by(|a, b| a.id.cmp(&b.id));

    let dta: Vec<models::DeletedTaskActivityTask> =
        sqlx::query_as("DELETE FROM deleted_task_activity_tasks WHERE task_id = $1 RETURNING *")
            .bind(task_id)
            .fetch_all(&mut *tx)
            .await?;
    for d in &dta {
        sqlx::query(
            r#"INSERT INTO task_activity_tasks (id, task_id, task_activity_id, created_at, updated_at)
               VALUES ($1, $2, $3, $4, $5)"#,
        )
        .bind(&d.task_activity_task_id)
        .bind(&d.task_id)
        .bind(&d.task_activity_id)
        .bind(d.task_activity_task_created_at)
        .bind(d.task_activity_task_updated_at)
        .execute(&mut *tx)
        .await?;
    }

    let dwa: Vec<models::DeletedWorkspaceActivityTask> = sqlx::query_as(
        "DELETE FROM deleted_workspace_activity_tasks WHERE task_id = $1 RETURNING *",
    )
    .bind(task_id)
    .fetch_all(&mut *tx)
    .await?;
    for d in &dwa {
        sqlx::query(
            r#"INSERT INTO workspace_activity_tasks (id, task_id, workspace_activity_id, created_at, updated_at)
               VALUES ($1, $2, $3, $4, $5)"#,
        )
        .bind(&d.workspace_activity_task_id)
        .bind(&d.task_id)
        .bind(&d.workspace_activity_id)
        .bind(d.workspace_activity_task_created_at)
        .bind(d.workspace_activity_task_updated_at)
        .execute(&mut *tx)
        .await?;
    }

    sqlx::query("DELETE FROM deleted_tasks WHERE task_id = $1")
        .bind(task_id)
        .execute(&mut *tx)
        .await?;
    Ok(UndeleteTaskResult {
        teammate_task: teammate_tasks.into_iter().next(),
        project_tasks,
        deleted_task,
    })
}

// ---------------------------------------------------------------------------
// Assign / unassign
// ---------------------------------------------------------------------------

/// `AssignTaskPayload`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssignTaskResult {
    pub task: models::Task,
    pub teammate_task: models::TeammateTask,
}

/// `UnassignTaskPayload`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UnassignTaskResult {
    pub task: models::Task,
    pub teammate_task_id: String,
}

/// `assignTask`: set the assignee, drop the task from the previous assignee's
/// My Tasks and put it in the new assignee's "Recently assigned" section
/// (`teammate_task_sections.assigned`) of the workspace.
pub async fn assign_task(
    db: &Db,
    task_id: &str,
    assignee_id: &str,
    workspace_id: &str,
) -> Result<AssignTaskResult> {
    let mut tx = db.begin().await?;
    let task: models::Task = sqlx::query_as(
        "UPDATE tasks SET assignee_id = $2, updated_at = now() WHERE id = $1 RETURNING *",
    )
    .bind(task_id)
    .bind(assignee_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| Error::NotFound(format!("tasks {task_id}")))?;
    sqlx::query("DELETE FROM teammate_tasks WHERE task_id = $1")
        .bind(task_id)
        .execute(&mut *tx)
        .await?;
    let section_id: String = sqlx::query_scalar(
        r#"SELECT id FROM teammate_task_sections
           WHERE teammate_id = $1 AND workspace_id = $2 AND assigned ORDER BY created_at, id LIMIT 1"#,
    )
    .bind(assignee_id)
    .bind(workspace_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| Error::NotFound(format!("assigned section of teammate {assignee_id}")))?;
    let teammate_task: models::TeammateTask = sqlx::query_as(
        r#"INSERT INTO teammate_tasks (id, task_id, teammate_id, teammate_task_section_id, workspace_id)
           VALUES ($1, $2, $3, $4, $5) RETURNING *"#,
    )
    .bind(models::TeammateTask::new_id())
    .bind(task_id)
    .bind(assignee_id)
    .bind(&section_id)
    .bind(workspace_id)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(AssignTaskResult {
        task,
        teammate_task,
    })
}

/// `unassignTask`: clear the assignee and remove the task from their My Tasks.
pub async fn unassign_task(db: &Db, task_id: &str) -> Result<UnassignTaskResult> {
    let mut tx = db.begin().await?;
    let task: models::Task = sqlx::query_as(
        "UPDATE tasks SET assignee_id = NULL, updated_at = now() WHERE id = $1 RETURNING *",
    )
    .bind(task_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| Error::NotFound(format!("tasks {task_id}")))?;
    let teammate_task_id: String =
        sqlx::query_scalar("SELECT id FROM teammate_tasks WHERE task_id = $1 ORDER BY id LIMIT 1")
            .bind(task_id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(|| Error::NotFound(format!("teammate_tasks for task {task_id}")))?;
    sqlx::query("DELETE FROM teammate_tasks WHERE id = $1")
        .bind(&teammate_task_id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(UnassignTaskResult {
        task,
        teammate_task_id,
    })
}
