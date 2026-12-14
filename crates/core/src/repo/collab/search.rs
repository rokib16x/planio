//! Advanced task search (`/search`), saved searches and the workspace
//! calendar. Every query only returns tasks the viewer can see
//! ([`super::VISIBLE_TASKS`]).

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::{Postgres, QueryBuilder};

use super::{
    prefix,
    roles::{Role, require_role},
};
use crate::{Error, Result, db::Db, models};

/// Search filters (all optional; lists match any of their values). Also the
/// JSON stored in `saved_searches.filters`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TaskSearch {
    /// Matches the name or the description text (case-insensitive).
    pub text: Option<String>,
    pub assignee_ids: Vec<String>,
    /// Only tasks without an assignee.
    pub unassigned: bool,
    pub project_ids: Vec<String>,
    /// Project sections (`project_task_sections.id`).
    pub section_ids: Vec<String>,
    pub tag_ids: Vec<String>,
    pub due_from: Option<DateTime<Utc>>,
    pub due_to: Option<DateTime<Utc>>,
    /// `None`: any.
    pub completed: Option<bool>,
    pub created_by_ids: Vec<String>,
    /// `LOW`, `MEDIUM`, `HIGH`.
    pub priorities: Vec<String>,
    /// `DUE_DATE` (default), `CREATED_AT`, `UPDATED_AT`, `NAME`.
    pub sort: Option<String>,
    /// Custom field filters (all must match).
    pub field_filters: Vec<crate::models::fields::FieldFilter>,
}

/// At most this many results.
pub const MAX_RESULTS: i64 = 200;

fn push_any(qb: &mut QueryBuilder<Postgres>, sql: &str, values: &[String]) {
    if !values.is_empty() {
        qb.push(" AND ").push(sql).push(" = ANY(");
        qb.push_bind(values.to_vec());
        qb.push(")");
    }
}

/// Run a search in a workspace (members only), up to `limit` (≤ [`MAX_RESULTS`]) tasks.
pub async fn search_tasks(
    db: &Db,
    viewer: &str,
    workspace_id: &str,
    f: &TaskSearch,
    limit: i64,
) -> Result<Vec<models::Task>> {
    require_role(db, viewer, workspace_id, Role::Guest).await?;
    for p in &f.priorities {
        if !["LOW", "MEDIUM", "HIGH"].contains(&p.as_str()) {
            return Err(Error::Invalid(format!("unknown priority {p:?}")));
        }
    }
    if f.field_filters.len() > crate::models::fields::MAX_VIEW_FILTERS {
        return Err(Error::Invalid("too many custom field filters".into()));
    }
    crate::repo::fields::values::check_filters(db, viewer, &f.field_filters).await?;
    // Tasks of the workspace's projects, or in the viewer's My Tasks there.
    // (Semi-joins, so a selective text filter can drive the plan through the
    // trigram indexes of migration 0012.)
    let mut qb: QueryBuilder<Postgres> = QueryBuilder::new(
        "SELECT t.* FROM tasks t WHERE (EXISTS (SELECT 1 FROM project_tasks pt JOIN projects p ON p.id = pt.project_id WHERE pt.task_id = t.id AND p.workspace_id = ",
    );
    qb.push_bind(workspace_id.to_owned());
    qb.push(") OR EXISTS (SELECT 1 FROM teammate_tasks tt WHERE tt.task_id = t.id AND tt.workspace_id = ");
    qb.push_bind(workspace_id.to_owned());
    qb.push(" AND tt.teammate_id = ");
    qb.push_bind(viewer.to_owned());
    qb.push(")) AND planio_task_visible(t.id, ");
    qb.push_bind(viewer.to_owned());
    qb.push(")");
    if let Some(text) = f.text.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
        let like = format!(
            "%{}%",
            text.replace('\\', "\\\\")
                .replace('%', "\\%")
                .replace('_', "\\_")
        );
        qb.push(" AND (t.name ILIKE ");
        qb.push_bind(like.clone());
        qb.push(" OR t.description::text ILIKE ");
        qb.push_bind(like);
        qb.push(")");
    }
    if f.unassigned {
        qb.push(" AND t.assignee_id IS NULL");
    } else {
        push_any(&mut qb, "t.assignee_id", &f.assignee_ids);
    }
    push_any(&mut qb, "t.created_by", &f.created_by_ids);
    if !f.project_ids.is_empty() {
        qb.push(" AND EXISTS (SELECT 1 FROM project_tasks x WHERE x.task_id = t.id AND x.project_id = ANY(");
        qb.push_bind(f.project_ids.clone());
        qb.push("))");
    }
    if !f.section_ids.is_empty() {
        qb.push(" AND EXISTS (SELECT 1 FROM project_tasks x WHERE x.task_id = t.id AND x.project_task_section_id = ANY(");
        qb.push_bind(f.section_ids.clone());
        qb.push("))");
    }
    if !f.tag_ids.is_empty() {
        qb.push(
            " AND EXISTS (SELECT 1 FROM task_tags x WHERE x.task_id = t.id AND x.tag_id = ANY(",
        );
        qb.push_bind(f.tag_ids.clone());
        qb.push("))");
    }
    if !f.priorities.is_empty() {
        qb.push(" AND EXISTS (SELECT 1 FROM task_priorities x WHERE x.id = t.task_priority_id AND x.priority_type = ANY(");
        qb.push_bind(f.priorities.clone());
        qb.push("))");
    }
    if let Some(from) = f.due_from {
        qb.push(" AND t.due_date >= ");
        qb.push_bind(from);
    }
    if let Some(to) = f.due_to {
        qb.push(" AND t.due_date <= ");
        qb.push_bind(to);
    }
    if let Some(c) = f.completed {
        qb.push(" AND t.completed = ");
        qb.push_bind(c);
    }
    crate::repo::fields::values::push_filters(&mut qb, "t.id", &f.field_filters);
    qb.push(match f.sort.as_deref() {
        Some("CREATED_AT") => " ORDER BY t.created_at DESC, t.id",
        Some("UPDATED_AT") => " ORDER BY t.updated_at DESC, t.id",
        Some("NAME") => " ORDER BY lower(t.name), t.id",
        _ => " ORDER BY t.due_date ASC NULLS LAST, t.created_at, t.id",
    });
    qb.push(" LIMIT ");
    qb.push_bind(limit.clamp(1, MAX_RESULTS));
    Ok(qb.build_query_as::<models::Task>().fetch_all(db).await?)
}

/// Tasks due in `[from, to]` that the viewer can see in the workspace
/// (the workspace Calendar tab).
pub async fn calendar_tasks(
    db: &Db,
    viewer: &str,
    workspace_id: &str,
    from: DateTime<Utc>,
    to: DateTime<Utc>,
) -> Result<Vec<models::Task>> {
    if to < from || (to - from).num_days() > 400 {
        return Err(Error::Invalid("the range must be at most 400 days".into()));
    }
    let f = TaskSearch {
        due_from: Some(from),
        due_to: Some(to),
        ..Default::default()
    };
    search_tasks(db, viewer, workspace_id, &f, MAX_RESULTS).await
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct SavedSearch {
    pub id: String,
    pub workspace_id: String,
    pub teammate_id: String,
    pub name: String,
    pub filters: Value,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

const COLS: &str = "id, workspace_id, teammate_id, name, filters, created_at, updated_at";

fn check_filters(filters: &Value) -> Result<Value> {
    let f: TaskSearch = serde_json::from_value(filters.clone())
        .map_err(|e| Error::Invalid(format!("filters: {e}")))?;
    serde_json::to_value(f).map_err(|e| Error::Internal(e.to_string()))
}

/// The viewer's saved searches in the workspace, by name.
pub async fn saved_searches(db: &Db, viewer: &str, workspace_id: &str) -> Result<Vec<SavedSearch>> {
    require_role(db, viewer, workspace_id, Role::Guest).await?;
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {COLS} FROM saved_searches WHERE workspace_id = $1 AND teammate_id = $2 ORDER BY lower(name), id"
    )))
    .bind(workspace_id)
    .bind(viewer)
    .fetch_all(db)
    .await?)
}

pub async fn create_saved_search(
    db: &Db,
    viewer: &str,
    workspace_id: &str,
    name: &str,
    filters: &Value,
) -> Result<SavedSearch> {
    require_role(db, viewer, workspace_id, Role::Guest).await?;
    let name = super::clean_name(name, "the search name")?;
    let filters = check_filters(filters)?;
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "INSERT INTO saved_searches (id, workspace_id, teammate_id, name, filters) VALUES ($1, $2, $3, $4, $5) RETURNING {COLS}"
    )))
    .bind(super::new_id(prefix::SAVED_SEARCH))
    .bind(workspace_id)
    .bind(viewer)
    .bind(name)
    .bind(filters)
    .fetch_one(db)
    .await?)
}

async fn own(db: &Db, viewer: &str, id: &str) -> Result<SavedSearch> {
    let s: SavedSearch = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {COLS} FROM saved_searches WHERE id = $1"
    )))
    .bind(id)
    .fetch_optional(db)
    .await?
    .ok_or_else(|| Error::NotFound(format!("saved search {id}")))?;
    if s.teammate_id != viewer {
        return Err(Error::Forbidden);
    }
    require_role(db, viewer, &s.workspace_id, Role::Guest).await?;
    Ok(s)
}

pub async fn update_saved_search(
    db: &Db,
    viewer: &str,
    id: &str,
    name: Option<&str>,
    filters: Option<&Value>,
) -> Result<SavedSearch> {
    own(db, viewer, id).await?;
    let name = name
        .map(|n| super::clean_name(n, "the search name"))
        .transpose()?;
    let filters = filters.map(check_filters).transpose()?;
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        r#"UPDATE saved_searches SET name = COALESCE($2, name), filters = COALESCE($3, filters), updated_at = now()
           WHERE id = $1 RETURNING {COLS}"#
    )))
    .bind(id)
    .bind(name)
    .bind(filters)
    .fetch_one(db)
    .await?)
}

pub async fn delete_saved_search(db: &Db, viewer: &str, id: &str) -> Result<SavedSearch> {
    let s = own(db, viewer, id).await?;
    sqlx::query("DELETE FROM saved_searches WHERE id = $1")
        .bind(id)
        .execute(db)
        .await?;
    Ok(s)
}
