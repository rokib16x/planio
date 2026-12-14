//! Docs: rich-text pages of a project (the project's "Docs" tab) or of the
//! workspace (`/docs`), stored as ProseMirror JSON like task descriptions,
//! nested in a page tree (`parent_id`, manual `position`).
//!
//! - **Access**: project docs follow the project (`planio_project_visible`:
//!   private projects' docs are hidden from non-members, trashed projects'
//!   docs from everyone); workspace docs are visible to the workspace's
//!   members. Guests read; Members and up create, edit, move and delete
//!   (project docs also need the project not to be archived).
//! - **Versions**: every save bumps `version`. Before a save replaces the
//!   content, it is kept in `doc_versions` when the previous editor was
//!   someone else or the last snapshot is older than [`SNAPSHOT_EVERY`]
//!   (plus on demand, [`save_version`]). [`restore`] snapshots the current
//!   content and brings back an old one as a new version.
//! - **Concurrent edits**: last writer wins, with a warning: a save that
//!   passes `base_version` older than the current version is refused with
//!   `Conflict` (the client offers to reload or overwrite with `force`).
//! - Inline images are workspace message images (members only), kept by the
//!   media sweep while a doc or doc version refers to them.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::clip;
use crate::{
    Error, Result,
    db::Db,
    id::new_id,
    repo::{
        collab::roles::{Role, require_role},
        planning::{ensure_project_visible, ensure_project_writable},
        tasks::default_description,
    },
};

/// Snapshot the content at most this often for one editor.
pub const SNAPSHOT_EVERY: chrono::TimeDelta = chrono::TimeDelta::minutes(10);
/// Versions kept per doc.
pub const MAX_VERSIONS: i64 = 100;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Doc {
    pub id: String,
    pub workspace_id: String,
    pub project_id: Option<String>,
    pub parent_id: Option<String>,
    pub title: String,
    pub body: Value,
    pub position: f64,
    pub version: i32,
    pub created_by: Option<String>,
    pub updated_by: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct DocVersion {
    pub id: String,
    pub doc_id: String,
    pub version: i32,
    pub title: String,
    pub body: Value,
    pub created_by: Option<String>,
    pub created_at: DateTime<Utc>,
}

async fn load(db: &Db, id: &str) -> Result<Doc> {
    sqlx::query_as("SELECT * FROM docs WHERE id = $1")
        .bind(id)
        .fetch_optional(db)
        .await?
        .ok_or_else(|| Error::NotFound(format!("doc {id}")))
}

/// May the viewer read docs of this container? (`NotFound` if not.)
async fn can_read(db: &Db, viewer: &str, ws: &str, project_id: Option<&str>) -> Result<Role> {
    let role = require_role(db, viewer, ws, Role::Guest)
        .await
        .map_err(|_| Error::NotFound("docs".into()))?;
    if let Some(p) = project_id {
        let in_ws: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM projects WHERE id = $1 AND workspace_id = $2)",
        )
        .bind(p)
        .bind(ws)
        .fetch_one(db)
        .await?;
        if !in_ws {
            return Err(Error::NotFound(format!("projects {p}")));
        }
        ensure_project_visible(db, viewer, p).await?;
    }
    Ok(role)
}

async fn can_write(db: &Db, viewer: &str, ws: &str, project_id: Option<&str>) -> Result<()> {
    let role = can_read(db, viewer, ws, project_id).await?;
    if role < Role::Member {
        return Err(Error::Forbidden);
    }
    if let Some(p) = project_id {
        ensure_project_writable(db, viewer, p).await?;
    }
    Ok(())
}

/// A doc the viewer may read.
pub async fn get(db: &Db, viewer: &str, id: &str) -> Result<Doc> {
    let d = load(db, id).await?;
    can_read(db, viewer, &d.workspace_id, d.project_id.as_deref())
        .await
        .map_err(|_| Error::NotFound(format!("doc {id}")))?;
    Ok(d)
}

/// Docs of a project (`project_id`) or the workspace's own docs, in tree
/// order (parents before children, by position).
pub async fn list(
    db: &Db,
    viewer: &str,
    workspace_id: &str,
    project_id: Option<&str>,
) -> Result<Vec<Doc>> {
    can_read(db, viewer, workspace_id, project_id).await?;
    let rows: Vec<Doc> = sqlx::query_as(
        r#"SELECT * FROM docs WHERE workspace_id = $1 AND project_id IS NOT DISTINCT FROM $2
           ORDER BY position, created_at, id"#,
    )
    .bind(workspace_id)
    .bind(project_id)
    .fetch_all(db)
    .await?;
    Ok(tree_order(rows))
}

/// Parents before their children (depth-first, by position).
pub fn tree_order(rows: Vec<Doc>) -> Vec<Doc> {
    fn walk(parent: Option<&str>, rows: &[Doc], out: &mut Vec<Doc>, depth: usize) {
        if depth > 32 {
            return;
        }
        for d in rows.iter().filter(|d| d.parent_id.as_deref() == parent) {
            out.push(d.clone());
            walk(Some(&d.id), rows, out, depth + 1);
        }
    }
    let mut out = Vec::with_capacity(rows.len());
    walk(None, &rows, &mut out, 0);
    // Orphans (parent in another container) last.
    for d in &rows {
        if !out.iter().any(|o| o.id == d.id) {
            out.push(d.clone());
        }
    }
    out
}

/// The workspace's docs that the viewer may see, newest edits first (all
/// containers; for the palette and MCP).
pub async fn recent(db: &Db, viewer: &str, workspace_id: &str, limit: i64) -> Result<Vec<Doc>> {
    can_read(db, viewer, workspace_id, None).await?;
    Ok(sqlx::query_as(
        r#"SELECT * FROM docs WHERE workspace_id = $1
             AND (project_id IS NULL OR planio_project_visible(project_id, $2))
           ORDER BY updated_at DESC, id LIMIT $3"#,
    )
    .bind(workspace_id)
    .bind(viewer)
    .bind(limit.clamp(1, 200))
    .fetch_all(db)
    .await?)
}

fn check_body(body: &Value) -> Result<()> {
    if body.get("type").and_then(Value::as_str) != Some("doc") {
        return Err(Error::Invalid("the body must be a ProseMirror doc".into()));
    }
    if serde_json::to_vec(body).map(|b| b.len()).unwrap_or(0) > 2 * 1024 * 1024 {
        return Err(Error::Invalid("the doc is too large".into()));
    }
    Ok(())
}

async fn check_parent(
    db: &Db,
    d_ws: &str,
    d_project: Option<&str>,
    parent: &str,
    me: Option<&str>,
) -> Result<()> {
    let p = load(db, parent).await?;
    if p.workspace_id != d_ws || p.project_id.as_deref() != d_project {
        return Err(Error::Invalid("the parent page is elsewhere".into()));
    }
    // No cycles: walk up from the parent.
    if let Some(me) = me {
        let mut cur = Some(p);
        let mut hops = 0;
        while let Some(c) = cur {
            if c.id == me {
                return Err(Error::Invalid("a page can't be moved under itself".into()));
            }
            hops += 1;
            if hops > 64 {
                break;
            }
            cur = match c.parent_id {
                Some(pid) => Some(load(db, &pid).await?),
                None => None,
            };
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct NewDoc {
    pub workspace_id: String,
    pub project_id: Option<String>,
    pub parent_id: Option<String>,
    pub title: String,
    pub body: Option<Value>,
}

/// `createDoc` (appended to its siblings).
pub async fn create(db: &Db, viewer: &str, input: NewDoc) -> Result<Doc> {
    let project = input.project_id.as_deref().filter(|p| !p.is_empty());
    can_write(db, viewer, &input.workspace_id, project).await?;
    let parent = input.parent_id.as_deref().filter(|p| !p.is_empty());
    if let Some(p) = parent {
        check_parent(db, &input.workspace_id, project, p, None).await?;
    }
    let body = input.body.unwrap_or_else(default_description);
    check_body(&body)?;
    Ok(sqlx::query_as(
        r#"INSERT INTO docs (id, workspace_id, project_id, parent_id, title, body, position, created_by, updated_by)
           VALUES ($1, $2, $3, $4, $5, $6,
                   COALESCE((SELECT max(position) FROM docs WHERE workspace_id = $2
                               AND project_id IS NOT DISTINCT FROM $3
                               AND parent_id IS NOT DISTINCT FROM $4), 0) + 1,
                   $7, $7)
           RETURNING *"#,
    )
    .bind(new_id("0IO"))
    .bind(&input.workspace_id)
    .bind(project)
    .bind(parent)
    .bind(clip(&input.title, 255))
    .bind(body)
    .bind(viewer)
    .fetch_one(db)
    .await?)
}

async fn snapshot(conn: &mut sqlx::PgConnection, d: &Doc) -> Result<()> {
    sqlx::query(
        r#"INSERT INTO doc_versions (id, doc_id, version, title, body, created_by, created_at)
           VALUES ($1, $2, $3, $4, $5, $6, $7)"#,
    )
    .bind(new_id("0IV"))
    .bind(&d.id)
    .bind(d.version)
    .bind(&d.title)
    .bind(&d.body)
    .bind(&d.updated_by)
    .bind(d.updated_at)
    .execute(&mut *conn)
    .await?;
    sqlx::query(
        r#"DELETE FROM doc_versions WHERE id IN (
             SELECT id FROM doc_versions WHERE doc_id = $1 ORDER BY created_at DESC, id DESC OFFSET $2)"#,
    )
    .bind(&d.id)
    .bind(MAX_VERSIONS)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DocPatch {
    pub title: Option<String>,
    pub body: Option<Value>,
    /// The version the client edited; older than the current one → `Conflict`.
    pub base_version: Option<i32>,
    /// Save anyway (overwrite someone else's newer version).
    pub force: bool,
}

/// `updateDoc` (see the module docs for versions and conflicts).
pub async fn update(db: &Db, viewer: &str, id: &str, patch: DocPatch) -> Result<Doc> {
    let d = get(db, viewer, id).await?;
    can_write(db, viewer, &d.workspace_id, d.project_id.as_deref()).await?;
    if let Some(b) = &patch.body {
        check_body(b)?;
    }
    let mut tx = db.begin().await?;
    let cur: Doc = sqlx::query_as("SELECT * FROM docs WHERE id = $1 FOR UPDATE")
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
    if let Some(base) = patch.base_version
        && base < cur.version
        && !patch.force
    {
        let who: String = sqlx::query_scalar("SELECT name FROM teammates WHERE id = $1")
            .bind(&cur.updated_by)
            .fetch_optional(&mut *tx)
            .await?
            .unwrap_or_else(|| "someone".into());
        return Err(Error::Conflict(format!(
            "{who} saved a newer version of this doc (version {})",
            cur.version
        )));
    }
    let last_snapshot: Option<DateTime<Utc>> =
        sqlx::query_scalar("SELECT max(created_at) FROM doc_versions WHERE doc_id = $1")
            .bind(id)
            .fetch_one(&mut *tx)
            .await?;
    let other_editor = cur.updated_by.as_deref() != Some(viewer);
    let due = last_snapshot.is_none_or(|t| Utc::now() - t > SNAPSHOT_EVERY);
    let content_changes = patch.body.as_ref().is_some_and(|b| *b != cur.body)
        || patch
            .title
            .as_ref()
            .is_some_and(|t| clip(t, 255) != cur.title);
    if content_changes && (other_editor || due) {
        snapshot(&mut tx, &cur).await?;
    }
    let row: Doc = sqlx::query_as(
        r#"UPDATE docs SET title = COALESCE($2, title), body = COALESCE($3, body),
             version = version + 1, updated_by = $4, updated_at = now()
           WHERE id = $1 RETURNING *"#,
    )
    .bind(id)
    .bind(patch.title.as_deref().map(|t| clip(t, 255)))
    .bind(patch.body)
    .bind(viewer)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(row)
}

/// `moveDoc`: a new parent (`None` = top level) and/or place after a sibling.
pub async fn move_doc(
    db: &Db,
    viewer: &str,
    id: &str,
    parent_id: Option<&str>,
    after_id: Option<&str>,
) -> Result<Doc> {
    let d = get(db, viewer, id).await?;
    can_write(db, viewer, &d.workspace_id, d.project_id.as_deref()).await?;
    let parent = parent_id.filter(|p| !p.is_empty());
    if let Some(p) = parent {
        check_parent(db, &d.workspace_id, d.project_id.as_deref(), p, Some(id)).await?;
    }
    // Position: between `after` and its next sibling, or first.
    let siblings: Vec<(String, f64)> = sqlx::query_as(
        r#"SELECT id, position FROM docs WHERE workspace_id = $1 AND project_id IS NOT DISTINCT FROM $2
             AND parent_id IS NOT DISTINCT FROM $3 AND id <> $4 ORDER BY position, created_at, id"#,
    )
    .bind(&d.workspace_id)
    .bind(&d.project_id)
    .bind(parent)
    .bind(id)
    .fetch_all(db)
    .await?;
    let position = match after_id.and_then(|a| siblings.iter().position(|(sid, _)| sid == a)) {
        Some(i) => match siblings.get(i + 1) {
            Some((_, next)) => (siblings[i].1 + next) / 2.0,
            None => siblings[i].1 + 1.0,
        },
        None => siblings.first().map(|(_, p)| p - 1.0).unwrap_or(1.0),
    };
    Ok(sqlx::query_as(
        "UPDATE docs SET parent_id = $2, position = $3, updated_at = now() WHERE id = $1 RETURNING *",
    )
    .bind(id)
    .bind(parent)
    .bind(position)
    .fetch_one(db)
    .await?)
}

/// `deleteDoc` (with its sub-pages). Returns the deleted ids.
pub async fn delete(db: &Db, viewer: &str, id: &str) -> Result<(Doc, Vec<String>)> {
    let d = get(db, viewer, id).await?;
    can_write(db, viewer, &d.workspace_id, d.project_id.as_deref()).await?;
    let ids: Vec<String> = sqlx::query_scalar(
        r#"WITH RECURSIVE t AS (SELECT id FROM docs WHERE id = $1
             UNION SELECT c.id FROM docs c JOIN t ON c.parent_id = t.id)
           SELECT id FROM t"#,
    )
    .bind(id)
    .fetch_all(db)
    .await?;
    sqlx::query("DELETE FROM docs WHERE id = $1")
        .bind(id)
        .execute(db)
        .await?;
    Ok((d, ids))
}

/// The doc's saved versions, newest first.
pub async fn versions(db: &Db, viewer: &str, id: &str) -> Result<Vec<DocVersion>> {
    get(db, viewer, id).await?;
    Ok(sqlx::query_as(
        "SELECT * FROM doc_versions WHERE doc_id = $1 ORDER BY created_at DESC, id DESC",
    )
    .bind(id)
    .fetch_all(db)
    .await?)
}

/// `saveDocVersion`: keep the current content as a version now.
pub async fn save_version(db: &Db, viewer: &str, id: &str) -> Result<DocVersion> {
    let d = get(db, viewer, id).await?;
    can_write(db, viewer, &d.workspace_id, d.project_id.as_deref()).await?;
    let mut conn = db.acquire().await?;
    snapshot(&mut conn, &d).await?;
    Ok(sqlx::query_as(
        "SELECT * FROM doc_versions WHERE doc_id = $1 ORDER BY created_at DESC, id DESC LIMIT 1",
    )
    .bind(id)
    .fetch_one(&mut *conn)
    .await?)
}

/// `restoreDocVersion`: keep the current content as a version, then bring
/// back the old title and body as a new version.
pub async fn restore(db: &Db, viewer: &str, id: &str, version_id: &str) -> Result<Doc> {
    let d = get(db, viewer, id).await?;
    can_write(db, viewer, &d.workspace_id, d.project_id.as_deref()).await?;
    let v: DocVersion = sqlx::query_as("SELECT * FROM doc_versions WHERE id = $1 AND doc_id = $2")
        .bind(version_id)
        .bind(id)
        .fetch_optional(db)
        .await?
        .ok_or_else(|| Error::NotFound(format!("doc version {version_id}")))?;
    let mut tx = db.begin().await?;
    let cur: Doc = sqlx::query_as("SELECT * FROM docs WHERE id = $1 FOR UPDATE")
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
    snapshot(&mut tx, &cur).await?;
    let row: Doc = sqlx::query_as(
        r#"UPDATE docs SET title = $2, body = $3, version = version + 1, updated_by = $4, updated_at = now()
           WHERE id = $1 RETURNING *"#,
    )
    .bind(id)
    .bind(&v.title)
    .bind(&v.body)
    .bind(viewer)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(row)
}
