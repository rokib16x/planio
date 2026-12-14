//! Moving tasks to and from the trash (`deleted_*` tables), as the section
//! operations need it. The row-level effects are the same as the task
//! domain's own delete/undelete so both paths agree:
//!
//! delete: every `teammate_tasks`, `project_tasks`, `task_activity_tasks` and
//! `workspace_activity_tasks` row of the tasks is removed and copied (id and
//! timestamps included) to its `deleted_*` table, and one `deleted_tasks` row
//! is added per task. The `tasks` rows themselves stay.
//!
//! undelete: the reverse; rows get their original ids and timestamps back and
//! the `deleted_*` rows (including `deleted_tasks`) are removed.

use sqlx::PgConnection;

use crate::{
    Result,
    id::Prefixed,
    models::{
        DeletedProjectTask, DeletedTask, DeletedTaskActivityTask, DeletedTeammateTask,
        DeletedWorkspaceActivityTask, ProjectTask, TeammateTask,
    },
};

/// `(id, task_id, activity_id, created_at, updated_at)` of an activity join row.
type ActivityRow = (
    String,
    String,
    String,
    chrono::DateTime<chrono::Utc>,
    chrono::DateTime<chrono::Utc>,
);

#[derive(Debug, Default)]
pub struct Trashed {
    pub teammate_tasks: Vec<TeammateTask>,
    pub project_tasks: Vec<ProjectTask>,
    pub deleted_tasks: Vec<DeletedTask>,
}

#[derive(Debug, Default)]
pub struct Restored {
    pub teammate_tasks: Vec<TeammateTask>,
    pub project_tasks: Vec<ProjectTask>,
    pub deleted_tasks: Vec<DeletedTask>,
}

/// Where restored rows go. Only rows that belong to the new section's owner
/// (same teammate and workspace, or same project) are re-targeted to it; the
/// others go back to the section they were deleted from. In the usual case (a
/// task has one teammate task and is in one project) every row is re-targeted.
#[derive(Debug, Default, Clone, Copy)]
pub struct Target<'a> {
    /// `(section_id, teammate_id, workspace_id)`
    pub teammate_section: Option<(&'a str, &'a str, &'a str)>,
    /// `(section_id, project_id)`
    pub project_section: Option<(&'a str, &'a str)>,
}

/// `DeleteAll`: move the tasks' join rows into the trash.
pub async fn delete_all(
    conn: &mut PgConnection,
    task_ids: &[String],
    workspace_id: &str,
) -> Result<Trashed> {
    let task_ids: Vec<String> =
        sqlx::query_scalar("SELECT id FROM tasks WHERE id = ANY($1) ORDER BY id")
            .bind(task_ids)
            .fetch_all(&mut *conn)
            .await?;

    let teammate_tasks: Vec<TeammateTask> =
        sqlx::query_as("DELETE FROM teammate_tasks WHERE task_id = ANY($1) RETURNING *")
            .bind(&task_ids)
            .fetch_all(&mut *conn)
            .await?;
    let mut teammate_tasks = teammate_tasks;
    teammate_tasks.sort_by(|a, b| a.id.cmp(&b.id));
    for t in &teammate_tasks {
        sqlx::query(
            "INSERT INTO deleted_teammate_tasks (id, teammate_task_id, task_id, teammate_id, workspace_id, \
             teammate_task_section_id, teammate_task_created_at, teammate_task_updated_at, teammate_task_position) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
        )
        .bind(DeletedTeammateTask::new_id())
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

    let mut project_tasks: Vec<ProjectTask> =
        sqlx::query_as("DELETE FROM project_tasks WHERE task_id = ANY($1) RETURNING *")
            .bind(&task_ids)
            .fetch_all(&mut *conn)
            .await?;
    project_tasks.sort_by(|a, b| a.id.cmp(&b.id));
    for p in &project_tasks {
        sqlx::query(
            "INSERT INTO deleted_project_tasks (id, project_task_id, project_id, task_id, \
             project_task_section_id, project_task_created_at, project_task_updated_at, project_task_position) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
        )
        .bind(DeletedProjectTask::new_id())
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

    let rows: Vec<ActivityRow> = sqlx::query_as(
        "DELETE FROM task_activity_tasks WHERE task_id = ANY($1) \
             RETURNING id, task_id, task_activity_id, created_at, updated_at",
    )
    .bind(&task_ids)
    .fetch_all(&mut *conn)
    .await?;
    for (id, task_id, activity_id, created_at, updated_at) in rows {
        sqlx::query(
            "INSERT INTO deleted_task_activity_tasks (id, task_activity_task_id, task_id, task_activity_id, \
             task_activity_task_created_at, task_activity_task_updated_at) VALUES ($1, $2, $3, $4, $5, $6)",
        )
        .bind(DeletedTaskActivityTask::new_id())
        .bind(id)
        .bind(task_id)
        .bind(activity_id)
        .bind(created_at)
        .bind(updated_at)
        .execute(&mut *conn)
        .await?;
    }

    let rows: Vec<ActivityRow> = sqlx::query_as(
        "DELETE FROM workspace_activity_tasks WHERE task_id = ANY($1) \
             RETURNING id, task_id, workspace_activity_id, created_at, updated_at",
    )
    .bind(&task_ids)
    .fetch_all(&mut *conn)
    .await?;
    for (id, task_id, activity_id, created_at, updated_at) in rows {
        sqlx::query(
            "INSERT INTO deleted_workspace_activity_tasks (id, workspace_activity_task_id, task_id, \
             workspace_activity_id, workspace_activity_task_created_at, workspace_activity_task_updated_at) \
             VALUES ($1, $2, $3, $4, $5, $6)",
        )
        .bind(DeletedWorkspaceActivityTask::new_id())
        .bind(id)
        .bind(task_id)
        .bind(activity_id)
        .bind(created_at)
        .bind(updated_at)
        .execute(&mut *conn)
        .await?;
    }

    let mut deleted_tasks = Vec::with_capacity(task_ids.len());
    for task_id in &task_ids {
        let d: DeletedTask = sqlx::query_as(
            "INSERT INTO deleted_tasks (id, task_id, workspace_id) VALUES ($1, $2, $3) RETURNING *",
        )
        .bind(DeletedTask::new_id())
        .bind(task_id)
        .bind(workspace_id)
        .fetch_one(&mut *conn)
        .await?;
        deleted_tasks.push(d);
    }

    Ok(Trashed {
        teammate_tasks,
        project_tasks,
        deleted_tasks,
    })
}

/// `UndeleteAll`: restore the tasks' join rows from the trash.
pub async fn undelete_all(
    conn: &mut PgConnection,
    task_ids: &[String],
    target: Target<'_>,
) -> Result<Restored> {
    let deleted: Vec<DeletedTeammateTask> =
        sqlx::query_as("DELETE FROM deleted_teammate_tasks WHERE task_id = ANY($1) RETURNING *")
            .bind(task_ids)
            .fetch_all(&mut *conn)
            .await?;
    let mut deleted = deleted;
    deleted.sort_by(|a, b| a.id.cmp(&b.id));
    let mut teammate_tasks = Vec::with_capacity(deleted.len());
    for d in &deleted {
        let section = match target.teammate_section {
            Some((s, tm, ws)) if tm == d.teammate_id && ws == d.workspace_id => s,
            _ => &d.teammate_task_section_id,
        };
        // The old position: its place in the old section, and the old relative
        // order in the (new, empty) section of an undeleted section.
        let position = d.teammate_task_position;
        let t: TeammateTask = sqlx::query_as(
            "INSERT INTO teammate_tasks (id, task_id, teammate_id, workspace_id, teammate_task_section_id, \
             created_at, updated_at, position) VALUES ($1, $2, $3, $4, $5, $6, $7, $8) RETURNING *",
        )
        .bind(&d.teammate_task_id)
        .bind(&d.task_id)
        .bind(&d.teammate_id)
        .bind(&d.workspace_id)
        .bind(section)
        .bind(d.teammate_task_created_at)
        .bind(d.teammate_task_updated_at)
        .bind(position)
        .fetch_one(&mut *conn)
        .await?;
        teammate_tasks.push(t);
    }

    let mut deleted: Vec<DeletedProjectTask> =
        sqlx::query_as("DELETE FROM deleted_project_tasks WHERE task_id = ANY($1) RETURNING *")
            .bind(task_ids)
            .fetch_all(&mut *conn)
            .await?;
    deleted.sort_by(|a, b| a.id.cmp(&b.id));
    let mut project_tasks = Vec::with_capacity(deleted.len());
    for d in &deleted {
        let section = match target.project_section {
            Some((s, project)) if project == d.project_id => s,
            _ => &d.project_task_section_id,
        };
        let position = d.project_task_position;
        let p: ProjectTask = sqlx::query_as(
            "INSERT INTO project_tasks (id, task_id, project_id, project_task_section_id, created_at, updated_at, position) \
             VALUES ($1, $2, $3, $4, $5, $6, $7) RETURNING *",
        )
        .bind(&d.project_task_id)
        .bind(&d.task_id)
        .bind(&d.project_id)
        .bind(section)
        .bind(d.project_task_created_at)
        .bind(d.project_task_updated_at)
        .bind(position)
        .fetch_one(&mut *conn)
        .await?;
        project_tasks.push(p);
    }

    sqlx::query(
        "WITH d AS (DELETE FROM deleted_task_activity_tasks WHERE task_id = ANY($1) RETURNING *) \
         INSERT INTO task_activity_tasks (id, task_id, task_activity_id, created_at, updated_at) \
         SELECT task_activity_task_id, task_id, task_activity_id, task_activity_task_created_at, \
                task_activity_task_updated_at FROM d",
    )
    .bind(task_ids)
    .execute(&mut *conn)
    .await?;

    sqlx::query(
        "WITH d AS (DELETE FROM deleted_workspace_activity_tasks WHERE task_id = ANY($1) RETURNING *) \
         INSERT INTO workspace_activity_tasks (id, task_id, workspace_activity_id, created_at, updated_at) \
         SELECT workspace_activity_task_id, task_id, workspace_activity_id, workspace_activity_task_created_at, \
                workspace_activity_task_updated_at FROM d",
    )
    .bind(task_ids)
    .execute(&mut *conn)
    .await?;

    let mut deleted_tasks: Vec<DeletedTask> =
        sqlx::query_as("DELETE FROM deleted_tasks WHERE task_id = ANY($1) RETURNING *")
            .bind(task_ids)
            .fetch_all(&mut *conn)
            .await?;
    deleted_tasks.sort_by(|a, b| a.id.cmp(&b.id));

    Ok(Restored {
        teammate_tasks,
        project_tasks,
        deleted_tasks,
    })
}
