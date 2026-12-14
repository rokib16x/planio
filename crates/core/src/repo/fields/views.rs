//! Saved views of projects and My Tasks.
//!
//! A project view is personal (only its owner sees it) or shared with the
//! project (everyone who can see the project sees it; anyone who can change
//! the project may edit it). My Tasks views are always personal.
//!
//! Default view: a shared project view marked default is applied when the
//! project opens on its view type; making it the default also sets the
//! project's `default_view` (the tab `/projects/:id` opens on, the "Save
//! layout as default" mechanism), so the two stay in step. A teammate's My
//! Tasks default is applied when My Tasks opens.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{VIEW_PREFIX, project_workspace, values::check_filters};
use crate::{
    Error, Result,
    db::Db,
    id::new_id,
    models::fields::{VIEW_KINDS, ViewConfig},
    repo::{
        planning::{project_access, project_write_access},
        util::ensure_member,
    },
};

/// Row of `saved_views`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct SavedView {
    pub id: String,
    pub workspace_id: String,
    pub project_id: Option<String>,
    pub teammate_id: String,
    pub name: String,
    pub view_kind: String,
    pub shared: bool,
    pub is_default: bool,
    pub config: Value,
    pub position: f64,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl SavedView {
    pub fn config(&self) -> ViewConfig {
        serde_json::from_value(self.config.clone()).unwrap_or_default()
    }
}

/// Where views live.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ViewScope {
    Project(String),
    MyTasks { workspace_id: String },
}

/// Views of a scope the viewer may see: shared ones, then their own, by position.
pub async fn list_views(db: &Db, viewer: &str, scope: &ViewScope) -> Result<Vec<SavedView>> {
    Ok(match scope {
        ViewScope::Project(p) => {
            project_access(db, viewer, p).await?;
            sqlx::query_as(
                r#"SELECT * FROM saved_views WHERE project_id = $1 AND (shared OR teammate_id = $2)
                   ORDER BY NOT shared, position, created_at, id"#,
            )
            .bind(p)
            .bind(viewer)
            .fetch_all(db)
            .await?
        }
        ViewScope::MyTasks { workspace_id } => {
            ensure_member(db, viewer, workspace_id).await?;
            sqlx::query_as(
                r#"SELECT * FROM saved_views WHERE workspace_id = $1 AND project_id IS NULL AND teammate_id = $2
                   ORDER BY position, created_at, id"#,
            )
            .bind(workspace_id)
            .bind(viewer)
            .fetch_all(db)
            .await?
        }
    })
}

/// A view the viewer may see (`NotFound` otherwise).
pub async fn visible_view(db: &Db, viewer: &str, id: &str) -> Result<SavedView> {
    let v: SavedView = sqlx::query_as("SELECT * FROM saved_views WHERE id = $1")
        .bind(id)
        .fetch_optional(db)
        .await?
        .ok_or_else(|| Error::NotFound(format!("saved_views {id}")))?;
    let not_found = || Error::NotFound(format!("saved_views {id}"));
    if !v.shared && v.teammate_id != viewer {
        return Err(not_found());
    }
    match &v.project_id {
        Some(p) => project_access(db, viewer, p)
            .await
            .map_err(|_| not_found())?,
        None => ensure_member(db, viewer, &v.workspace_id)
            .await
            .map(|_| String::new())
            .map_err(|_| not_found())?,
    };
    Ok(v)
}

/// The viewer may change the view: their own, or a shared view of a project
/// they may change.
async fn editable_view(db: &Db, viewer: &str, id: &str) -> Result<SavedView> {
    let v = visible_view(db, viewer, id).await?;
    if v.teammate_id != viewer {
        let Some(p) = &v.project_id else {
            return Err(Error::Forbidden);
        };
        project_write_access(db, viewer, p).await?;
    }
    Ok(v)
}

fn check_name(name: &str) -> Result<String> {
    let n = name.trim();
    if n.is_empty() || n.chars().count() > 255 {
        return Err(Error::Invalid(
            "a view needs a name (≤ 255 characters)".into(),
        ));
    }
    Ok(n.to_owned())
}

fn check_kind(kind: &str) -> Result<()> {
    if VIEW_KINDS.contains(&kind) {
        Ok(())
    } else {
        Err(Error::Invalid(format!(
            "unknown view type {kind:?} (one of {})",
            VIEW_KINDS.join(", ")
        )))
    }
}

async fn check_config(db: &Db, viewer: &str, config: &ViewConfig) -> Result<Value> {
    config.check().map_err(Error::Invalid)?;
    check_filters(db, viewer, &config.filters).await?;
    serde_json::to_value(config).map_err(|e| Error::Internal(e.to_string()))
}

/// `createSavedView`.
pub async fn create_view(
    db: &Db,
    viewer: &str,
    scope: &ViewScope,
    name: &str,
    kind: &str,
    shared: bool,
    config: &ViewConfig,
) -> Result<SavedView> {
    let name = check_name(name)?;
    check_kind(kind)?;
    let (ws, project) = match scope {
        ViewScope::Project(p) => {
            let ws = if shared {
                project_write_access(db, viewer, p).await?
            } else {
                project_access(db, viewer, p).await?
            };
            (ws, Some(p.clone()))
        }
        ViewScope::MyTasks { workspace_id } => {
            if shared {
                return Err(Error::Invalid("My Tasks views are personal".into()));
            }
            ensure_member(db, viewer, workspace_id).await?;
            (workspace_id.clone(), None)
        }
    };
    let config = check_config(db, viewer, config).await?;
    let count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM saved_views WHERE workspace_id = $1 AND project_id IS NOT DISTINCT FROM $2",
    )
    .bind(&ws)
    .bind(&project)
    .fetch_one(db)
    .await?;
    if count >= 200 {
        return Err(Error::Invalid("too many saved views here".into()));
    }
    Ok(sqlx::query_as(
        r#"INSERT INTO saved_views (id, workspace_id, project_id, teammate_id, name, view_kind, shared, config, position)
           VALUES ($1, $2, $3, $4, $5, $6, $7, $8,
                   COALESCE((SELECT max(position) FROM saved_views WHERE workspace_id = $2
                             AND project_id IS NOT DISTINCT FROM $3), 0) + 1)
           RETURNING *"#,
    )
    .bind(new_id(VIEW_PREFIX))
    .bind(&ws)
    .bind(&project)
    .bind(viewer)
    .bind(&name)
    .bind(kind)
    .bind(shared)
    .bind(config)
    .fetch_one(db)
    .await?)
}

/// `updateSavedView` (`None`: keep).
#[derive(Debug, Clone, Default)]
pub struct ViewPatch {
    pub name: Option<String>,
    pub view_kind: Option<String>,
    pub shared: Option<bool>,
    pub config: Option<ViewConfig>,
}

pub async fn update_view(db: &Db, viewer: &str, id: &str, p: ViewPatch) -> Result<SavedView> {
    let v = editable_view(db, viewer, id).await?;
    let name = match &p.name {
        Some(n) => check_name(n)?,
        None => v.name.clone(),
    };
    let kind = p.view_kind.clone().unwrap_or(v.view_kind.clone());
    check_kind(&kind)?;
    let shared = p.shared.unwrap_or(v.shared);
    if shared != v.shared {
        // Only the owner shares or unshares, with write access to the project.
        let Some(project) = &v.project_id else {
            return Err(Error::Invalid("My Tasks views are personal".into()));
        };
        if v.teammate_id != viewer {
            return Err(Error::Forbidden);
        }
        project_write_access(db, viewer, project).await?;
    }
    let config = match &p.config {
        Some(c) => check_config(db, viewer, c).await?,
        None => v.config.clone(),
    };
    Ok(sqlx::query_as(
        r#"UPDATE saved_views SET name = $2, view_kind = $3, shared = $4, config = $5,
             is_default = is_default AND ($4 OR project_id IS NULL), updated_at = now()
           WHERE id = $1 RETURNING *"#,
    )
    .bind(id)
    .bind(&name)
    .bind(&kind)
    .bind(shared)
    .bind(config)
    .fetch_one(db)
    .await?)
}

/// `deleteSavedView`.
pub async fn delete_view(db: &Db, viewer: &str, id: &str) -> Result<SavedView> {
    let v = editable_view(db, viewer, id).await?;
    sqlx::query("DELETE FROM saved_views WHERE id = $1")
        .bind(id)
        .execute(db)
        .await?;
    Ok(v)
}

/// `setSavedViewDefault`: make the view the default (`on`) or clear it. A
/// project default must be shared; it also becomes the project's default tab.
pub async fn set_default(db: &Db, viewer: &str, id: &str, on: bool) -> Result<SavedView> {
    let v = editable_view(db, viewer, id).await?;
    let mut tx = db.begin().await?;
    match &v.project_id {
        Some(p) => {
            if on && !v.shared {
                return Err(Error::Invalid(
                    "share the view with the project to make it the default".into(),
                ));
            }
            project_write_access(db, viewer, p).await?;
            sqlx::query(
                "UPDATE saved_views SET is_default = false WHERE project_id = $1 AND is_default",
            )
            .bind(p)
            .execute(&mut *tx)
            .await?;
            if on {
                sqlx::query(
                    "UPDATE projects SET default_view = $2, updated_at = now() WHERE id = $1",
                )
                .bind(p)
                .bind(&v.view_kind)
                .execute(&mut *tx)
                .await?;
            }
        }
        None => {
            sqlx::query(
                r#"UPDATE saved_views SET is_default = false
                   WHERE workspace_id = $1 AND teammate_id = $2 AND project_id IS NULL AND is_default"#,
            )
            .bind(&v.workspace_id)
            .bind(viewer)
            .execute(&mut *tx)
            .await?;
        }
    }
    let v: SavedView = sqlx::query_as(
        "UPDATE saved_views SET is_default = $2, updated_at = now() WHERE id = $1 RETURNING *",
    )
    .bind(id)
    .bind(on)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(v)
}

/// The default view of a scope for the viewer, if any (a project default is
/// only effective while the project still opens on its view type).
pub async fn default_view(db: &Db, viewer: &str, scope: &ViewScope) -> Result<Option<SavedView>> {
    let views = list_views(db, viewer, scope).await?;
    let Some(v) = views.into_iter().find(|v| v.is_default) else {
        return Ok(None);
    };
    if let Some(p) = &v.project_id {
        let dv: Option<String> =
            sqlx::query_scalar("SELECT default_view FROM projects WHERE id = $1")
                .bind(p)
                .fetch_one(db)
                .await?;
        if dv.as_deref() != Some(v.view_kind.as_str()) {
            return Ok(None);
        }
    }
    Ok(Some(v))
}

/// The workspace of a view scope (for broadcasting).
pub async fn scope_workspace(db: &Db, scope: &ViewScope) -> Result<String> {
    match scope {
        ViewScope::Project(p) => project_workspace(db, p).await,
        ViewScope::MyTasks { workspace_id } => Ok(workspace_id.clone()),
    }
}
