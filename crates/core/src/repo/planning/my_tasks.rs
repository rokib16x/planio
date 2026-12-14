//! My Tasks actions (the title menu of `/my_tasks`): the viewer's secret
//! iCalendar feed of their My Tasks in a workspace (migration `0010`), the
//! CSV/JSON export (also behind the print view) and the CSV import used by
//! "Add tasks via Email".
//!
//! "My Tasks" is the viewer's `teammate_tasks` rows in the workspace (tasks
//! assigned to them). Every read also applies `planio_task_visible`, so a task
//! the viewer can no longer see never leaks through these paths.

use chrono::{DateTime, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{
    export::{CSV_HEADER, ExportFile, date, file_name, time},
    ical::{FeedTask, calendar},
    projects::parse_date,
    random_token,
    text::{csv_line, doc_text, parse_csv, text_doc},
};
use crate::{
    Error, Result,
    db::Db,
    id::{Prefixed, new_id},
    models::{self, TeammateTaskSection},
    repo::{tasks::default_description, util::ensure_member},
};

/// Id prefix of `my_tasks_calendar_feeds`.
pub const FEED_PREFIX: &str = "0MC";

// ---------------------------------------------------------------------------
// Calendar feed
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct MyTasksCalendarFeed {
    pub id: String,
    pub teammate_id: String,
    pub workspace_id: String,
    pub token: String,
    pub created_at: DateTime<Utc>,
}

/// The viewer's My Tasks feed in the workspace, if they created one.
pub async fn calendar_feed(
    db: &Db,
    viewer: &str,
    workspace_id: &str,
) -> Result<Option<MyTasksCalendarFeed>> {
    ensure_member(db, viewer, workspace_id).await?;
    Ok(sqlx::query_as(
        "SELECT * FROM my_tasks_calendar_feeds WHERE teammate_id = $1 AND workspace_id = $2",
    )
    .bind(viewer)
    .bind(workspace_id)
    .fetch_optional(db)
    .await?)
}

/// Create the viewer's feed, or give it a new token (the old URL stops working).
pub async fn regenerate_calendar_feed(
    db: &Db,
    viewer: &str,
    workspace_id: &str,
) -> Result<MyTasksCalendarFeed> {
    ensure_member(db, viewer, workspace_id).await?;
    Ok(sqlx::query_as(
        r#"INSERT INTO my_tasks_calendar_feeds (id, teammate_id, workspace_id, token)
           VALUES ($1, $2, $3, $4)
           ON CONFLICT (teammate_id, workspace_id) DO UPDATE SET token = EXCLUDED.token, created_at = now()
           RETURNING *"#,
    )
    .bind(new_id(FEED_PREFIX))
    .bind(viewer)
    .bind(workspace_id)
    .bind(random_token()?)
    .fetch_one(db)
    .await?)
}

/// Turn the viewer's feed off. True when there was one.
pub async fn revoke_calendar_feed(db: &Db, viewer: &str, workspace_id: &str) -> Result<bool> {
    ensure_member(db, viewer, workspace_id).await?;
    let n = sqlx::query(
        "DELETE FROM my_tasks_calendar_feeds WHERE teammate_id = $1 AND workspace_id = $2",
    )
    .bind(viewer)
    .bind(workspace_id)
    .execute(db)
    .await?
    .rows_affected();
    Ok(n > 0)
}

/// The My Tasks calendar for `token` (called by [`super::ical::feed`] when
/// the token is not a project feed's), or `None` when it is unknown, revoked,
/// or its owner left the workspace.
pub(crate) async fn feed(
    db: &Db,
    token: &str,
    base_url: &str,
    now: DateTime<Utc>,
) -> Result<Option<String>> {
    let row: Option<(String, String, String)> = sqlx::query_as(
        r#"SELECT f.teammate_id, f.workspace_id, w.name
           FROM my_tasks_calendar_feeds f JOIN workspaces w ON w.id = f.workspace_id
           WHERE f.token = $1"#,
    )
    .bind(token)
    .fetch_optional(db)
    .await?;
    let Some((teammate_id, workspace_id, workspace_name)) = row else {
        return Ok(None);
    };
    if ensure_member(db, &teammate_id, &workspace_id)
        .await
        .is_err()
    {
        return Ok(None);
    }
    let tasks: Vec<FeedTask> = sqlx::query_as(
        r#"SELECT t.id, t.name, t.start_date, t.due_date, t.completed, t.updated_at, t.description
           FROM teammate_tasks tt JOIN tasks t ON t.id = tt.task_id
           WHERE tt.teammate_id = $1 AND tt.workspace_id = $2 AND t.due_date IS NOT NULL
             AND planio_task_visible(t.id, $1)
           ORDER BY t.due_date, t.id"#,
    )
    .bind(&teammate_id)
    .bind(&workspace_id)
    .fetch_all(db)
    .await?;
    let base = base_url.trim_end_matches('/');
    Ok(Some(calendar(
        "My Tasks calendar",
        &format!("My Tasks – {workspace_name} (Planio)"),
        &tasks,
        |id| format!("{base}/my_tasks/list/task/{id}"),
        now,
    )))
}

// ---------------------------------------------------------------------------
// Export
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, sqlx::FromRow)]
struct Row {
    id: String,
    name: String,
    section: String,
    section_id: String,
    assignee_name: Option<String>,
    assignee_email: Option<String>,
    start_date: Option<DateTime<Utc>>,
    due_date: Option<DateTime<Utc>>,
    completed: bool,
    completed_at: Option<DateTime<Utc>>,
    created_at: DateTime<Utc>,
    task_kind: String,
    task_parent_id: Option<String>,
    description: Value,
    tags: Vec<String>,
    projects: Vec<String>,
}

/// The viewer's My Tasks in the workspace (that they may see), by section
/// order, then manual order. `Projects` lists only projects they may see.
async fn rows(db: &Db, viewer: &str, workspace_id: &str) -> Result<Vec<Row>> {
    Ok(sqlx::query_as(
        r#"SELECT t.id, t.name, s.name AS section, s.id AS section_id,
                  tm.name AS assignee_name, tm.email AS assignee_email,
                  t.start_date, t.due_date, t.completed, t.completed_at, t.created_at, t.task_kind,
                  CASE WHEN planio_task_visible(t.task_parent_id, $1) THEN t.task_parent_id END AS task_parent_id,
                  t.description,
                  ARRAY(SELECT g.name FROM task_tags tg JOIN tags g ON g.id = tg.tag_id
                        WHERE tg.task_id = t.id ORDER BY g.name)::text[] AS tags,
                  ARRAY(SELECT p.name FROM project_tasks pt JOIN projects p ON p.id = pt.project_id
                        WHERE pt.task_id = t.id AND planio_project_visible(p.id, $1)
                        ORDER BY p.name)::text[] AS projects
           FROM teammate_tasks tt
           JOIN tasks t ON t.id = tt.task_id
           JOIN teammate_task_sections s ON s.id = tt.teammate_task_section_id
           LEFT JOIN teammates tm ON tm.id = t.assignee_id
           WHERE tt.teammate_id = $1 AND tt.workspace_id = $2 AND planio_task_visible(t.id, $1)
           ORDER BY s.position, s.created_at, tt.position, tt.created_at, t.id"#,
    )
    .bind(viewer)
    .bind(workspace_id)
    .fetch_all(db)
    .await?)
}

/// The CSV header: the project export's columns plus `Projects`.
pub fn csv_header() -> Vec<&'static str> {
    let mut h = CSV_HEADER.to_vec();
    h.push("Projects");
    h
}

/// `My Tasks.csv`: one row per task of the viewer's My Tasks, with the
/// project export's columns (the section is the My Tasks section) plus the
/// task's projects. It imports back into My Tasks or a project.
pub async fn csv(db: &Db, viewer: &str, workspace_id: &str) -> Result<ExportFile> {
    ensure_member(db, viewer, workspace_id).await?;
    let fields = crate::repo::fields::io::my_tasks_export_columns(db, viewer, workspace_id).await?;
    let mut header: Vec<String> = csv_header().iter().map(|h| h.to_string()).collect();
    header.extend(fields.header());
    let mut out = csv_line(&header);
    for r in rows(db, viewer, workspace_id).await? {
        let mut line = vec![
            r.id.clone(),
            r.name.clone(),
            r.section.clone(),
            r.assignee_name.clone().unwrap_or_default(),
            r.assignee_email.clone().unwrap_or_default(),
            date(&r.start_date),
            date(&r.due_date),
            if r.completed { "true" } else { "false" }.to_owned(),
            time(&r.completed_at),
            time(&Some(r.created_at)),
            r.task_kind.clone(),
            r.task_parent_id.clone().unwrap_or_default(),
            r.tags.join(", "),
            doc_text(&r.description),
            r.projects.join(", "),
        ];
        line.extend(fields.cells(&r.id));
        out.push_str(&csv_line(&line));
    }
    Ok(ExportFile {
        filename: file_name("My Tasks", "csv"),
        mime_type: "text/csv;charset=utf-8".into(),
        content: out,
    })
}

/// `My Tasks.json` (`planio.my_tasks.v1`, read by the print view): the
/// sections with their tasks, in the project export's task shape.
pub async fn json(db: &Db, viewer: &str, workspace_id: &str) -> Result<ExportFile> {
    ensure_member(db, viewer, workspace_id).await?;
    let rows = rows(db, viewer, workspace_id).await?;
    let sections: Vec<TeammateTaskSection> = sqlx::query_as(
        r#"SELECT * FROM teammate_task_sections WHERE teammate_id = $1 AND workspace_id = $2
           ORDER BY position, created_at, id"#,
    )
    .bind(viewer)
    .bind(workspace_id)
    .fetch_all(db)
    .await?;
    let who: Option<(String, String)> = sqlx::query_as(
        "SELECT t.name, w.name FROM teammates t, workspaces w WHERE t.id = $1 AND w.id = $2",
    )
    .bind(viewer)
    .bind(workspace_id)
    .fetch_optional(db)
    .await?;
    let (teammate_name, workspace_name) = who.unwrap_or_default();
    let fields = crate::repo::fields::io::my_tasks_export_columns(db, viewer, workspace_id).await?;
    let task_json = |r: &Row| {
        json!({
            "customFields": fields.json(&r.id),
            "id": r.id,
            "name": r.name,
            "kind": r.task_kind,
            "assignee": r.assignee_name.as_ref().map(|n| json!({ "name": n, "email": r.assignee_email })),
            "startDate": r.start_date.map(|d| d.date_naive().to_string()),
            "dueDate": r.due_date.map(|d| d.date_naive().to_string()),
            "completed": r.completed,
            "completedAt": r.completed_at.map(|d| d.to_rfc3339_opts(SecondsFormat::Secs, true)),
            "createdAt": r.created_at.to_rfc3339_opts(SecondsFormat::Secs, true),
            "tags": r.tags,
            "projects": r.projects,
            "description": doc_text(&r.description),
            "subtasks": [],
        })
    };
    let sections: Vec<Value> = sections
        .iter()
        .map(|s| {
            let tasks: Vec<Value> = rows
                .iter()
                .filter(|r| r.section_id == s.id)
                .map(task_json)
                .collect();
            json!({ "id": s.id, "name": s.name, "tasks": tasks })
        })
        .collect();
    let doc = json!({
        "format": "planio.my_tasks.v1",
        "exportedAt": Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true),
        "teammate": { "id": viewer, "name": teammate_name },
        "workspace": { "id": workspace_id, "name": workspace_name },
        "sections": sections,
    });
    Ok(ExportFile {
        filename: file_name("My Tasks", "json"),
        mime_type: "application/json".into(),
        content: serde_json::to_string_pretty(&doc).unwrap_or_default(),
    })
}

// ---------------------------------------------------------------------------
// Import ("Add tasks via Email" posts the pasted email as a one-row CSV)
// ---------------------------------------------------------------------------

/// What the import created: tasks with their My Tasks rows.
pub struct Imported {
    pub tasks: Vec<(models::Task, models::TeammateTask)>,
}

/// `importMyTasksCsv`: one task per row, assigned to and created by the
/// viewer, in their My Tasks of the workspace. Columns as for
/// `importProjectCsv` (`Name` required; `Section` names a My Tasks section,
/// else "Recently assigned"; `Start Date`, `Due Date`, `Description`,
/// `Completed`); unknown sections fall back to the default one.
pub async fn import_csv(db: &Db, viewer: &str, workspace_id: &str, csv: &str) -> Result<Imported> {
    ensure_member(db, viewer, workspace_id).await?;
    let rows = parse_csv(csv);
    let Some((header, body)) = rows.split_first() else {
        return Err(Error::Invalid("the file is empty".into()));
    };
    if body.len() > super::projects::MAX_IMPORT_ROWS {
        return Err(Error::Invalid(format!(
            "at most {} rows can be imported at once",
            super::projects::MAX_IMPORT_ROWS
        )));
    }
    let col = |names: &[&str]| {
        header.iter().position(|h| {
            let h = h.trim().to_ascii_lowercase();
            names.contains(&h.as_str())
        })
    };
    let name_col = col(&["name", "task name", "task", "title", "subject"])
        .ok_or_else(|| Error::Invalid("the CSV needs a Name column".into()))?;
    let section_col = col(&["section", "section/column", "column"]);
    let start_col = col(&["start date", "start", "start_date"]);
    let due_col = col(&["due date", "due", "due_date"]);
    let desc_col = col(&["description", "notes", "body"]);
    let done_col = col(&["completed", "done", "status"]);
    let cell = |r: &[String], c: Option<usize>| {
        c.and_then(|c| r.get(c))
            .map(|s| s.trim().to_owned())
            .unwrap_or_default()
    };

    let mut tx = db.begin().await?;
    let sections: Vec<TeammateTaskSection> = sqlx::query_as(
        r#"SELECT * FROM teammate_task_sections WHERE teammate_id = $1 AND workspace_id = $2
           ORDER BY position, created_at, id"#,
    )
    .bind(viewer)
    .bind(workspace_id)
    .fetch_all(&mut *tx)
    .await?;
    let default_section = sections
        .iter()
        .find(|s| s.assigned)
        .or_else(|| sections.first())
        .map(|s| s.id.clone())
        .ok_or_else(|| Error::NotFound("My Tasks sections".into()))?;
    let mut fields =
        crate::repo::fields::io::CsvFieldImporter::new(&mut tx, workspace_id, None, header).await?;
    let mut out = Imported { tasks: vec![] };
    for r in body {
        let name = cell(r, Some(name_col));
        if name.is_empty() {
            continue;
        }
        let section_name = cell(r, section_col);
        let section_id = sections
            .iter()
            .find(|s| !section_name.is_empty() && s.name.eq_ignore_ascii_case(&section_name))
            .map(|s| s.id.clone())
            .unwrap_or_else(|| default_section.clone());
        let completed = matches!(
            cell(r, done_col).to_ascii_lowercase().as_str(),
            "true" | "yes" | "1" | "completed" | "done" | "x"
        );
        let description = cell(r, desc_col);
        let task: models::Task = sqlx::query_as(
            r#"INSERT INTO tasks (id, created_by, assignee_id, name, description, start_date, due_date, completed, completed_at)
               VALUES ($1, $2, $2, $3, $4, $5, $6, $7, CASE WHEN $7 THEN now() END) RETURNING *"#,
        )
        .bind(models::Task::new_id())
        .bind(viewer)
        .bind(name.chars().take(255).collect::<String>())
        .bind(if description.is_empty() {
            default_description()
        } else {
            text_doc(&description)
        })
        .bind(parse_date(&cell(r, start_col)))
        .bind(parse_date(&cell(r, due_col)))
        .bind(completed)
        .fetch_one(&mut *tx)
        .await?;
        crate::repo::tasks::insert_first_feed(&mut tx, &task.id, viewer).await?;
        fields.apply(&mut tx, &task.id, r, viewer).await?;
        let tt: models::TeammateTask = sqlx::query_as(
            r#"INSERT INTO teammate_tasks (id, teammate_id, teammate_task_section_id, workspace_id, task_id)
               VALUES ($1, $2, $3, $4, $5) RETURNING *"#,
        )
        .bind(models::TeammateTask::new_id())
        .bind(viewer)
        .bind(&section_id)
        .bind(workspace_id)
        .bind(&task.id)
        .fetch_one(&mut *tx)
        .await?;
        out.tasks.push((task, tt));
    }
    tx.commit().await?;
    Ok(out)
}
