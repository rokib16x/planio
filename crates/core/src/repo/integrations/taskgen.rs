//! Creating tasks from outside input (form submissions, imports): one place
//! that inserts a task, its first story and its project placement, finds or
//! creates sections and tags, and broadcasts the result on the usual topics.

use chrono::{DateTime, Utc};
use serde_json::Value;
use sqlx::PgConnection;

use crate::{
    Result,
    events::EventBus,
    id::{Prefixed, new_id},
    models::{self, ProjectTaskSection, Task, TaskFile, TaskTag},
    repo::tasks::{AssignTaskResult, default_description, insert_first_feed},
};

/// A task to insert.
pub(crate) struct TaskSpec<'a> {
    pub created_by: &'a str,
    pub name: &'a str,
    pub description: Option<Value>,
    pub start: Option<DateTime<Utc>>,
    pub due: Option<DateTime<Utc>>,
    pub completed: bool,
    /// Top-level tasks go into this project section; subtasks use `parent`.
    pub project_section: Option<(&'a str, &'a str)>,
    pub parent: Option<&'a str>,
}

/// The inserted rows.
pub(crate) struct Inserted {
    pub task: Task,
    pub project_task: Option<models::ProjectTask>,
    /// The task's first story (attachments hang off it).
    pub feed_id: String,
}

pub(crate) async fn insert_task(conn: &mut PgConnection, spec: TaskSpec<'_>) -> Result<Inserted> {
    let name: String = spec.name.trim().chars().take(255).collect();
    let task: Task = sqlx::query_as(
        r#"INSERT INTO tasks (id, created_by, name, description, start_date, due_date, completed,
                              completed_at, task_parent_id)
           VALUES ($1, $2, $3, $4, $5, $6, $7, CASE WHEN $7 THEN now() END, $8) RETURNING *"#,
    )
    .bind(Task::new_id())
    .bind(spec.created_by)
    .bind(if name.is_empty() {
        "Untitled task".to_owned()
    } else {
        name
    })
    .bind(spec.description.unwrap_or_else(default_description))
    .bind(spec.start)
    .bind(spec.due)
    .bind(spec.completed)
    .bind(spec.parent)
    .fetch_one(&mut *conn)
    .await?;
    insert_first_feed(conn, &task.id, spec.created_by).await?;
    let feed_id: String =
        sqlx::query_scalar("SELECT id FROM task_feeds WHERE task_id = $1 AND is_first LIMIT 1")
            .bind(&task.id)
            .fetch_one(&mut *conn)
            .await?;
    let project_task = match spec.project_section {
        Some((project_id, section_id)) if spec.parent.is_none() => Some(
            sqlx::query_as(
                r#"INSERT INTO project_tasks (id, project_id, project_task_section_id, task_id)
                   VALUES ($1, $2, $3, $4) RETURNING *"#,
            )
            .bind(models::ProjectTask::new_id())
            .bind(project_id)
            .bind(section_id)
            .bind(&task.id)
            .fetch_one(&mut *conn)
            .await?,
        ),
        _ => None,
    };
    Ok(Inserted {
        task,
        project_task,
        feed_id,
    })
}

/// The project's sections, in order.
pub(crate) async fn sections(
    conn: &mut PgConnection,
    project_id: &str,
) -> Result<Vec<ProjectTaskSection>> {
    Ok(sqlx::query_as(
        "SELECT * FROM project_task_sections WHERE project_id = $1 ORDER BY position, created_at, id",
    )
    .bind(project_id)
    .fetch_all(conn)
    .await?)
}

/// The section called `name` (any case) in `known`, or a new one (appended
/// to `known` and `created`).
pub(crate) async fn section_named(
    conn: &mut PgConnection,
    project_id: &str,
    name: &str,
    known: &mut Vec<ProjectTaskSection>,
    created: &mut Vec<ProjectTaskSection>,
) -> Result<String> {
    let name = name.trim();
    let name = if name.is_empty() {
        crate::repo::workspace::projects::DEFAULT_SECTION_NAME
    } else {
        name
    };
    if let Some(s) = known.iter().find(|s| s.name.eq_ignore_ascii_case(name)) {
        return Ok(s.id.clone());
    }
    let s: ProjectTaskSection = sqlx::query_as(
        "INSERT INTO project_task_sections (id, name, project_id) VALUES ($1, $2, $3) RETURNING *",
    )
    .bind(ProjectTaskSection::new_id())
    .bind(name.chars().take(255).collect::<String>())
    .bind(project_id)
    .fetch_one(&mut *conn)
    .await?;
    known.push(s.clone());
    created.push(s.clone());
    Ok(s.id)
}

/// The first section of the project (created when there is none).
pub(crate) async fn first_section(
    conn: &mut PgConnection,
    project_id: &str,
    known: &mut Vec<ProjectTaskSection>,
    created: &mut Vec<ProjectTaskSection>,
) -> Result<String> {
    if let Some(s) = known.first() {
        return Ok(s.id.clone());
    }
    section_named(conn, project_id, "", known, created).await
}

/// A workspace tag: `(id, name)`.
pub(crate) type TagRef = (String, String);

pub(crate) async fn workspace_tags(conn: &mut PgConnection, ws: &str) -> Result<Vec<TagRef>> {
    Ok(
        sqlx::query_as("SELECT id, name FROM tags WHERE workspace_id = $1 ORDER BY name")
            .bind(ws)
            .fetch_all(conn)
            .await?,
    )
}

/// The tag called `name` (any case), created when `create` is set.
pub(crate) async fn tag_named(
    conn: &mut PgConnection,
    ws: &str,
    name: &str,
    known: &mut Vec<TagRef>,
    create: bool,
    created: &mut Vec<models::Tag>,
) -> Result<Option<String>> {
    let name = name.trim();
    if name.is_empty() {
        return Ok(None);
    }
    if let Some((id, _)) = known.iter().find(|(_, n)| n.eq_ignore_ascii_case(name)) {
        return Ok(Some(id.clone()));
    }
    if !create {
        return Ok(None);
    }
    let color: String = sqlx::query_scalar("SELECT id FROM colors ORDER BY created_at, id LIMIT 1")
        .fetch_one(&mut *conn)
        .await?;
    let tag: models::Tag = sqlx::query_as(
        "INSERT INTO tags (id, name, workspace_id, color_id) VALUES ($1, $2, $3, $4) RETURNING *",
    )
    .bind(models::Tag::new_id())
    .bind(name.chars().take(255).collect::<String>())
    .bind(ws)
    .bind(color)
    .fetch_one(&mut *conn)
    .await?;
    known.push((tag.id.clone(), tag.name.clone()));
    created.push(tag.clone());
    Ok(Some(tag.id))
}

/// Tag a task (no duplicates).
pub(crate) async fn add_tag(conn: &mut PgConnection, task_id: &str, tag_id: &str) -> Result<()> {
    sqlx::query(
        r#"INSERT INTO task_tags (id, tag_id, task_id)
           SELECT $1, $2, $3 WHERE NOT EXISTS (SELECT 1 FROM task_tags WHERE tag_id = $2 AND task_id = $3)"#,
    )
    .bind(TaskTag::new_id())
    .bind(tag_id)
    .bind(task_id)
    .execute(conn)
    .await?;
    Ok(())
}

/// A comment story on a task (imported comments).
pub(crate) async fn add_comment(
    conn: &mut PgConnection,
    task_id: &str,
    author: &str,
    doc: Value,
    at: Option<DateTime<Utc>>,
) -> Result<()> {
    sqlx::query(
        r#"INSERT INTO task_feeds (id, description, task_id, teammate_id, created_at, updated_at)
           VALUES ($1, $2, $3, $4, COALESCE($5, now()), COALESCE($5, now()))"#,
    )
    .bind(models::TaskFeed::new_id())
    .bind(doc)
    .bind(task_id)
    .bind(author)
    .bind(at)
    .execute(conn)
    .await?;
    Ok(())
}

/// Members of a workspace: `(id, lower(email), lower(name))`.
pub(crate) async fn members(
    conn: &mut PgConnection,
    ws: &str,
) -> Result<Vec<(String, String, String)>> {
    Ok(sqlx::query_as(
        r#"SELECT t.id, lower(t.email), lower(t.name) FROM teammates t
           JOIN workspace_teammates wt ON wt.teammate_id = t.id WHERE wt.workspace_id = $1"#,
    )
    .bind(ws)
    .fetch_all(conn)
    .await?)
}

/// The member whose email or name is `who` (any case).
pub(crate) fn match_member(members: &[(String, String, String)], who: &str) -> Option<String> {
    let who = who.trim().to_lowercase();
    if who.is_empty() {
        return None;
    }
    members
        .iter()
        .find(|(_, e, n)| *e == who || *n == who)
        .map(|(id, _, _)| id.clone())
}

/// Everything created for one task, to broadcast after commit.
#[derive(Default)]
pub(crate) struct Created {
    pub sections: Vec<ProjectTaskSection>,
    pub tags: Vec<models::Tag>,
    pub tasks: Vec<(Task, Option<models::ProjectTask>)>,
    pub tagged_tasks: Vec<String>,
    pub assignments: Vec<AssignTaskResult>,
    pub files: Vec<TaskFile>,
}

/// Broadcast created rows on the usual topics (same payloads as the
/// mutations), from `request_id` (empty: every client applies them).
pub(crate) async fn emit_created(
    db: &crate::db::Db,
    bus: &EventBus,
    ws: &str,
    request_id: &str,
    c: &Created,
) {
    for s in &c.sections {
        bus.emit("projectTaskSectionCreated", ws, request_id, "", s);
    }
    for (t, pt) in &c.tasks {
        bus.emit("taskUpdated", ws, request_id, "", t);
        if let Some(pt) = pt {
            bus.emit("projectTaskCreated", ws, request_id, "", pt);
        }
    }
    for task_id in &c.tagged_tasks {
        let tags: Vec<TaskTag> =
            sqlx::query_as("SELECT * FROM task_tags WHERE task_id = $1 ORDER BY created_at, id")
                .bind(task_id)
                .fetch_all(db)
                .await
                .unwrap_or_default();
        bus.emit("taskTagsUpdated", ws, request_id, task_id, &tags);
    }
    for a in &c.assignments {
        bus.emit("taskAssigned", ws, request_id, "", a);
        bus.emit("taskUpdated", ws, request_id, "", &a.task);
    }
    for f in &c.files {
        bus.emit("taskFileCreated", ws, request_id, &f.id, f);
    }
}

/// A random-enough id for things that only need to be unique (field ids).
pub(crate) fn short_id() -> String {
    new_id("").to_lowercase()[16..].to_owned()
}
