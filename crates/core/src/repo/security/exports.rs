//! Data exports, built in the background as a ZIP of JSON files (plus the
//! attachment files) and downloadable for [`EXPORT_TTL_DAYS`] by the person
//! who asked (`GET /api/exports/<id>/download`).
//!
//! - **Workspace export** (admins): the workspace, members, projects with
//!   their members, sections, placements, status updates, briefs and links,
//!   tasks (with subtasks), comments, likes, tags, collaborators, files and
//!   links, dependencies, portfolios, goals, messages, and every attachment
//!   stored by Planio. **Privacy decision:** other people's private projects
//!   the requesting admin is not a member of are left out, with their tasks
//!   (unless the task is also in an included project), like everywhere else
//!   in Planio: admin rights don't grant reading private projects. Trashed
//!   and archived projects are included.
//! - **Personal export** ("download my data", any user, GDPR): profile,
//!   preferences, memberships, sessions, API tokens and OAuth grants (no
//!   secrets), SSO identities, 2FA status, the tasks they created or are
//!   assigned (that they may see), their comments, likes, messages and their
//!   security activity.
//!
//! Other areas add tables through [`register_extension`] (custom fields,
//! time entries, docs…): a name and a `SELECT` over the export's CTEs.
//! Columns whose name contains `hash` (and `secret`) are never exported.

use std::{
    io::{Cursor, Write},
    sync::{Mutex, OnceLock},
};

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{new_id, prefix};
use crate::{
    Error, Result,
    db::Db,
    repo::{
        collab::roles::{Role, require_role},
        media::Media,
    },
};

pub const EXPORT_TTL_DAYS: i64 = 7;
/// Attachments larger than this are listed but not copied into the archive.
pub const MAX_ATTACHMENT_BYTES: usize = 100 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct DataExport {
    pub id: String,
    pub kind: String,
    pub workspace_id: Option<String>,
    pub requested_by: String,
    pub status: String,
    pub progress: i32,
    pub storage_key: Option<String>,
    pub size_bytes: Option<i64>,
    pub error: Option<String>,
    pub expires_at: Option<DateTime<Utc>>,
    pub started_at: Option<DateTime<Utc>>,
    pub finished_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

impl DataExport {
    pub fn downloadable(&self) -> bool {
        self.status == "done" && self.expires_at.is_some_and(|e| e > Utc::now())
    }
}

/// An extra table in workspace exports: `(file name, SELECT …)`. The query
/// may use `$1` (workspace id), `$2` (requester), and the CTEs
/// `inc_projects(id)` and `inc_tasks(id)`.
pub type Extension = (&'static str, &'static str);

fn extensions() -> &'static Mutex<Vec<Extension>> {
    static EXT: OnceLock<Mutex<Vec<Extension>>> = OnceLock::new();
    EXT.get_or_init(Default::default)
}

/// Add a table to workspace exports (call once at startup).
pub fn register_extension(name: &'static str, select: &'static str) {
    let mut ext = extensions().lock().unwrap_or_else(|e| e.into_inner());
    if !ext.iter().any(|(n, _)| *n == name) {
        ext.push((name, select));
    }
}

/// Ask for a workspace export (admins). One at a time per workspace.
pub async fn request_workspace_export(
    db: &Db,
    viewer: &str,
    workspace_id: &str,
) -> Result<DataExport> {
    require_role(db, viewer, workspace_id, Role::Admin).await?;
    let busy: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM data_exports WHERE workspace_id = $1 AND kind = 'workspace' AND status IN ('queued', 'running'))",
    )
    .bind(workspace_id)
    .fetch_one(db)
    .await?;
    if busy {
        return Err(Error::Conflict(
            "an export of this workspace is already in progress".into(),
        ));
    }
    insert(db, "workspace", Some(workspace_id), viewer).await
}

/// Ask for a personal data export. One at a time per person.
pub async fn request_personal_export(db: &Db, viewer: &str) -> Result<DataExport> {
    let busy: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM data_exports WHERE requested_by = $1 AND kind = 'personal' AND status IN ('queued', 'running'))",
    )
    .bind(viewer)
    .fetch_one(db)
    .await?;
    if busy {
        return Err(Error::Conflict("your export is already in progress".into()));
    }
    insert(db, "personal", None, viewer).await
}

async fn insert(
    db: &Db,
    kind: &str,
    workspace_id: Option<&str>,
    viewer: &str,
) -> Result<DataExport> {
    Ok(sqlx::query_as(
        "INSERT INTO data_exports (id, kind, workspace_id, requested_by) VALUES ($1, $2, $3, $4) RETURNING *",
    )
    .bind(new_id(prefix::DATA_EXPORT))
    .bind(kind)
    .bind(workspace_id)
    .bind(viewer)
    .fetch_one(db)
    .await?)
}

/// The viewer's exports of a workspace (admins), newest first.
pub async fn workspace_exports(
    db: &Db,
    viewer: &str,
    workspace_id: &str,
) -> Result<Vec<DataExport>> {
    require_role(db, viewer, workspace_id, Role::Admin).await?;
    Ok(sqlx::query_as(
        "SELECT * FROM data_exports WHERE workspace_id = $1 AND kind = 'workspace' AND requested_by = $2 ORDER BY created_at DESC LIMIT 20",
    )
    .bind(workspace_id)
    .bind(viewer)
    .fetch_all(db)
    .await?)
}

pub async fn personal_exports(db: &Db, viewer: &str) -> Result<Vec<DataExport>> {
    Ok(sqlx::query_as(
        "SELECT * FROM data_exports WHERE requested_by = $1 AND kind = 'personal' ORDER BY created_at DESC LIMIT 20",
    )
    .bind(viewer)
    .fetch_all(db)
    .await?)
}

/// An export the viewer may download now: theirs, finished, not expired,
/// and (for a workspace export) they are still an admin.
pub async fn downloadable(db: &Db, viewer: &str, id: &str) -> Result<DataExport> {
    let row: Option<DataExport> = sqlx::query_as("SELECT * FROM data_exports WHERE id = $1")
        .bind(id)
        .fetch_optional(db)
        .await?;
    let Some(e) = row.filter(|e| e.requested_by == viewer) else {
        return Err(Error::NotFound(format!("export {id}")));
    };
    if let Some(ws) = &e.workspace_id {
        require_role(db, viewer, ws, Role::Admin).await?;
    }
    if !e.downloadable() || e.storage_key.is_none() {
        return Err(Error::NotFound(format!("export {id}")));
    }
    Ok(e)
}

/// The download's file name.
pub async fn file_name(db: &Db, e: &DataExport) -> Result<String> {
    let date = e.created_at.format("%Y-%m-%d");
    let label = match &e.workspace_id {
        Some(ws) => sqlx::query_scalar::<_, String>("SELECT name FROM workspaces WHERE id = $1")
            .bind(ws)
            .fetch_optional(db)
            .await?
            .unwrap_or_else(|| "workspace".into()),
        None => "my-data".into(),
    };
    let slug: String = label
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect::<String>()
        .split('-')
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    Ok(format!(
        "planio-{}-{date}.zip",
        if slug.is_empty() { "export" } else { &slug }
    ))
}

// ---------------------------------------------------------------------------
// Building
// ---------------------------------------------------------------------------

const WORKSPACE_CTE: &str = r#"WITH RECURSIVE inc_projects AS (
    SELECT p.id FROM projects p WHERE p.workspace_id = $1
       AND (NOT p.is_private OR EXISTS (
             SELECT 1 FROM project_teammates pt WHERE pt.project_id = p.id AND pt.teammate_id = $2))
), roots AS (
    SELECT pt.task_id AS id FROM project_tasks pt JOIN inc_projects i ON i.id = pt.project_id
    UNION SELECT tt.task_id FROM teammate_tasks tt WHERE tt.workspace_id = $1
       AND NOT EXISTS (SELECT 1 FROM project_tasks pt WHERE pt.task_id = tt.task_id
                       AND pt.project_id NOT IN (SELECT id FROM inc_projects))
    UNION SELECT d.task_id FROM deleted_tasks d WHERE d.workspace_id = $1
       AND NOT EXISTS (SELECT 1 FROM deleted_project_tasks dp WHERE dp.task_id = d.task_id
                       AND dp.project_id NOT IN (SELECT id FROM inc_projects))
), inc_tasks(id) AS (
    SELECT id FROM roots
    UNION SELECT t.id FROM tasks t JOIN inc_tasks it ON t.task_parent_id = it.id
)
"#;

const WORKSPACE_SECTIONS: &[(&str, &str)] = &[
    ("workspace", "SELECT * FROM workspaces WHERE id = $1"),
    (
        "members",
        r#"SELECT wt.teammate_id AS id, t.name, t.email, t.image, wt.role, wt.is_owner,
                  wt.created_at AS joined_at, e.expires_at AS guest_access_expires_at
             FROM workspace_teammates wt JOIN teammates t ON t.id = wt.teammate_id
             LEFT JOIN guest_access_expirations e ON e.workspace_id = wt.workspace_id AND e.teammate_id = wt.teammate_id
            WHERE wt.workspace_id = $1 ORDER BY t.name"#,
    ),
    ("tags", "SELECT * FROM tags WHERE workspace_id = $1"),
    (
        "projects",
        "SELECT p.* FROM projects p WHERE p.id IN (SELECT id FROM inc_projects)",
    ),
    (
        "project_members",
        "SELECT * FROM project_teammates WHERE project_id IN (SELECT id FROM inc_projects)",
    ),
    (
        "sections",
        "SELECT * FROM project_task_sections WHERE project_id IN (SELECT id FROM inc_projects)",
    ),
    (
        "project_tasks",
        "SELECT * FROM project_tasks WHERE project_id IN (SELECT id FROM inc_projects)",
    ),
    (
        "project_status_updates",
        "SELECT * FROM project_status_updates WHERE project_id IN (SELECT id FROM inc_projects)",
    ),
    (
        "project_briefs",
        "SELECT * FROM project_briefs WHERE project_id IN (SELECT id FROM inc_projects)",
    ),
    (
        "project_links",
        "SELECT * FROM project_links WHERE project_id IN (SELECT id FROM inc_projects)",
    ),
    (
        "tasks",
        "SELECT t.* FROM tasks t WHERE t.id IN (SELECT id FROM inc_tasks)",
    ),
    (
        "my_tasks_placements",
        "SELECT * FROM teammate_tasks WHERE workspace_id = $1 AND task_id IN (SELECT id FROM inc_tasks)",
    ),
    (
        "comments",
        "SELECT * FROM task_feeds WHERE task_id IN (SELECT id FROM inc_tasks)",
    ),
    (
        "comment_likes",
        "SELECT * FROM task_feed_likes WHERE task_id IN (SELECT id FROM inc_tasks)",
    ),
    (
        "task_likes",
        "SELECT * FROM task_likes WHERE task_id IN (SELECT id FROM inc_tasks)",
    ),
    (
        "task_tags",
        "SELECT * FROM task_tags WHERE task_id IN (SELECT id FROM inc_tasks)",
    ),
    (
        "task_collaborators",
        "SELECT * FROM task_collaborators WHERE task_id IN (SELECT id FROM inc_tasks)",
    ),
    (
        "task_files",
        "SELECT * FROM task_files WHERE task_id IN (SELECT id FROM inc_tasks)",
    ),
    (
        "task_links",
        "SELECT * FROM task_links WHERE deleted_at IS NULL AND task_id IN (SELECT id FROM inc_tasks)",
    ),
    (
        "task_dependencies",
        "SELECT * FROM task_dependencies WHERE task_id IN (SELECT id FROM inc_tasks) AND depends_on_task_id IN (SELECT id FROM inc_tasks)",
    ),
    (
        "portfolios",
        "SELECT * FROM portfolios WHERE workspace_id = $1",
    ),
    (
        "portfolio_projects",
        "SELECT pp.* FROM portfolio_projects pp JOIN portfolios p ON p.id = pp.portfolio_id WHERE p.workspace_id = $1 AND pp.project_id IN (SELECT id FROM inc_projects)",
    ),
    (
        "portfolio_members",
        "SELECT pm.* FROM portfolio_members pm JOIN portfolios p ON p.id = pm.portfolio_id WHERE p.workspace_id = $1",
    ),
    ("goals", "SELECT * FROM goals WHERE workspace_id = $1"),
    (
        "goal_projects",
        "SELECT gp.* FROM goal_projects gp JOIN goals g ON g.id = gp.goal_id WHERE g.workspace_id = $1 AND gp.project_id IN (SELECT id FROM inc_projects)",
    ),
    (
        "goal_tasks",
        "SELECT gt.* FROM goal_tasks gt JOIN goals g ON g.id = gt.goal_id WHERE g.workspace_id = $1 AND gt.task_id IN (SELECT id FROM inc_tasks)",
    ),
    (
        "goal_updates",
        "SELECT gu.* FROM goal_updates gu JOIN goals g ON g.id = gu.goal_id WHERE g.workspace_id = $1",
    ),
    (
        "messages",
        "SELECT * FROM workspace_messages WHERE workspace_id = $1",
    ),
    (
        "message_likes",
        "SELECT l.* FROM workspace_message_likes l JOIN workspace_messages m ON m.id = l.message_id WHERE m.workspace_id = $1",
    ),
];

const PERSONAL_SECTIONS: &[(&str, &str)] = &[
    (
        "profile",
        "SELECT id, name, email, image, created_at, updated_at FROM teammates WHERE id = $1",
    ),
    (
        "preferences",
        "SELECT * FROM teammate_preferences WHERE teammate_id = $1",
    ),
    (
        "memberships",
        "SELECT w.id AS workspace_id, w.name AS workspace_name, wt.role, wt.is_owner, wt.created_at AS joined_at FROM workspace_teammates wt JOIN workspaces w ON w.id = wt.workspace_id WHERE wt.teammate_id = $1",
    ),
    ("sessions", "SELECT * FROM sessions WHERE teammate_id = $1"),
    (
        "api_tokens",
        "SELECT * FROM api_tokens WHERE teammate_id = $1",
    ),
    (
        "oauth_grants",
        "SELECT * FROM oauth_grants WHERE teammate_id = $1",
    ),
    (
        "sso_identities",
        "SELECT * FROM sso_identities WHERE teammate_id = $1",
    ),
    (
        "two_factor",
        "SELECT enabled_at, created_at FROM two_factor_totp WHERE teammate_id = $1 AND enabled_at IS NOT NULL",
    ),
    (
        "tasks",
        "SELECT * FROM tasks WHERE (created_by = $1 OR assignee_id = $1) AND planio_task_visible(id, $1)",
    ),
    (
        "comments",
        "SELECT * FROM task_feeds WHERE teammate_id = $1",
    ),
    (
        "task_likes",
        "SELECT * FROM task_likes WHERE teammate_id = $1",
    ),
    (
        "comment_likes",
        "SELECT * FROM task_feed_likes WHERE teammate_id = $1",
    ),
    (
        "messages",
        "SELECT * FROM workspace_messages WHERE author_id = $1",
    ),
    (
        "favorite_projects",
        "SELECT * FROM favorite_projects WHERE teammate_id = $1",
    ),
    (
        "saved_searches",
        "SELECT * FROM saved_searches WHERE teammate_id = $1",
    ),
    (
        "security_activity",
        "SELECT * FROM audit_events WHERE actor_id = $1 OR (target_type = 'teammate' AND target_id = $1)",
    ),
];

/// Run one `SELECT` as a JSON array, without secret columns.
async fn dump(db: &Db, cte: &str, select: &str, a: &str, b: &str) -> Result<Value> {
    let sql = format!(
        r#"{cte} SELECT coalesce(jsonb_agg((
               SELECT coalesce(jsonb_object_agg(k, v), '{{}}'::jsonb) FROM jsonb_each(to_jsonb(x)) AS e(k, v)
                WHERE k NOT LIKE '%hash%' AND k NOT IN ('secret', 'pkce_verifier', 'token')
           )), '[]'::jsonb) FROM ({select}) x"#
    );
    let mut q = sqlx::query_scalar::<_, Value>(sqlx::AssertSqlSafe(sql)).bind(a);
    if cte.contains("$2") || select.contains("$2") {
        q = q.bind(b);
    }
    Ok(q.fetch_one(db).await?)
}

async fn set_progress(db: &Db, id: &str, pct: i32) -> Result<()> {
    sqlx::query("UPDATE data_exports SET progress = $2 WHERE id = $1")
        .bind(id)
        .bind(pct.clamp(0, 99))
        .execute(db)
        .await?;
    Ok(())
}

fn safe_file_name(name: &str) -> String {
    let n: String = name
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '\0' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .take(120)
        .collect();
    let n = n.trim_start_matches('.').trim().to_owned();
    if n.is_empty() { "file".into() } else { n }
}

/// Build an export's archive (in memory) and return its bytes.
pub async fn build(db: &Db, media: &Media, e: &DataExport) -> Result<Vec<u8>> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .unix_permissions(0o644);
    let zerr = |e: zip::result::ZipError| Error::Internal(format!("zip: {e}"));
    let ioerr = |e: std::io::Error| Error::Internal(format!("zip: {e}"));
    let mut manifest = serde_json::Map::new();
    manifest.insert("format".into(), "planio-export".into());
    manifest.insert("version".into(), 1.into());
    manifest.insert("kind".into(), e.kind.clone().into());
    manifest.insert("exportId".into(), e.id.clone().into());
    manifest.insert("requestedBy".into(), e.requested_by.clone().into());
    manifest.insert("createdAt".into(), Utc::now().to_rfc3339().into());
    let mut files: Vec<String> = vec![];

    let (cte, sections, a): (&str, Vec<(String, String)>, String) =
        match (&*e.kind, &e.workspace_id) {
            ("workspace", Some(ws)) => {
                let mut s: Vec<(String, String)> = WORKSPACE_SECTIONS
                    .iter()
                    .map(|(n, q)| ((*n).to_owned(), (*q).to_owned()))
                    .collect();
                for (n, q) in extensions()
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .iter()
                {
                    s.push((format!("extensions/{n}"), (*q).to_owned()));
                }
                manifest.insert("workspaceId".into(), ws.clone().into());
                manifest.insert(
                    "privacy".into(),
                    "Private projects the requesting admin is not a member of are not included."
                        .into(),
                );
                (WORKSPACE_CTE, s, ws.clone())
            }
            _ => (
                "",
                PERSONAL_SECTIONS
                    .iter()
                    .map(|(n, q)| ((*n).to_owned(), (*q).to_owned()))
                    .collect(),
                e.requested_by.clone(),
            ),
        };
    let total = sections.len() as i32 + 1;
    let mut task_files = Value::Array(vec![]);
    for (i, (name, select)) in sections.iter().enumerate() {
        let data = dump(db, cte, select, &a, &e.requested_by).await?;
        if name == "task_files" {
            task_files = data.clone();
        }
        let path = format!("{name}.json");
        zip.start_file(&path, opts).map_err(zerr)?;
        zip.write_all(&serde_json::to_vec_pretty(&data).unwrap_or_default())
            .map_err(ioerr)?;
        files.push(path);
        set_progress(db, &e.id, (i as i32 + 1) * 80 / total).await?;
    }

    // Attachments stored by Planio (workspace exports).
    let mut attachments = vec![];
    let rows = task_files.as_array().cloned().unwrap_or_default();
    for (i, f) in rows.iter().enumerate() {
        let (Some(id), Some(src)) = (f["id"].as_str(), f["src"].as_str()) else {
            continue;
        };
        let Some(key) = media.key_from_src(src) else {
            continue;
        };
        let name = safe_file_name(f["name"].as_str().unwrap_or("file"));
        let path = format!("attachments/{id}/{name}");
        match media.storage.get_bytes(&key, MAX_ATTACHMENT_BYTES).await {
            Ok(Some(bytes)) => {
                zip.start_file(&path, opts).map_err(zerr)?;
                zip.write_all(&bytes).map_err(ioerr)?;
                attachments.push(serde_json::json!({ "taskFileId": id, "path": path }));
            }
            Ok(None) => {}
            Err(err) => {
                tracing::warn!(error = %err, key, "export: attachment skipped");
                attachments
                    .push(serde_json::json!({ "taskFileId": id, "skipped": err.to_string() }));
            }
        }
        if i % 20 == 0 {
            set_progress(db, &e.id, 80 + (i as i32 * 19 / rows.len().max(1) as i32)).await?;
        }
    }
    manifest.insert("files".into(), files.into());
    manifest.insert("attachments".into(), attachments.into());
    zip.start_file("manifest.json", opts).map_err(zerr)?;
    zip.write_all(&serde_json::to_vec_pretty(&manifest).unwrap_or_default())
        .map_err(ioerr)?;
    Ok(zip.finish().map_err(zerr)?.into_inner())
}

/// Claim and build the oldest queued export. `Ok(false)` when none is queued.
/// Stale `running` exports (a crashed server) are marked failed first.
pub async fn run_next(db: &Db, media: &Media) -> Result<bool> {
    sqlx::query(
        "UPDATE data_exports SET status = 'failed', error = 'interrupted', finished_at = now() WHERE status = 'running' AND started_at < now() - interval '2 hours'",
    )
    .execute(db)
    .await?;
    let claimed: Option<DataExport> = sqlx::query_as(
        r#"UPDATE data_exports SET status = 'running', started_at = now(), progress = 0
           WHERE id = (SELECT id FROM data_exports WHERE status = 'queued'
                       ORDER BY created_at FOR UPDATE SKIP LOCKED LIMIT 1)
           RETURNING *"#,
    )
    .fetch_optional(db)
    .await?;
    let Some(e) = claimed else {
        return Ok(false);
    };
    match build(db, media, &e).await {
        Ok(bytes) => {
            let key = format!("{}.zip", e.id);
            let size = bytes.len() as i64;
            media
                .storage
                .put(&key, bytes.into(), "application/zip")
                .await?;
            sqlx::query(
                r#"UPDATE data_exports SET status = 'done', progress = 100, storage_key = $2, size_bytes = $3,
                     finished_at = now(), expires_at = $4 WHERE id = $1"#,
            )
            .bind(&e.id)
            .bind(&key)
            .bind(size)
            .bind(Utc::now() + Duration::days(EXPORT_TTL_DAYS))
            .execute(db)
            .await?;
        }
        Err(err) => {
            tracing::error!(error = %err, export = %e.id, "export failed");
            sqlx::query(
                "UPDATE data_exports SET status = 'failed', error = $2, finished_at = now() WHERE id = $1",
            )
            .bind(&e.id)
            .bind(err.to_string())
            .execute(db)
            .await?;
        }
    }
    Ok(true)
}

/// Build every queued export (the server's job loop and tests).
pub async fn run_pending(db: &Db, media: &Media) -> Result<usize> {
    let mut n = 0;
    while run_next(db, media).await? {
        n += 1;
    }
    Ok(n)
}

/// Delete expired archives.
pub async fn purge_expired(db: &Db, media: &Media) -> Result<u64> {
    let rows: Vec<(String, Option<String>)> = sqlx::query_as(
        "SELECT id, storage_key FROM data_exports WHERE status = 'done' AND expires_at < now()",
    )
    .fetch_all(db)
    .await?;
    for (id, key) in &rows {
        if let Some(key) = key {
            media.storage.delete(key).await?;
        }
        sqlx::query("UPDATE data_exports SET status = 'expired', storage_key = NULL WHERE id = $1")
            .bind(id)
            .execute(db)
            .await?;
    }
    Ok(rows.len() as u64)
}
