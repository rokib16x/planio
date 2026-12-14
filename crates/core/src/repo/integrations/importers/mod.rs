//! Importers: Trello / Jira / Asana / Monday CSV exports, a generic CSV and
//! Trello JSON board exports, into an existing project.
//!
//! 1. [`preview`] parses the file with the source's preset (or the client's
//!    column [`Mapping`]), and returns the headers, the mapping, the first
//!    rows and a dry-run [`Report`] of what an import would do (sections,
//!    tags, assignee matches, rows already imported) without writing.
//! 2. [`start`] stores the file in an `import_jobs` row and runs it in the
//!    background ([`run_job`]): tasks in batches of [`BATCH`] per
//!    transaction, with progress on `importJobUpdated`. Sections and tags
//!    are created as needed; assignees are workspace members matched by
//!    email or name (unmatched names are listed in the report); subtasks come
//!    from a parent column or Trello checklists; comments from Jira comment
//!    columns or Trello `commentCard` actions.
//! 3. **Idempotent re-runs**: every imported row is recorded in
//!    `import_items` under `(project, source, external key)` (the source's
//!    id column, else a hash of name, section and parent), and a re-run skips
//!    those rows. Starting the same file again for the same project is
//!    refused with `Conflict` unless `force` is set (rows are still skipped).
//!
//! Jobs are claimed with an atomic `queued → running` update; [`sweep`]
//! (hourly-ish, any instance) picks up queued jobs whose runner was lost and
//! fails jobs stuck in `running`.

pub mod sources;
pub mod trello;

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
pub use sources::{ImportRow, Mapping, Parsed, Source};

use super::{
    events::IMPORT_JOB_UPDATED,
    project_member_writer, sha256_hex,
    taskgen::{self, Created, TaskSpec},
};
use crate::{
    Error, Result,
    db::Db,
    events::EventBus,
    id::new_id,
    repo::{planning::text::text_doc, tasks::assign_task},
};

/// Largest file and number of rows per import.
pub const MAX_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_ROWS: usize = 5000;
/// Rows per transaction.
pub const BATCH: usize = 100;
/// Above this many tasks, per-task live events are skipped (clients reload
/// the project when the job finishes).
pub const LIVE_EVENT_LIMIT: usize = 300;

/// What an import did (or would do, for a dry run).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Report {
    pub rows: usize,
    pub tasks_created: usize,
    pub subtasks_created: usize,
    pub sections_created: Vec<String>,
    pub tags_created: Vec<String>,
    pub comments_created: usize,
    pub completed: usize,
    pub assigned: usize,
    pub unmatched_assignees: Vec<String>,
    pub skipped_existing: usize,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct ImportJob {
    pub id: String,
    pub workspace_id: String,
    pub project_id: String,
    pub created_by: String,
    pub source: String,
    pub file_name: String,
    pub status: String,
    pub total: i32,
    pub processed: i32,
    pub report: Value,
    pub error: String,
    pub created_at: DateTime<Utc>,
    pub started_at: Option<DateTime<Utc>>,
    pub finished_at: Option<DateTime<Utc>>,
}

const JOB_COLS: &str = "id, workspace_id, project_id, created_by, source, file_name, status, total, processed, report, error, created_at, started_at, finished_at";

/// [`preview`]'s answer.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Preview {
    pub source: Source,
    pub headers: Vec<String>,
    pub mapping: Mapping,
    pub sample: Vec<ImportRow>,
    pub report: Report,
    /// A job already imported this exact file into the project.
    pub already_imported_at: Option<DateTime<Utc>>,
}

fn check_size(content: &str) -> Result<()> {
    if content.len() > MAX_BYTES {
        return Err(Error::Invalid(format!(
            "the file is larger than {} MB",
            MAX_BYTES / 1024 / 1024
        )));
    }
    Ok(())
}

fn parse_checked(source: Source, content: &str, mapping: Option<Mapping>) -> Result<Parsed> {
    check_size(content)?;
    let p = sources::parse(source, content, mapping)?;
    if p.rows.is_empty() {
        return Err(Error::Invalid("no rows to import".into()));
    }
    if p.rows.len() > MAX_ROWS {
        return Err(Error::Invalid(format!(
            "at most {MAX_ROWS} rows can be imported at once"
        )));
    }
    Ok(p)
}

/// Rows of `parsed` whose parent is another row of the file (or a task
/// imported before): `key → parent key`.
fn resolve_parents(
    rows: &[ImportRow],
    existing: &HashMap<String, String>,
) -> HashMap<String, String> {
    let by_key: HashSet<&str> = rows.iter().map(|r| r.external_key.as_str()).collect();
    let mut by_name: HashMap<String, &str> = HashMap::new();
    for r in rows {
        by_name
            .entry(r.name.to_lowercase())
            .or_insert(r.external_key.as_str());
    }
    let mut out = HashMap::new();
    for r in rows {
        let p = r.parent.trim();
        if p.is_empty() {
            continue;
        }
        let as_key = format!("id:{p}");
        let parent = if by_key.contains(as_key.as_str()) || existing.contains_key(&as_key) {
            Some(as_key)
        } else {
            by_name.get(&p.to_lowercase()).map(|k| (*k).to_owned())
        };
        if let Some(pk) = parent.filter(|pk| *pk != r.external_key) {
            out.insert(r.external_key.clone(), pk);
        }
    }
    // Break cycles: a row whose parent chain loops comes in as a top-level task.
    let keys: Vec<String> = out.keys().cloned().collect();
    for k in keys {
        let mut seen = HashSet::new();
        let mut cur = k.clone();
        while let Some(p) = out.get(&cur) {
            if !seen.insert(cur.clone()) {
                out.remove(&k);
                break;
            }
            cur = p.clone();
        }
    }
    out
}

/// Already imported rows of the project and source: `key → task id`.
async fn existing_items(
    db: &Db,
    project_id: &str,
    source: Source,
) -> Result<HashMap<String, String>> {
    let rows: Vec<(String, String)> = sqlx::query_as(
        "SELECT external_key, task_id FROM import_items WHERE project_id = $1 AND source = $2",
    )
    .bind(project_id)
    .bind(source.as_str())
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().collect())
}

/// The dry-run report: what [`run_job`] would create.
async fn dry_run(
    db: &Db,
    ws: &str,
    project_id: &str,
    source: Source,
    p: &Parsed,
) -> Result<Report> {
    let mut conn = db.acquire().await?;
    let sections = taskgen::sections(&mut conn, project_id).await?;
    let tags = taskgen::workspace_tags(&mut conn, ws).await?;
    let members = taskgen::members(&mut conn, ws).await?;
    drop(conn);
    let existing = existing_items(db, project_id, source).await?;
    let parents = resolve_parents(&p.rows, &existing);
    let mut r = Report {
        rows: p.rows.len(),
        warnings: p.warnings.clone(),
        ..Default::default()
    };
    let mut new_sections: Vec<String> = Vec::new();
    let mut new_tags: Vec<String> = Vec::new();
    for row in &p.rows {
        if existing.contains_key(&row.external_key) {
            r.skipped_existing += 1;
            continue;
        }
        if parents.contains_key(&row.external_key) {
            r.subtasks_created += 1;
        } else {
            r.tasks_created += 1;
            let s = if row.section.trim().is_empty() {
                None
            } else {
                Some(row.section.trim())
            };
            if let Some(s) = s
                && !sections.iter().any(|x| x.name.eq_ignore_ascii_case(s))
                && !new_sections.iter().any(|x| x.eq_ignore_ascii_case(s))
            {
                new_sections.push(s.to_owned());
            }
        }
        r.subtasks_created += row.subtasks.len();
        r.comments_created += row
            .comments
            .iter()
            .filter(|c| !c.text.trim().is_empty())
            .count();
        if row.completed {
            r.completed += 1;
        }
        for t in &row.tags {
            if !tags.iter().any(|(_, n)| n.eq_ignore_ascii_case(t))
                && !new_tags.iter().any(|x| x.eq_ignore_ascii_case(t))
            {
                new_tags.push(t.clone());
            }
        }
        if !row.assignee.trim().is_empty() {
            if taskgen::match_member(&members, &row.assignee).is_some() {
                r.assigned += 1;
            } else if !r
                .unmatched_assignees
                .iter()
                .any(|a| a.eq_ignore_ascii_case(row.assignee.trim()))
            {
                r.unmatched_assignees.push(row.assignee.trim().to_owned());
            }
        }
    }
    r.sections_created = new_sections;
    r.tags_created = new_tags;
    Ok(r)
}

/// `previewImport` (dry run): see the module docs.
pub async fn preview(
    db: &Db,
    viewer: &str,
    project_id: &str,
    source: Source,
    content: &str,
    mapping: Option<Mapping>,
) -> Result<Preview> {
    let ws = project_member_writer(db, viewer, project_id).await?;
    check_size(content)?;
    // A wrong mapping still returns the headers, so the client can fix it.
    let parsed = match sources::parse(source, content, mapping.clone()) {
        Ok(p) => p,
        Err(Error::Invalid(m)) if source != Source::TrelloJson => {
            let headers = crate::repo::planning::text::parse_csv(content)
                .into_iter()
                .next()
                .unwrap_or_default();
            if headers.is_empty() {
                return Err(Error::Invalid(m));
            }
            return Ok(Preview {
                source,
                mapping: mapping.unwrap_or_else(|| sources::suggest_mapping(source, &headers)),
                headers,
                sample: vec![],
                report: Report {
                    warnings: vec![m],
                    ..Default::default()
                },
                already_imported_at: None,
            });
        }
        Err(e) => return Err(e),
    };
    if parsed.rows.len() > MAX_ROWS {
        return Err(Error::Invalid(format!(
            "at most {MAX_ROWS} rows can be imported at once"
        )));
    }
    let report = dry_run(db, &ws, project_id, source, &parsed).await?;
    let already: Option<DateTime<Utc>> = sqlx::query_scalar(
        r#"SELECT max(finished_at) FROM import_jobs
           WHERE project_id = $1 AND content_hash = $2 AND status = 'succeeded'"#,
    )
    .bind(project_id)
    .bind(sha256_hex(content.as_bytes()))
    .fetch_one(db)
    .await?;
    Ok(Preview {
        source,
        headers: parsed.headers.clone(),
        mapping: parsed.mapping.clone(),
        sample: parsed.rows.iter().take(20).cloned().collect(),
        report,
        already_imported_at: already,
    })
}

#[allow(clippy::too_many_arguments)]
/// `startImport`: queue a job (see the module docs) and return it. The
/// caller runs it with [`run_job`] (in the background).
pub async fn start(
    db: &Db,
    viewer: &str,
    project_id: &str,
    source: Source,
    file_name: &str,
    content: &str,
    mapping: Option<Mapping>,
    force: bool,
) -> Result<ImportJob> {
    let ws = project_member_writer(db, viewer, project_id).await?;
    let parsed = parse_checked(source, content, mapping)?;
    let hash = sha256_hex(content.as_bytes());
    if !force {
        let dup: Option<(String, DateTime<Utc>)> = sqlx::query_as(
            r#"SELECT status, created_at FROM import_jobs
               WHERE project_id = $1 AND content_hash = $2 AND status IN ('queued', 'running', 'succeeded')
               ORDER BY created_at DESC LIMIT 1"#,
        )
        .bind(project_id)
        .bind(&hash)
        .fetch_optional(db)
        .await?;
        if let Some((status, at)) = dup {
            return Err(Error::Conflict(if status == "succeeded" {
                format!(
                    "this file was already imported into the project on {}",
                    at.format("%Y-%m-%d %H:%M UTC")
                )
            } else {
                "this file is being imported already".into()
            }));
        }
    }
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        r#"INSERT INTO import_jobs (id, workspace_id, project_id, created_by, source, file_name, content_hash,
             content, mapping, total)
           VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10) RETURNING {JOB_COLS}"#
    )))
    .bind(new_id("0IJ"))
    .bind(&ws)
    .bind(project_id)
    .bind(viewer)
    .bind(source.as_str())
    .bind(file_name.chars().take(255).collect::<String>())
    .bind(hash)
    .bind(content)
    .bind(serde_json::to_value(&parsed.mapping).unwrap_or_default())
    .bind(i32::try_from(parsed.rows.len()).unwrap_or(i32::MAX))
    .fetch_one(db)
    .await?)
}

/// A job the viewer may see (they can see the project).
pub async fn job(db: &Db, viewer: &str, id: &str) -> Result<ImportJob> {
    let j: ImportJob = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {JOB_COLS} FROM import_jobs WHERE id = $1"
    )))
    .bind(id)
    .fetch_optional(db)
    .await?
    .ok_or_else(|| Error::NotFound(format!("import {id}")))?;
    crate::repo::planning::project_access(db, viewer, &j.project_id)
        .await
        .map_err(|_| Error::NotFound(format!("import {id}")))?;
    Ok(j)
}

/// Recent jobs of the workspace that the viewer may see.
pub async fn jobs(db: &Db, viewer: &str, workspace_id: &str, limit: i64) -> Result<Vec<ImportJob>> {
    crate::repo::util::ensure_member(db, viewer, workspace_id).await?;
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        r#"SELECT {JOB_COLS} FROM import_jobs WHERE workspace_id = $1
             AND planio_project_visible(project_id, $2)
           ORDER BY created_at DESC LIMIT $3"#
    )))
    .bind(workspace_id)
    .bind(viewer)
    .bind(limit.clamp(1, 100))
    .fetch_all(db)
    .await?)
}

async fn emit_job(db: &Db, bus: &EventBus, id: &str) {
    if let Ok(j) = sqlx::query_as::<_, ImportJob>(sqlx::AssertSqlSafe(format!(
        "SELECT {JOB_COLS} FROM import_jobs WHERE id = $1"
    )))
    .bind(id)
    .fetch_one(db)
    .await
    {
        bus.emit(IMPORT_JOB_UPDATED, &j.workspace_id, "", &j.id, &j);
    }
}

struct JobRow {
    id: String,
    workspace_id: String,
    project_id: String,
    created_by: String,
    source: String,
    content: String,
    mapping: Value,
}

/// Run a queued job (claims it first; a job claimed elsewhere is left
/// alone). Errors end up in the job's `error`.
pub async fn run_job(db: &Db, bus: &EventBus, id: &str) -> Result<()> {
    let claimed: Option<(String, String, String, String, String, String, Value)> = sqlx::query_as(
        r#"UPDATE import_jobs SET status = 'running', started_at = now()
           WHERE id = $1 AND status = 'queued'
           RETURNING id, workspace_id, project_id, created_by, source, content, mapping"#,
    )
    .bind(id)
    .fetch_optional(db)
    .await?;
    let Some((id, workspace_id, project_id, created_by, source, content, mapping)) = claimed else {
        return Ok(());
    };
    let job = JobRow {
        id,
        workspace_id,
        project_id,
        created_by,
        source,
        content,
        mapping,
    };
    emit_job(db, bus, &job.id).await;
    let result = execute(db, bus, &job).await;
    let (status, report, error) = match result {
        Ok(r) => (
            "succeeded",
            serde_json::to_value(r).unwrap_or_default(),
            String::new(),
        ),
        Err((e, r)) => (
            "failed",
            serde_json::to_value(r).unwrap_or_default(),
            e.to_string(),
        ),
    };
    sqlx::query(
        r#"UPDATE import_jobs SET status = $2, report = $3, error = $4, finished_at = now(), content = ''
           WHERE id = $1"#,
    )
    .bind(&job.id)
    .bind(status)
    .bind(report)
    .bind(error)
    .execute(db)
    .await?;
    emit_job(db, bus, &job.id).await;
    Ok(())
}

/// The import itself. On error, returns what was done so far.
#[allow(clippy::result_large_err)]
async fn execute(
    db: &Db,
    bus: &EventBus,
    job: &JobRow,
) -> std::result::Result<Report, (Error, Report)> {
    let mut report = Report::default();
    let fail = |e: Error, r: &Report| (e, r.clone());
    let source = Source::parse(&job.source).map_err(|e| fail(e, &report))?;
    let mapping: Option<Mapping> = serde_json::from_value(job.mapping.clone()).ok();
    let parsed = parse_checked(source, &job.content, mapping).map_err(|e| fail(e, &report))?;
    // The creator must still be allowed to change the project.
    project_member_writer(db, &job.created_by, &job.project_id)
        .await
        .map_err(|e| fail(e, &report))?;
    report.rows = parsed.rows.len();
    report.warnings = parsed.warnings.clone();
    let mut existing = existing_items(db, &job.project_id, source)
        .await
        .map_err(|e| fail(e, &report))?;
    let parents = resolve_parents(&parsed.rows, &existing);
    let live = parsed.rows.len() <= LIVE_EVENT_LIMIT;

    let mut conn = db.acquire().await.map_err(|e| fail(e.into(), &report))?;
    let mut sections = taskgen::sections(&mut conn, &job.project_id)
        .await
        .map_err(|e| fail(e, &report))?;
    let mut tags = taskgen::workspace_tags(&mut conn, &job.workspace_id)
        .await
        .map_err(|e| fail(e, &report))?;
    let members = taskgen::members(&mut conn, &job.workspace_id)
        .await
        .map_err(|e| fail(e, &report))?;
    drop(conn);

    // Parents before children: top-level rows first, then subtasks by depth.
    let depth = |k: &str| {
        let mut d = 0;
        let mut cur = k.to_owned();
        while let Some(p) = parents.get(&cur) {
            d += 1;
            cur = p.clone();
            if d > 50 {
                break;
            }
        }
        d
    };
    let mut order: Vec<&ImportRow> = parsed.rows.iter().collect();
    order.sort_by_key(|r| depth(&r.external_key));

    let mut processed = 0usize;
    for chunk in order.chunks(BATCH) {
        let mut created = Created::default();
        let r = import_batch(
            db,
            job,
            source,
            chunk,
            &parents,
            &mut existing,
            &mut sections,
            &mut tags,
            &members,
            &mut created,
            &mut report,
        )
        .await;
        if let Err(e) = r {
            return Err((e, report));
        }
        processed += chunk.len();
        sqlx::query("UPDATE import_jobs SET processed = $2 WHERE id = $1")
            .bind(&job.id)
            .bind(i32::try_from(processed).unwrap_or(i32::MAX))
            .execute(db)
            .await
            .map_err(|e| fail(e.into(), &report))?;
        if live {
            taskgen::emit_created(db, bus, &job.workspace_id, "", &created).await;
        }
        emit_job(db, bus, &job.id).await;
    }
    Ok(report)
}

#[allow(clippy::too_many_arguments)]
async fn import_batch(
    db: &Db,
    job: &JobRow,
    source: Source,
    rows: &[&ImportRow],
    parents: &HashMap<String, String>,
    existing: &mut HashMap<String, String>,
    sections: &mut Vec<crate::models::ProjectTaskSection>,
    tags: &mut Vec<taskgen::TagRef>,
    members: &[(String, String, String)],
    created: &mut Created,
    report: &mut Report,
) -> Result<()> {
    let mut tx = db.begin().await?;
    let mut assignments: Vec<(String, String)> = Vec::new();
    for row in rows {
        if existing.contains_key(&row.external_key) {
            report.skipped_existing += 1;
            continue;
        }
        let parent_task = parents
            .get(&row.external_key)
            .and_then(|pk| existing.get(pk).cloned());
        if parents.contains_key(&row.external_key) && parent_task.is_none() {
            report.warnings.push(format!(
                "line {}: the parent task was not found; imported as a top-level task",
                row.line
            ));
        }
        let section_id = if parent_task.is_some() {
            None
        } else if row.section.trim().is_empty() {
            Some(
                taskgen::first_section(&mut tx, &job.project_id, sections, &mut created.sections)
                    .await?,
            )
        } else {
            Some(
                taskgen::section_named(
                    &mut tx,
                    &job.project_id,
                    &row.section,
                    sections,
                    &mut created.sections,
                )
                .await?,
            )
        };
        let ins = taskgen::insert_task(
            &mut tx,
            TaskSpec {
                created_by: &job.created_by,
                name: &row.name,
                description: (!row.description.trim().is_empty())
                    .then(|| text_doc(row.description.trim())),
                start: row.start,
                due: row.due,
                completed: row.completed,
                project_section: section_id.as_deref().map(|s| (job.project_id.as_str(), s)),
                parent: parent_task.as_deref(),
            },
        )
        .await?;
        let task_id = ins.task.id.clone();
        if parent_task.is_some() {
            report.subtasks_created += 1;
        } else {
            report.tasks_created += 1;
        }
        if row.completed {
            report.completed += 1;
        }
        let mut tagged = false;
        for t in &row.tags {
            if let Some(tag) =
                taskgen::tag_named(&mut tx, &job.workspace_id, t, tags, true, &mut created.tags)
                    .await?
            {
                taskgen::add_tag(&mut tx, &task_id, &tag).await?;
                tagged = true;
            }
        }
        if tagged {
            created.tagged_tasks.push(task_id.clone());
        }
        for (name, done) in &row.subtasks {
            let sub = taskgen::insert_task(
                &mut tx,
                TaskSpec {
                    created_by: &job.created_by,
                    name,
                    description: None,
                    start: None,
                    due: None,
                    completed: *done,
                    project_section: None,
                    parent: Some(&task_id),
                },
            )
            .await?;
            report.subtasks_created += 1;
            created.tasks.push((sub.task, None));
        }
        for c in &row.comments {
            if c.text.trim().is_empty() {
                continue;
            }
            let author = taskgen::match_member(members, &c.author);
            let text = match (&author, c.author.trim().is_empty()) {
                (Some(_), _) | (None, true) => c.text.trim().to_owned(),
                (None, false) => format!("{}: {}", c.author.trim(), c.text.trim()),
            };
            taskgen::add_comment(
                &mut tx,
                &task_id,
                author.as_deref().unwrap_or(&job.created_by),
                text_doc(&text),
                c.at,
            )
            .await?;
            report.comments_created += 1;
        }
        if !row.assignee.trim().is_empty() {
            match taskgen::match_member(members, &row.assignee) {
                Some(m) => assignments.push((task_id.clone(), m)),
                None => {
                    if !report
                        .unmatched_assignees
                        .iter()
                        .any(|a| a.eq_ignore_ascii_case(row.assignee.trim()))
                    {
                        report
                            .unmatched_assignees
                            .push(row.assignee.trim().to_owned());
                    }
                }
            }
        }
        sqlx::query(
            r#"INSERT INTO import_items (project_id, source, external_key, task_id, job_id)
               VALUES ($1, $2, $3, $4, $5) ON CONFLICT DO NOTHING"#,
        )
        .bind(&job.project_id)
        .bind(source.as_str())
        .bind(&row.external_key)
        .bind(&task_id)
        .bind(&job.id)
        .execute(&mut *tx)
        .await?;
        // Children later in this batch find their parent here (the whole job
        // fails if the batch doesn't commit).
        existing.insert(row.external_key.clone(), task_id);
        created.tasks.push((ins.task, ins.project_task));
    }
    tx.commit().await?;
    report.sections_created = merge_names(
        &report.sections_created,
        created.sections.iter().map(|s| s.name.clone()),
    );
    report.tags_created = merge_names(
        &report.tags_created,
        created.tags.iter().map(|t| t.name.clone()),
    );
    for (task_id, assignee) in assignments {
        match assign_task(db, &task_id, &assignee, &job.workspace_id).await {
            Ok(res) => {
                report.assigned += 1;
                created.assignments.push(res);
            }
            Err(e) => tracing::warn!(error = %e, "import: could not assign a task"),
        }
    }
    Ok(())
}

fn merge_names(have: &[String], add: impl Iterator<Item = String>) -> Vec<String> {
    let mut out = have.to_vec();
    for n in add {
        if !out.contains(&n) {
            out.push(n);
        }
    }
    out
}

/// Pick up lost jobs: queued for over a minute (their runner was lost, e.g.
/// a restart) are run here; running for over an hour are failed. Uses
/// `SKIP LOCKED` so instances don't take the same job.
pub async fn sweep(db: &Db, bus: &EventBus) -> Result<usize> {
    sqlx::query(
        r#"UPDATE import_jobs SET status = 'failed', error = 'the import was interrupted', finished_at = now(), content = ''
           WHERE status = 'running' AND started_at < now() - interval '1 hour'"#,
    )
    .execute(db)
    .await?;
    let ids: Vec<String> = sqlx::query_scalar(
        r#"SELECT id FROM import_jobs WHERE status = 'queued' AND created_at < now() - interval '1 minute'
           ORDER BY created_at LIMIT 5 FOR UPDATE SKIP LOCKED"#,
    )
    .fetch_all(db)
    .await?;
    for id in &ids {
        run_job(db, bus, id).await?;
    }
    Ok(ids.len())
}

/// A job as JSON for MCP.
pub fn job_json(j: &ImportJob) -> Value {
    json!({
        "id": j.id,
        "projectId": j.project_id,
        "source": j.source,
        "fileName": j.file_name,
        "status": j.status,
        "total": j.total,
        "processed": j.processed,
        "report": j.report,
        "error": j.error,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(key: &str, name: &str, parent: &str) -> ImportRow {
        ImportRow {
            external_key: key.into(),
            name: name.into(),
            parent: parent.into(),
            ..Default::default()
        }
    }

    #[test]
    fn parents() {
        let rows = vec![
            row("id:1", "Epic", ""),
            row("id:2", "Child by id", "1"),
            row("id:3", "Child by name", "epic"),
            row("id:4", "Orphan", "missing"),
            row("id:5", "Loop A", "6"),
            row("id:6", "Loop B", "5"),
        ];
        let p = resolve_parents(&rows, &HashMap::new());
        assert_eq!(p.get("id:2").map(String::as_str), Some("id:1"));
        assert_eq!(p.get("id:3").map(String::as_str), Some("id:1"));
        assert!(!p.contains_key("id:4"));
        // A loop keeps at most one of the two links.
        assert!(!(p.contains_key("id:5") && p.contains_key("id:6")));
        let existing = HashMap::from([("id:9".to_owned(), "0BAx".to_owned())]);
        let p = resolve_parents(&[row("id:10", "Late child", "9")], &existing);
        assert_eq!(p.get("id:10").map(String::as_str), Some("id:9"));
    }
}
