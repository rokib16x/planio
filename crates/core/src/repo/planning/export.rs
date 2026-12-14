//! Project exports (CSV and JSON). The caller checks access.

use chrono::{DateTime, SecondsFormat, Utc};
use serde::Serialize;
use serde_json::{Value, json};

use super::text::{csv_line, doc_text};
use crate::{Result, db::Db, models::Project};

/// A file to download.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportFile {
    pub filename: String,
    pub mime_type: String,
    pub content: String,
}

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
}

/// The project's tasks and their subtasks (that the viewer may see), by
/// section order, then manual order; subtasks follow their parent.
async fn rows(db: &Db, viewer: &str, project_id: &str) -> Result<Vec<Row>> {
    Ok(sqlx::query_as(
        r#"WITH RECURSIVE top AS (
             SELECT t.id, s.name AS section, s.id AS section_id,
                    ARRAY[s.position, pt.position]::float8[] AS sort
             FROM project_tasks pt
             JOIN tasks t ON t.id = pt.task_id
             JOIN project_task_sections s ON s.id = pt.project_task_section_id
             WHERE pt.project_id = $1
           ), tree AS (
             SELECT id, section, section_id, sort FROM top
             UNION ALL
             SELECT c.id, tree.section, tree.section_id, tree.sort || c.position
             FROM tasks c JOIN tree ON c.task_parent_id = tree.id
             WHERE array_length(tree.sort, 1) < 12
           )
           SELECT t.id, t.name, tree.section, tree.section_id, tm.name AS assignee_name,
                  tm.email AS assignee_email, t.start_date, t.due_date, t.completed, t.completed_at,
                  t.created_at, t.task_kind,
                  CASE WHEN tree.id IN (SELECT id FROM top) THEN NULL ELSE t.task_parent_id END AS task_parent_id,
                  t.description,
                  ARRAY(SELECT g.name FROM task_tags tt JOIN tags g ON g.id = tt.tag_id
                        WHERE tt.task_id = t.id ORDER BY g.name)::text[] AS tags
           FROM tree
           JOIN tasks t ON t.id = tree.id
           LEFT JOIN teammates tm ON tm.id = t.assignee_id
           WHERE planio_task_visible(t.id, $2)
           ORDER BY tree.sort, t.created_at, t.id"#,
    )
    .bind(project_id)
    .bind(viewer)
    .fetch_all(db)
    .await?)
}

pub(crate) fn date(d: &Option<DateTime<Utc>>) -> String {
    d.map(|d| d.date_naive().to_string()).unwrap_or_default()
}

pub(crate) fn time(d: &Option<DateTime<Utc>>) -> String {
    d.map(|d| d.to_rfc3339_opts(SecondsFormat::Secs, true))
        .unwrap_or_default()
}

/// A file name from the project name (`Website launch.csv`).
pub(crate) fn file_name(name: &str, ext: &str) -> String {
    let base: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || " -_.".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect();
    let base = base.trim().trim_matches('.');
    format!("{}.{ext}", if base.is_empty() { "project" } else { base })
}

/// The CSV header (the import reads these columns back).
pub const CSV_HEADER: [&str; 14] = [
    "Task ID",
    "Name",
    "Section",
    "Assignee",
    "Assignee Email",
    "Start Date",
    "Due Date",
    "Completed",
    "Completed At",
    "Created At",
    "Kind",
    "Parent Task",
    "Tags",
    "Description",
];

pub async fn csv(db: &Db, viewer: &str, project: &Project) -> Result<ExportFile> {
    // Custom fields: one column each, after the built-in ones.
    let fields = crate::repo::fields::io::project_export_columns(db, viewer, &project.id).await?;
    let mut header: Vec<String> = CSV_HEADER.iter().map(|h| h.to_string()).collect();
    header.extend(fields.header());
    let mut out = csv_line(&header);
    for r in rows(db, viewer, &project.id).await? {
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
        ];
        line.extend(fields.cells(&r.id));
        out.push_str(&csv_line(&line));
    }
    Ok(ExportFile {
        filename: file_name(&project.name, "csv"),
        mime_type: "text/csv;charset=utf-8".into(),
        content: out,
    })
}

pub async fn json(db: &Db, viewer: &str, project: &Project) -> Result<ExportFile> {
    let rows = rows(db, viewer, &project.id).await?;
    let sections = super::views::sections(db, &project.id).await?;
    let fields = crate::repo::fields::io::project_export_columns(db, viewer, &project.id).await?;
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
            "description": doc_text(&r.description),
        })
    };
    // Nest subtasks under their parents.
    fn nest(all: &[Row], parent: &str, task_json: &dyn Fn(&Row) -> Value) -> Vec<Value> {
        all.iter()
            .filter(|r| r.task_parent_id.as_deref() == Some(parent))
            .map(|r| {
                let mut v = task_json(r);
                v["subtasks"] = Value::Array(nest(all, &r.id, task_json));
                v
            })
            .collect()
    }
    let sections: Vec<Value> = sections
        .iter()
        .map(|s| {
            let tasks: Vec<Value> = rows
                .iter()
                .filter(|r| r.section_id == s.id && r.task_parent_id.is_none())
                .map(|r| {
                    let mut v = task_json(r);
                    v["subtasks"] = Value::Array(nest(&rows, &r.id, &task_json));
                    v
                })
                .collect();
            json!({ "id": s.id, "name": s.name, "tasks": tasks })
        })
        .collect();
    let doc = json!({
        "format": "planio.project.v1",
        "exportedAt": Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true),
        "project": {
            "id": project.id,
            "name": project.name,
            "descriptionTitle": project.description_title,
            "description": doc_text(&project.description),
            "dueDate": project.due_date.map(|d| d.date_naive().to_string()),
            "isPrivate": project.is_private,
            "archived": project.archived_at.is_some(),
            "createdAt": project.created_at.to_rfc3339_opts(SecondsFormat::Secs, true),
        },
        "sections": sections,
    });
    Ok(ExportFile {
        filename: file_name(&project.name, "json"),
        mime_type: "application/json".into(),
        content: serde_json::to_string_pretty(&doc).unwrap_or_default(),
    })
}
