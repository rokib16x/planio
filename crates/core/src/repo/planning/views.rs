//! Read models: the project timeline (Gantt), the dashboard charts, status
//! updates, briefs and links, and the print view of a task. The caller checks
//! access ([`super::project_access`]).

use chrono::{DateTime, Duration, NaiveDate, Utc};
use serde::{Deserialize, Serialize};

use crate::{Result, db::Db};

/// A section row of the timeline.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct TimelineSection {
    pub id: String,
    pub name: String,
    pub position: f64,
}

/// A task bar of the timeline (a task placed in the project).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct TimelineTask {
    pub id: String,
    pub project_task_id: String,
    pub section_id: String,
    pub name: String,
    pub start_date: Option<DateTime<Utc>>,
    pub due_date: Option<DateTime<Utc>>,
    pub completed: bool,
    pub assignee_id: Option<String>,
    pub task_kind: String,
    pub position: f64,
}

/// "`task_id` depends on `depends_on_task_id`".
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct TaskDependency {
    pub id: String,
    pub task_id: String,
    pub depends_on_task_id: String,
    pub created_by: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct StatusUpdate {
    pub id: String,
    pub project_id: String,
    pub author_id: String,
    pub status: String,
    pub title: String,
    pub note: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct ProjectLink {
    pub id: String,
    pub project_id: String,
    pub title: String,
    pub url: String,
    pub created_by: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct ProjectBrief {
    pub project_id: String,
    pub body: String,
    pub updated_by: String,
    pub updated_at: DateTime<Utc>,
}

/// Sections in their manual order.
pub async fn sections(db: &Db, project_id: &str) -> Result<Vec<TimelineSection>> {
    Ok(sqlx::query_as(
        r#"SELECT id, name, position FROM project_task_sections WHERE project_id = $1
           ORDER BY position, created_at, id"#,
    )
    .bind(project_id)
    .fetch_all(db)
    .await?)
}

/// The project's tasks (top-level placements), by section then manual order.
pub async fn timeline_tasks(db: &Db, project_id: &str) -> Result<Vec<TimelineTask>> {
    Ok(sqlx::query_as(
        r#"SELECT t.id, pt.id AS project_task_id, pt.project_task_section_id AS section_id, t.name,
                  t.start_date, t.due_date, t.completed, t.assignee_id, t.task_kind, pt.position
           FROM project_tasks pt
           JOIN tasks t ON t.id = pt.task_id
           JOIN project_task_sections s ON s.id = pt.project_task_section_id
           WHERE pt.project_id = $1
           ORDER BY s.position, s.created_at, s.id, pt.position, pt.created_at, pt.id"#,
    )
    .bind(project_id)
    .fetch_all(db)
    .await?)
}

/// Dependencies between the project's tasks (both ends in the project).
pub async fn project_dependencies(db: &Db, project_id: &str) -> Result<Vec<TaskDependency>> {
    Ok(sqlx::query_as(
        r#"SELECT d.* FROM task_dependencies d
           WHERE EXISTS (SELECT 1 FROM project_tasks a WHERE a.task_id = d.task_id AND a.project_id = $1)
             AND EXISTS (SELECT 1 FROM project_tasks b WHERE b.task_id = d.depends_on_task_id AND b.project_id = $1)
           ORDER BY d.created_at, d.id"#,
    )
    .bind(project_id)
    .fetch_all(db)
    .await?)
}

/// A task at the other end of a dependency, as the viewer may see it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct DependencyTask {
    pub dependency_id: String,
    pub id: String,
    pub name: String,
    pub completed: bool,
    pub due_date: Option<DateTime<Utc>>,
}

/// The tasks a task is blocked by and the tasks it blocks (only tasks the
/// viewer may see).
pub async fn task_dependencies(
    db: &Db,
    viewer: &str,
    task_id: &str,
) -> Result<(Vec<DependencyTask>, Vec<DependencyTask>)> {
    let blocked_by = sqlx::query_as(
        r#"SELECT d.id AS dependency_id, t.id, t.name, t.completed, t.due_date
           FROM task_dependencies d JOIN tasks t ON t.id = d.depends_on_task_id
           WHERE d.task_id = $1 AND planio_task_visible(t.id, $2)
           ORDER BY d.created_at, d.id"#,
    )
    .bind(task_id)
    .bind(viewer)
    .fetch_all(db)
    .await?;
    let blocking = sqlx::query_as(
        r#"SELECT d.id AS dependency_id, t.id, t.name, t.completed, t.due_date
           FROM task_dependencies d JOIN tasks t ON t.id = d.task_id
           WHERE d.depends_on_task_id = $1 AND planio_task_visible(t.id, $2)
           ORDER BY d.created_at, d.id"#,
    )
    .bind(task_id)
    .bind(viewer)
    .fetch_all(db)
    .await?;
    Ok((blocked_by, blocking))
}

pub async fn status_updates(db: &Db, project_id: &str) -> Result<Vec<StatusUpdate>> {
    Ok(sqlx::query_as(
        "SELECT * FROM project_status_updates WHERE project_id = $1 ORDER BY created_at DESC, id DESC",
    )
    .bind(project_id)
    .fetch_all(db)
    .await?)
}

pub async fn links(db: &Db, project_id: &str) -> Result<Vec<ProjectLink>> {
    Ok(
        sqlx::query_as("SELECT * FROM project_links WHERE project_id = $1 ORDER BY created_at, id")
            .bind(project_id)
            .fetch_all(db)
            .await?,
    )
}

pub async fn brief(db: &Db, project_id: &str) -> Result<Option<ProjectBrief>> {
    Ok(
        sqlx::query_as("SELECT * FROM project_briefs WHERE project_id = $1")
            .bind(project_id)
            .fetch_optional(db)
            .await?,
    )
}

// ---------------------------------------------------------------------------
// Dashboard
// ---------------------------------------------------------------------------

/// Counts of one bar (a section or an assignee).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Bucket {
    /// Section or teammate id (`""`: unassigned).
    pub key: String,
    pub label: String,
    pub incomplete: i64,
    pub completed: i64,
}

/// One day of the burn-up chart: tasks that existed and were completed by the
/// end of `date`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct BurnupPoint {
    pub date: NaiveDate,
    pub total: i64,
    pub completed: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct UpcomingTask {
    pub id: String,
    pub name: String,
    pub due_date: DateTime<Utc>,
    pub assignee_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Dashboard {
    pub total: i64,
    pub completed: i64,
    pub incomplete: i64,
    pub overdue: i64,
    pub milestones: i64,
    pub by_section: Vec<Bucket>,
    pub by_assignee: Vec<Bucket>,
    pub burnup: Vec<BurnupPoint>,
    pub upcoming: Vec<UpcomingTask>,
}

/// Days of the burn-up chart (at most).
pub const BURNUP_DAYS: i64 = 90;

/// The dashboard of a project as of `today` (the viewer's local date): counts
/// over the project's top-level tasks, by section and by assignee, the
/// burn-up of the last [`BURNUP_DAYS`] days (from the project's creation at
/// the earliest) and the next incomplete tasks by due date.
pub async fn dashboard(db: &Db, project_id: &str, today: NaiveDate) -> Result<Dashboard> {
    let (total, completed, overdue, milestones): (i64, i64, i64, i64) = sqlx::query_as(
        r#"SELECT COUNT(*),
                  COUNT(*) FILTER (WHERE t.completed),
                  COUNT(*) FILTER (WHERE NOT t.completed AND t.due_date IS NOT NULL
                                   AND t.due_date::date < $2),
                  COUNT(*) FILTER (WHERE t.task_kind = 'MILESTONE')
           FROM project_tasks pt JOIN tasks t ON t.id = pt.task_id
           WHERE pt.project_id = $1"#,
    )
    .bind(project_id)
    .bind(today)
    .fetch_one(db)
    .await?;
    let by_section: Vec<Bucket> = sqlx::query_as(
        r#"SELECT s.id AS key, s.name AS label,
                  COUNT(t.id) FILTER (WHERE NOT t.completed) AS incomplete,
                  COUNT(t.id) FILTER (WHERE t.completed) AS completed
           FROM project_task_sections s
           LEFT JOIN project_tasks pt ON pt.project_task_section_id = s.id
           LEFT JOIN tasks t ON t.id = pt.task_id
           WHERE s.project_id = $1
           GROUP BY s.id, s.name, s.position, s.created_at
           ORDER BY s.position, s.created_at, s.id"#,
    )
    .bind(project_id)
    .fetch_all(db)
    .await?;
    let by_assignee: Vec<Bucket> = sqlx::query_as(
        r#"SELECT COALESCE(tm.id, '') AS key, COALESCE(tm.name, 'Unassigned') AS label,
                  COUNT(*) FILTER (WHERE NOT t.completed) AS incomplete,
                  COUNT(*) FILTER (WHERE t.completed) AS completed
           FROM project_tasks pt
           JOIN tasks t ON t.id = pt.task_id
           LEFT JOIN teammates tm ON tm.id = t.assignee_id
           WHERE pt.project_id = $1
           GROUP BY tm.id, tm.name
           ORDER BY (tm.id IS NULL), COUNT(*) DESC, tm.name"#,
    )
    .bind(project_id)
    .fetch_all(db)
    .await?;
    let created: DateTime<Utc> =
        sqlx::query_scalar("SELECT created_at FROM projects WHERE id = $1")
            .bind(project_id)
            .fetch_one(db)
            .await?;
    let start = created
        .date_naive()
        .max(today - Duration::days(BURNUP_DAYS - 1))
        .min(today);
    let burnup: Vec<BurnupPoint> = sqlx::query_as(
        r#"SELECT d::date AS date,
                  (SELECT COUNT(*) FROM project_tasks pt JOIN tasks t ON t.id = pt.task_id
                    WHERE pt.project_id = $1 AND t.created_at::date <= d::date) AS total,
                  (SELECT COUNT(*) FROM project_tasks pt JOIN tasks t ON t.id = pt.task_id
                    WHERE pt.project_id = $1 AND t.completed
                      AND COALESCE(t.completed_at, t.updated_at)::date <= d::date) AS completed
           FROM generate_series($2::date, $3::date, interval '1 day') AS d
           ORDER BY d"#,
    )
    .bind(project_id)
    .bind(start)
    .bind(today)
    .fetch_all(db)
    .await?;
    let upcoming: Vec<UpcomingTask> = sqlx::query_as(
        r#"SELECT t.id, t.name, t.due_date, t.assignee_id
           FROM project_tasks pt JOIN tasks t ON t.id = pt.task_id
           WHERE pt.project_id = $1 AND NOT t.completed AND t.due_date IS NOT NULL
             AND t.due_date::date >= $2
           ORDER BY t.due_date, t.name, t.id
           LIMIT 8"#,
    )
    .bind(project_id)
    .bind(today)
    .fetch_all(db)
    .await?;
    Ok(Dashboard {
        total,
        completed,
        incomplete: total - completed,
        overdue,
        milestones,
        by_section,
        by_assignee,
        burnup,
        upcoming,
    })
}

// ---------------------------------------------------------------------------
// Print view of a task
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct PrintSubtask {
    pub id: String,
    pub name: String,
    pub completed: bool,
    pub due_date: Option<DateTime<Utc>>,
    pub assignee_name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct PrintComment {
    pub author_name: String,
    pub created_at: DateTime<Utc>,
    #[sqlx(skip)]
    pub text: String,
    #[serde(skip)]
    pub description: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskPrint {
    pub id: String,
    pub name: String,
    pub completed: bool,
    pub task_kind: String,
    pub description: String,
    pub assignee_name: Option<String>,
    pub start_date: Option<DateTime<Utc>>,
    pub due_date: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub project_names: Vec<String>,
    pub tag_names: Vec<String>,
    pub subtasks: Vec<PrintSubtask>,
    pub comments: Vec<PrintComment>,
}

/// Everything the task print view shows (projects and subtasks the viewer
/// may see only). The caller checks access to the task.
pub async fn task_print(db: &Db, viewer: &str, task_id: &str) -> Result<TaskPrint> {
    #[derive(sqlx::FromRow)]
    struct Row {
        id: String,
        name: String,
        completed: bool,
        task_kind: String,
        description: serde_json::Value,
        assignee_name: Option<String>,
        start_date: Option<DateTime<Utc>>,
        due_date: Option<DateTime<Utc>>,
        created_at: DateTime<Utc>,
    }
    let r: Row = sqlx::query_as(
        r#"SELECT t.id, t.name, t.completed, t.task_kind, t.description, tm.name AS assignee_name,
                  t.start_date, t.due_date, t.created_at
           FROM tasks t LEFT JOIN teammates tm ON tm.id = t.assignee_id WHERE t.id = $1"#,
    )
    .bind(task_id)
    .fetch_optional(db)
    .await?
    .ok_or_else(|| crate::Error::NotFound(format!("tasks {task_id}")))?;
    let project_names: Vec<String> = sqlx::query_scalar(
        r#"SELECT p.name FROM project_tasks pt JOIN projects p ON p.id = pt.project_id
           WHERE pt.task_id = $1 AND planio_project_visible(p.id, $2) ORDER BY p.name"#,
    )
    .bind(task_id)
    .bind(viewer)
    .fetch_all(db)
    .await?;
    let tag_names: Vec<String> = sqlx::query_scalar(
        "SELECT g.name FROM task_tags tt JOIN tags g ON g.id = tt.tag_id WHERE tt.task_id = $1 ORDER BY g.name",
    )
    .bind(task_id)
    .fetch_all(db)
    .await?;
    let subtasks: Vec<PrintSubtask> = sqlx::query_as(
        r#"SELECT t.id, t.name, t.completed, t.due_date, tm.name AS assignee_name
           FROM tasks t LEFT JOIN teammates tm ON tm.id = t.assignee_id
           WHERE t.task_parent_id = $1 AND planio_task_visible(t.id, $2)
           ORDER BY t.position, t.created_at, t.id"#,
    )
    .bind(task_id)
    .bind(viewer)
    .fetch_all(db)
    .await?;
    let mut comments: Vec<PrintComment> = sqlx::query_as(
        r#"SELECT tm.name AS author_name, f.created_at, f.description
           FROM task_feeds f JOIN teammates tm ON tm.id = f.teammate_id
           WHERE f.task_id = $1 AND NOT f.is_first
           ORDER BY f.created_at, f.id"#,
    )
    .bind(task_id)
    .fetch_all(db)
    .await?;
    for c in &mut comments {
        c.text = super::text::doc_text(&c.description);
    }
    comments.retain(|c| !c.text.is_empty());
    Ok(TaskPrint {
        id: r.id,
        name: r.name,
        completed: r.completed,
        task_kind: r.task_kind,
        description: super::text::doc_text(&r.description),
        assignee_name: r.assignee_name,
        start_date: r.start_date,
        due_date: r.due_date,
        created_at: r.created_at,
        project_names,
        tag_names,
        subtasks,
        comments,
    })
}
