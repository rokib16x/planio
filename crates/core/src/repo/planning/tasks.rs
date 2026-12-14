//! Task actions: timeline dates, kinds (milestone, approval), dependencies,
//! creating a task on the timeline, duplicate, follow-up, make a subtask,
//! convert to a project and merge duplicates.
//!
//! The caller checks access with [`super::task_write_access`] (or
//! [`super::project_write_access`] for a project).

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::PgConnection;

use super::{projects::copy_tags, views::TaskDependency};
use crate::{
    Error, Result,
    db::Db,
    id::{Prefixed, new_id},
    models::{self, ProjectTask, Task},
    repo::tasks::{default_description, insert_first_feed},
};

/// Id prefix of `task_dependencies` rows.
pub const DEPENDENCY_PREFIX: &str = "0PD";

pub const KINDS: [&str; 3] = ["TASK", "MILESTONE", "APPROVAL"];

async fn task(conn: &mut PgConnection, id: &str) -> Result<Task> {
    sqlx::query_as("SELECT * FROM tasks WHERE id = $1")
        .bind(id)
        .fetch_optional(conn)
        .await?
        .ok_or_else(|| Error::NotFound(format!("tasks {id}")))
}

/// `setTaskDates`: `None` leaves a date unchanged, `Some(None)` clears it. The
/// start date may not be after the due date (a milestone has no start date).
pub async fn set_dates(
    db: &Db,
    task_id: &str,
    start: Option<Option<DateTime<Utc>>>,
    due: Option<Option<DateTime<Utc>>>,
) -> Result<Task> {
    let mut tx = db.begin().await?;
    let t = task(&mut tx, task_id).await?;
    let start = start.unwrap_or(t.start_date);
    let due = due.unwrap_or(t.due_date);
    if let (Some(s), Some(d)) = (start, due)
        && s.date_naive() > d.date_naive()
    {
        return Err(Error::Invalid(
            "the start date is after the due date".into(),
        ));
    }
    let start = if t.task_kind == "MILESTONE" {
        None
    } else {
        start
    };
    let row: Task = sqlx::query_as(
        "UPDATE tasks SET start_date = $2, due_date = $3, updated_at = now() WHERE id = $1 RETURNING *",
    )
    .bind(task_id)
    .bind(start)
    .bind(due)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(row)
}

/// `setTaskKind` ("Mark as Milestone" / "Mark as Approval", or back to a task).
pub async fn set_kind(db: &Db, task_id: &str, kind: &str) -> Result<Task> {
    if !KINDS.contains(&kind) {
        return Err(Error::Invalid(format!("unknown task kind {kind}")));
    }
    let mut tx = db.begin().await?;
    // A milestone is a point in time: it keeps its due date only.
    let row: Task = sqlx::query_as(
        r#"UPDATE tasks SET task_kind = $2,
                  start_date = CASE WHEN $2 = 'MILESTONE' THEN NULL ELSE start_date END,
                  due_date = CASE WHEN $2 = 'MILESTONE' THEN COALESCE(due_date, start_date) ELSE due_date END,
                  updated_at = now()
           WHERE id = $1 RETURNING *"#,
    )
    .bind(task_id)
    .bind(kind)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| Error::NotFound(format!("tasks {task_id}")))?;
    tx.commit().await?;
    Ok(row)
}

/// `createTaskDependency`: `task_id` depends on (is blocked by)
/// `depends_on_task_id`. Cycles are refused.
pub async fn add_dependency(
    db: &Db,
    viewer: &str,
    task_id: &str,
    depends_on_task_id: &str,
) -> Result<TaskDependency> {
    if task_id == depends_on_task_id {
        return Err(Error::Invalid("a task cannot depend on itself".into()));
    }
    let mut tx = db.begin().await?;
    // Would `depends_on_task_id` (transitively) depend on `task_id`?
    let cycle: bool = sqlx::query_scalar(
        r#"WITH RECURSIVE up(id) AS (
             SELECT depends_on_task_id FROM task_dependencies WHERE task_id = $1
             UNION SELECT d.depends_on_task_id FROM task_dependencies d JOIN up ON d.task_id = up.id
           ) SELECT EXISTS (SELECT 1 FROM up WHERE id = $2)"#,
    )
    .bind(depends_on_task_id)
    .bind(task_id)
    .fetch_one(&mut *tx)
    .await?;
    if cycle {
        return Err(Error::Invalid(
            "that dependency would create a cycle".into(),
        ));
    }
    let row = sqlx::query_as(
        r#"INSERT INTO task_dependencies (id, task_id, depends_on_task_id, created_by)
           VALUES ($1, $2, $3, $4) RETURNING *"#,
    )
    .bind(new_id(DEPENDENCY_PREFIX))
    .bind(task_id)
    .bind(depends_on_task_id)
    .bind(viewer)
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| match Error::from(e) {
        Error::Conflict(_) => Error::Conflict("the tasks already depend on each other".into()),
        e => e,
    })?;
    tx.commit().await?;
    Ok(row)
}

pub async fn dependency(db: &Db, id: &str) -> Result<TaskDependency> {
    sqlx::query_as("SELECT * FROM task_dependencies WHERE id = $1")
        .bind(id)
        .fetch_optional(db)
        .await?
        .ok_or_else(|| Error::NotFound(format!("task_dependencies {id}")))
}

pub async fn delete_dependency(db: &Db, id: &str) -> Result<TaskDependency> {
    let row = dependency(db, id).await?;
    sqlx::query("DELETE FROM task_dependencies WHERE id = $1")
        .bind(id)
        .execute(db)
        .await?;
    Ok(row)
}

/// A new task with a name and dates, placed at the end of a project section
/// (drawing on a timeline row). The caller checks the project.
pub async fn create_in_section(
    db: &Db,
    viewer: &str,
    project_id: &str,
    section_id: &str,
    name: &str,
    start: Option<DateTime<Utc>>,
    due: Option<DateTime<Utc>>,
) -> Result<(Task, ProjectTask)> {
    let mut tx = db.begin().await?;
    let ok: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM project_task_sections WHERE id = $1 AND project_id = $2)",
    )
    .bind(section_id)
    .bind(project_id)
    .fetch_one(&mut *tx)
    .await?;
    if !ok {
        return Err(Error::Invalid("the section is not in the project".into()));
    }
    if let (Some(s), Some(d)) = (start, due)
        && s > d
    {
        return Err(Error::Invalid(
            "the start date is after the due date".into(),
        ));
    }
    let t: Task = sqlx::query_as(
        r#"INSERT INTO tasks (id, created_by, name, description, start_date, due_date)
           VALUES ($1, $2, $3, $4, $5, $6) RETURNING *"#,
    )
    .bind(Task::new_id())
    .bind(viewer)
    .bind(name.trim())
    .bind(default_description())
    .bind(start)
    .bind(due)
    .fetch_one(&mut *tx)
    .await?;
    insert_first_feed(&mut tx, &t.id, viewer).await?;
    let pt: ProjectTask = sqlx::query_as(
        r#"INSERT INTO project_tasks (id, project_id, project_task_section_id, task_id)
           VALUES ($1, $2, $3, $4) RETURNING *"#,
    )
    .bind(ProjectTask::new_id())
    .bind(project_id)
    .bind(section_id)
    .bind(&t.id)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok((t, pt))
}

/// What `duplicateTask` copies.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DuplicateTask {
    pub name: String,
    pub assignee: bool,
    pub description: bool,
    pub subtasks: bool,
    pub collaborators: bool,
    pub tags: bool,
    /// The projects (and sections) the task is in, right after the original.
    pub projects: bool,
    pub dates: bool,
    pub dependencies: bool,
}

/// The result of creating a task from another: the new task, its project
/// placements, and the assignment to make with `assignTask`.
#[derive(Debug, Clone)]
pub struct NewTask {
    pub task: Task,
    pub project_tasks: Vec<ProjectTask>,
    pub assignee_id: Option<String>,
}

/// Add the collaborators of `from` to `to`.
async fn copy_collaborators(conn: &mut PgConnection, from: &str, to: &str) -> Result<()> {
    let ids: Vec<String> = sqlx::query_scalar(
        "SELECT teammate_id FROM task_collaborators WHERE task_id = $1 EXCEPT SELECT teammate_id FROM task_collaborators WHERE task_id = $2",
    )
    .bind(from)
    .bind(to)
    .fetch_all(&mut *conn)
    .await?;
    for teammate in ids {
        sqlx::query(
            "INSERT INTO task_collaborators (id, task_id, teammate_id) VALUES ($1, $2, $3)",
        )
        .bind(models::TaskCollaborator::new_id())
        .bind(to)
        .bind(teammate)
        .execute(&mut *conn)
        .await?;
    }
    Ok(())
}

async fn copy_subtasks(
    conn: &mut PgConnection,
    viewer: &str,
    from: &str,
    to: &str,
    o: &DuplicateTask,
) -> Result<()> {
    let subs: Vec<Task> = sqlx::query_as(
        "SELECT * FROM tasks WHERE task_parent_id = $1 ORDER BY position, created_at, id",
    )
    .bind(from)
    .fetch_all(&mut *conn)
    .await?;
    for s in subs {
        let id = Task::new_id();
        sqlx::query(
            r#"INSERT INTO tasks (id, created_by, name, description, task_parent_id, task_priority_id,
                                  assignee_id, due_date, due_time, start_date, task_kind, completed, completed_at)
               VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13)"#,
        )
        .bind(&id)
        .bind(viewer)
        .bind(&s.name)
        .bind(if o.description {
            s.description.clone()
        } else {
            default_description()
        })
        .bind(to)
        .bind(&s.task_priority_id)
        .bind(if o.assignee { s.assignee_id.clone() } else { None })
        .bind(if o.dates { s.due_date } else { None })
        .bind(if o.dates { s.due_time } else { None })
        .bind(if o.dates { s.start_date } else { None })
        .bind(&s.task_kind)
        .bind(s.completed)
        .bind(s.completed_at)
        .execute(&mut *conn)
        .await?;
        insert_first_feed(conn, &id, viewer).await?;
        if o.tags {
            copy_tags(conn, &s.id, &id).await?;
        }
        crate::repo::fields::io::copy_values(conn, &s.id, &id, None).await?;
        Box::pin(copy_subtasks(conn, viewer, &s.id, &id, o)).await?;
    }
    Ok(())
}

/// `duplicateTask`: a copy of the task with the chosen parts. Projects the
/// viewer may not see or change are skipped.
pub async fn duplicate(db: &Db, viewer: &str, task_id: &str, o: DuplicateTask) -> Result<NewTask> {
    let name = o.name.trim();
    if name.is_empty() {
        return Err(Error::Invalid("the task needs a name".into()));
    }
    let writable_projects: Vec<String> = sqlx::query_scalar(
        r#"SELECT pt.project_id FROM project_tasks pt JOIN projects p ON p.id = pt.project_id
           WHERE pt.task_id = $1 AND p.archived_at IS NULL AND planio_project_visible(p.id, $2)"#,
    )
    .bind(task_id)
    .bind(viewer)
    .fetch_all(db)
    .await?;
    let mut tx = db.begin().await?;
    let src = task(&mut tx, task_id).await?;
    let id = Task::new_id();
    let t: Task = sqlx::query_as(
        r#"INSERT INTO tasks (id, created_by, name, description, task_parent_id, task_priority_id,
                              due_date, due_time, start_date, task_kind)
           VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10) RETURNING *"#,
    )
    .bind(&id)
    .bind(viewer)
    .bind(name)
    .bind(if o.description {
        src.description.clone()
    } else {
        default_description()
    })
    .bind(&src.task_parent_id)
    .bind(&src.task_priority_id)
    .bind(if o.dates { src.due_date } else { None })
    .bind(if o.dates { src.due_time } else { None })
    .bind(if o.dates { src.start_date } else { None })
    .bind(&src.task_kind)
    .fetch_one(&mut *tx)
    .await?;
    insert_first_feed(&mut tx, &id, viewer).await?;
    if o.tags {
        copy_tags(&mut tx, &src.id, &id).await?;
    }
    crate::repo::fields::io::copy_values(&mut tx, &src.id, &id, None).await?;
    if o.collaborators {
        copy_collaborators(&mut tx, &src.id, &id).await?;
    }
    if o.subtasks {
        copy_subtasks(&mut tx, viewer, &src.id, &id, &o).await?;
    }
    if o.dependencies {
        for (a, b) in [
            ("task_id", "depends_on_task_id"),
            ("depends_on_task_id", "task_id"),
        ] {
            let others: Vec<String> = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
                "SELECT {b} FROM task_dependencies WHERE {a} = $1"
            )))
            .bind(&src.id)
            .fetch_all(&mut *tx)
            .await?;
            for other in others {
                let (x, y) = if a == "task_id" {
                    (id.clone(), other)
                } else {
                    (other, id.clone())
                };
                sqlx::query(
                    "INSERT INTO task_dependencies (id, task_id, depends_on_task_id, created_by) VALUES ($1, $2, $3, $4) ON CONFLICT DO NOTHING",
                )
                .bind(new_id(DEPENDENCY_PREFIX))
                .bind(x)
                .bind(y)
                .bind(viewer)
                .execute(&mut *tx)
                .await?;
            }
        }
    }
    let mut project_tasks = Vec::new();
    if o.projects && src.task_parent_id.is_none() {
        let placements: Vec<ProjectTask> =
            sqlx::query_as("SELECT * FROM project_tasks WHERE task_id = $1 ORDER BY id")
                .bind(&src.id)
                .fetch_all(&mut *tx)
                .await?;
        for p in placements
            .into_iter()
            .filter(|p| writable_projects.contains(&p.project_id))
        {
            project_tasks.push(place_after(&mut tx, &p, &id).await?);
        }
    }
    tx.commit().await?;
    Ok(NewTask {
        task: t,
        project_tasks,
        assignee_id: if o.assignee { src.assignee_id } else { None },
    })
}

/// Place `task_id` in the section of `after`, right below it.
async fn place_after(
    conn: &mut PgConnection,
    after: &ProjectTask,
    task_id: &str,
) -> Result<ProjectTask> {
    let next: Option<f64> = sqlx::query_scalar(
        r#"SELECT MIN(position) FROM project_tasks
           WHERE project_task_section_id = $1 AND position > $2"#,
    )
    .bind(&after.project_task_section_id)
    .bind(after.position)
    .fetch_one(&mut *conn)
    .await?;
    let position = match next {
        Some(n) => (after.position + n) / 2.0,
        None => after.position + 1.0,
    };
    Ok(sqlx::query_as(
        r#"INSERT INTO project_tasks (id, project_id, project_task_section_id, task_id, position)
           VALUES ($1, $2, $3, $4, $5) RETURNING *"#,
    )
    .bind(ProjectTask::new_id())
    .bind(&after.project_id)
    .bind(&after.project_task_section_id)
    .bind(task_id)
    .bind(position)
    .fetch_one(&mut *conn)
    .await?)
}

/// `createFollowUpTask`: a new task in the same projects and sections (right
/// after the original), with its own name, assignee and due date.
pub async fn follow_up(
    db: &Db,
    viewer: &str,
    task_id: &str,
    name: &str,
    assignee_id: Option<String>,
    due: Option<DateTime<Utc>>,
) -> Result<NewTask> {
    let name = name.trim();
    if name.is_empty() {
        return Err(Error::Invalid("the task needs a name".into()));
    }
    let writable: Vec<ProjectTask> = sqlx::query_as(
        r#"SELECT pt.* FROM project_tasks pt JOIN projects p ON p.id = pt.project_id
           WHERE pt.task_id = $1 AND p.archived_at IS NULL AND planio_project_visible(p.id, $2)
           ORDER BY pt.id"#,
    )
    .bind(task_id)
    .bind(viewer)
    .fetch_all(db)
    .await?;
    let mut tx = db.begin().await?;
    let src = task(&mut tx, task_id).await?;
    let description =
        crate::repo::planning::text::text_doc(&format!("Follow-up of \"{}\".", src.name));
    let t: Task = sqlx::query_as(
        r#"INSERT INTO tasks (id, created_by, name, description, due_date, task_parent_id)
           VALUES ($1, $2, $3, $4, $5, $6) RETURNING *"#,
    )
    .bind(Task::new_id())
    .bind(viewer)
    .bind(name)
    .bind(description)
    .bind(due)
    .bind(&src.task_parent_id)
    .fetch_one(&mut *tx)
    .await?;
    insert_first_feed(&mut tx, &t.id, viewer).await?;
    let mut project_tasks = Vec::new();
    if src.task_parent_id.is_none() {
        for p in &writable {
            project_tasks.push(place_after(&mut tx, p, &t.id).await?);
        }
    }
    tx.commit().await?;
    Ok(NewTask {
        task: t,
        project_tasks,
        assignee_id,
    })
}

/// `makeSubtask` ("Make a subtask of"): the task moves under `parent_id` (at
/// the end of its subtasks) and leaves its projects. Returns the task and the
/// removed placements.
pub async fn make_subtask(
    db: &Db,
    task_id: &str,
    parent_id: &str,
) -> Result<(Task, Vec<ProjectTask>)> {
    if task_id == parent_id {
        return Err(Error::Invalid("a task cannot be its own subtask".into()));
    }
    let mut tx = db.begin().await?;
    // The parent must not be the task itself or one of its subtasks.
    let cycle: bool = sqlx::query_scalar(
        r#"WITH RECURSIVE up(id, parent) AS (
             SELECT id, task_parent_id FROM tasks WHERE id = $1
             UNION SELECT t.id, t.task_parent_id FROM tasks t JOIN up ON t.id = up.parent
           ) SELECT EXISTS (SELECT 1 FROM up WHERE id = $2)"#,
    )
    .bind(parent_id)
    .bind(task_id)
    .fetch_one(&mut *tx)
    .await?;
    if cycle {
        return Err(Error::Invalid(
            "a task cannot be a subtask of its own subtask".into(),
        ));
    }
    let removed: Vec<ProjectTask> =
        sqlx::query_as("DELETE FROM project_tasks WHERE task_id = $1 RETURNING *")
            .bind(task_id)
            .fetch_all(&mut *tx)
            .await?;
    let row: Task = sqlx::query_as(
        r#"UPDATE tasks SET task_parent_id = $2,
                  position = (SELECT COALESCE(MAX(position), 0) + 1 FROM tasks WHERE task_parent_id = $2),
                  updated_at = now()
           WHERE id = $1 RETURNING *"#,
    )
    .bind(task_id)
    .bind(parent_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| Error::NotFound(format!("tasks {task_id}")))?;
    tx.commit().await?;
    Ok((row, removed))
}

/// The subtasks of a converted task, now top-level tasks of the new project.
pub struct Converted {
    pub tasks: Vec<Task>,
    pub project_tasks: Vec<ProjectTask>,
}

/// Move the subtasks of `task_id` into the project's first section as
/// top-level tasks (`convertTaskToProject`, after the project exists).
pub async fn move_subtasks_to_project(
    db: &Db,
    task_id: &str,
    project_id: &str,
) -> Result<Converted> {
    let mut tx = db.begin().await?;
    let section: String = sqlx::query_scalar(
        "SELECT id FROM project_task_sections WHERE project_id = $1 ORDER BY position, created_at, id LIMIT 1",
    )
    .bind(project_id)
    .fetch_one(&mut *tx)
    .await?;
    let subs: Vec<Task> = sqlx::query_as(
        "SELECT * FROM tasks WHERE task_parent_id = $1 ORDER BY position, created_at, id",
    )
    .bind(task_id)
    .fetch_all(&mut *tx)
    .await?;
    let mut out = Converted {
        tasks: vec![],
        project_tasks: vec![],
    };
    for s in subs {
        let t: Task = sqlx::query_as(
            "UPDATE tasks SET task_parent_id = NULL, updated_at = now() WHERE id = $1 RETURNING *",
        )
        .bind(&s.id)
        .fetch_one(&mut *tx)
        .await?;
        let pt: ProjectTask = sqlx::query_as(
            r#"INSERT INTO project_tasks (id, project_id, project_task_section_id, task_id)
               VALUES ($1, $2, $3, $4) RETURNING *"#,
        )
        .bind(ProjectTask::new_id())
        .bind(project_id)
        .bind(&section)
        .bind(&s.id)
        .fetch_one(&mut *tx)
        .await?;
        out.tasks.push(t);
        out.project_tasks.push(pt);
    }
    tx.commit().await?;
    Ok(out)
}

/// `mergeTasks` (merge duplicate tasks): comments, attachments,
/// collaborators, tags, subtasks and dependencies of `task_id` move to
/// `into_id`; `task_id` is then trashed by the caller (`deleteTask`, so it can be
/// undone). Returns the updated target.
pub async fn merge_into(db: &Db, viewer: &str, task_id: &str, into_id: &str) -> Result<Task> {
    if task_id == into_id {
        return Err(Error::Invalid("pick another task to merge into".into()));
    }
    let mut tx = db.begin().await?;
    let src = task(&mut tx, task_id).await?;
    let _ = task(&mut tx, into_id).await?;
    for sql in [
        "UPDATE task_feeds SET task_id = $2, updated_at = now() WHERE task_id = $1 AND NOT is_first",
        "UPDATE task_feed_likes SET task_id = $2 WHERE task_id = $1",
        "UPDATE task_files SET task_id = $2, updated_at = now() WHERE task_id = $1",
        "UPDATE tasks SET task_parent_id = $2, updated_at = now() WHERE task_parent_id = $1 AND id <> $2",
        r#"UPDATE task_dependencies SET task_id = $2 WHERE task_id = $1 AND depends_on_task_id <> $2
             AND NOT EXISTS (SELECT 1 FROM task_dependencies x WHERE x.task_id = $2
                             AND x.depends_on_task_id = task_dependencies.depends_on_task_id)"#,
        r#"UPDATE task_dependencies SET depends_on_task_id = $2 WHERE depends_on_task_id = $1 AND task_id <> $2
             AND NOT EXISTS (SELECT 1 FROM task_dependencies x WHERE x.depends_on_task_id = $2
                             AND x.task_id = task_dependencies.task_id)"#,
    ] {
        sqlx::query(sql)
            .bind(task_id)
            .bind(into_id)
            .execute(&mut *tx)
            .await?;
    }
    copy_tags(&mut tx, &src.id, into_id).await?;
    copy_collaborators(&mut tx, &src.id, into_id).await?;
    // Leave a note on the target.
    sqlx::query(
        "INSERT INTO task_feeds (id, description, task_id, teammate_id) VALUES ($1, $2, $3, $4)",
    )
    .bind(models::TaskFeed::new_id())
    .bind(crate::repo::planning::text::text_doc(&format!(
        "Merged the duplicate task \"{}\" into this task.",
        src.name
    )))
    .bind(into_id)
    .bind(viewer)
    .execute(&mut *tx)
    .await?;
    let row: Task = sqlx::query_as("UPDATE tasks SET updated_at = now() WHERE id = $1 RETURNING *")
        .bind(into_id)
        .fetch_one(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(row)
}
