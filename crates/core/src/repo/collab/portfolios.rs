//! Portfolios: named groups of the workspace's projects with an owner, a due
//! date and members. A project's status is derived from its tasks (no
//! project status updates exist yet):
//! `COMPLETE` (all tasks done), `OFF_TRACK` (past its due date), `AT_RISK`
//! (overdue tasks), `ON_TRACK`, or `NOT_STARTED` (no tasks). A portfolio's
//! status is its worst project's; progress is completed / total tasks.

use std::collections::HashMap;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use super::{
    prefix,
    roles::{Role, require_role},
};
use crate::{Error, Result, db::Db};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct PortfolioRow {
    pub id: String,
    pub workspace_id: String,
    pub name: String,
    pub description: String,
    pub color: String,
    pub owner_id: Option<String>,
    pub due_date: Option<DateTime<Utc>>,
    pub created_by: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Task counts and derived status of one project.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectSummary {
    pub project_id: String,
    pub name: String,
    pub due_date: Option<DateTime<Utc>>,
    pub owner_id: String,
    pub total_tasks: i64,
    pub completed_tasks: i64,
    pub overdue_tasks: i64,
    pub status: String,
    /// 0–100.
    pub progress: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Portfolio {
    #[serde(flatten)]
    pub row: PortfolioRow,
    pub projects: Vec<ProjectSummary>,
    pub member_ids: Vec<String>,
    pub status: String,
    pub progress: f64,
}

/// Status ranking: higher is worse.
fn severity(status: &str) -> u8 {
    match status {
        "OFF_TRACK" => 4,
        "AT_RISK" => 3,
        "ON_TRACK" => 2,
        "NOT_STARTED" => 1,
        _ => 0, // COMPLETE
    }
}

pub fn derive_status(
    total: i64,
    completed: i64,
    overdue: i64,
    due: Option<DateTime<Utc>>,
    now: DateTime<Utc>,
) -> &'static str {
    if total > 0 && completed == total {
        "COMPLETE"
    } else if due.is_some_and(|d| d < now) {
        "OFF_TRACK"
    } else if overdue > 0 {
        "AT_RISK"
    } else if total == 0 {
        "NOT_STARTED"
    } else {
        "ON_TRACK"
    }
}

fn pct(done: i64, total: i64) -> f64 {
    if total == 0 {
        0.0
    } else {
        (done as f64 * 1000.0 / total as f64).round() / 10.0
    }
}

/// Summaries of the projects (by id) the viewer may see (private projects
/// and the trash, see `planning::privacy`). The status is the project's latest
/// status update when it has one, else derived from its tasks.
pub async fn project_summaries(
    db: &Db,
    viewer: &str,
    project_ids: &[String],
) -> Result<Vec<ProjectSummary>> {
    if project_ids.is_empty() {
        return Ok(Vec::new());
    }
    type Row = (
        String,
        String,
        Option<DateTime<Utc>>,
        String,
        i64,
        i64,
        i64,
        Option<String>,
    );
    let rows: Vec<Row> = sqlx::query_as(
        r#"SELECT p.id, p.name, p.due_date,
                  COALESCE((SELECT pm.teammate_id FROM project_teammates pm
                            WHERE pm.project_id = p.id AND pm.is_owner ORDER BY pm.created_at LIMIT 1), p.created_by),
                  count(t.id), count(t.id) FILTER (WHERE t.completed),
                  count(t.id) FILTER (WHERE NOT t.completed AND t.due_date < now()),
                  (SELECT su.status FROM project_status_updates su WHERE su.project_id = p.id
                    ORDER BY su.created_at DESC, su.id DESC LIMIT 1)
           FROM projects p
           LEFT JOIN project_tasks pt ON pt.project_id = p.id
           LEFT JOIN tasks t ON t.id = pt.task_id AND t.task_parent_id IS NULL
           WHERE p.id = ANY($1) AND planio_project_visible(p.id, $2)
           GROUP BY p.id"#,
    )
    .bind(project_ids)
    .bind(viewer)
    .fetch_all(db)
    .await?;
    let now = Utc::now();
    let mut by_id: HashMap<String, ProjectSummary> = rows
        .into_iter()
        .map(|(id, name, due, owner, total, done, overdue, posted)| {
            let s = ProjectSummary {
                project_id: id.clone(),
                name,
                due_date: due,
                owner_id: owner,
                total_tasks: total,
                completed_tasks: done,
                overdue_tasks: overdue,
                // A posted status update wins; "on hold" counts as on track.
                status: match posted.as_deref() {
                    Some("ON_HOLD") => "ON_TRACK".to_owned(),
                    Some(s) => s.to_owned(),
                    None => derive_status(total, done, overdue, due, now).to_owned(),
                },
                progress: pct(done, total),
            };
            (id, s)
        })
        .collect();
    Ok(project_ids
        .iter()
        .filter_map(|id| by_id.remove(id))
        .collect())
}

const COLS: &str = "id, workspace_id, name, description, color, owner_id, due_date, created_by, created_at, updated_at";

async fn assemble(db: &Db, viewer: &str, rows: Vec<PortfolioRow>) -> Result<Vec<Portfolio>> {
    let ids: Vec<String> = rows.iter().map(|r| r.id.clone()).collect();
    let links: Vec<(String, String)> = sqlx::query_as(
        "SELECT portfolio_id, project_id FROM portfolio_projects WHERE portfolio_id = ANY($1) ORDER BY created_at, project_id",
    )
    .bind(&ids)
    .fetch_all(db)
    .await?;
    let members: Vec<(String, String)> = sqlx::query_as(
        "SELECT portfolio_id, teammate_id FROM portfolio_members WHERE portfolio_id = ANY($1) ORDER BY created_at, teammate_id",
    )
    .bind(&ids)
    .fetch_all(db)
    .await?;
    let mut project_ids: Vec<String> = links.iter().map(|(_, p)| p.clone()).collect();
    project_ids.sort();
    project_ids.dedup();
    let summaries: HashMap<String, ProjectSummary> = project_summaries(db, viewer, &project_ids)
        .await?
        .into_iter()
        .map(|s| (s.project_id.clone(), s))
        .collect();
    Ok(rows
        .into_iter()
        .map(|row| {
            let projects: Vec<ProjectSummary> = links
                .iter()
                .filter(|(pf, _)| *pf == row.id)
                .filter_map(|(_, p)| summaries.get(p).cloned())
                .collect();
            let total: i64 = projects.iter().map(|p| p.total_tasks).sum();
            let done: i64 = projects.iter().map(|p| p.completed_tasks).sum();
            let status = if projects.is_empty() {
                "NOT_STARTED".to_owned()
            } else {
                projects
                    .iter()
                    .map(|p| p.status.as_str())
                    .max_by_key(|s| severity(s))
                    .unwrap_or("NOT_STARTED")
                    .to_owned()
            };
            let member_ids = members
                .iter()
                .filter(|(pf, _)| *pf == row.id)
                .map(|(_, t)| t.clone())
                .collect();
            Portfolio {
                projects,
                member_ids,
                status,
                progress: pct(done, total),
                row,
            }
        })
        .collect())
}

/// The workspace's portfolios, by name (members only).
pub async fn list(db: &Db, viewer: &str, workspace_id: &str) -> Result<Vec<Portfolio>> {
    require_role(db, viewer, workspace_id, Role::Guest).await?;
    let rows: Vec<PortfolioRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {COLS} FROM portfolios WHERE workspace_id = $1 ORDER BY lower(name), id"
    )))
    .bind(workspace_id)
    .fetch_all(db)
    .await?;
    assemble(db, viewer, rows).await
}

async fn row(db: &Db, id: &str) -> Result<PortfolioRow> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {COLS} FROM portfolios WHERE id = $1"
    )))
    .bind(id)
    .fetch_optional(db)
    .await?
    .ok_or_else(|| Error::NotFound(format!("portfolio {id}")))
}

/// One portfolio (members of its workspace).
pub async fn get(db: &Db, viewer: &str, id: &str) -> Result<Portfolio> {
    let r = row(db, id).await?;
    require_role(db, viewer, &r.workspace_id, Role::Guest).await?;
    Ok(assemble(db, viewer, vec![r]).await?.remove(0))
}

/// The portfolio, checked for edit rights: admins, its owner or its creator
/// (members and up).
async fn editable(db: &Db, viewer: &str, id: &str) -> Result<PortfolioRow> {
    let r = row(db, id).await?;
    let role = require_role(db, viewer, &r.workspace_id, Role::Member).await?;
    if role.is_admin() || r.owner_id.as_deref() == Some(viewer) || r.created_by == viewer {
        Ok(r)
    } else {
        Err(Error::Forbidden)
    }
}

async fn ensure_member_of(db: &Db, teammate_id: &str, workspace_id: &str) -> Result<()> {
    super::role_of(db, teammate_id, workspace_id)
        .await?
        .map(|_| ())
        .ok_or_else(|| Error::Invalid("not a member of the workspace".into()))
}

async fn ensure_project_in(db: &Db, project_id: &str, workspace_id: &str) -> Result<()> {
    let ws: Option<String> = sqlx::query_scalar("SELECT workspace_id FROM projects WHERE id = $1")
        .bind(project_id)
        .fetch_optional(db)
        .await?;
    match ws {
        Some(w) if w == workspace_id => Ok(()),
        Some(_) => Err(Error::Invalid("the project is in another workspace".into())),
        None => Err(Error::NotFound(format!("project {project_id}"))),
    }
}

#[derive(Debug, Clone, Default)]
pub struct PortfolioInput {
    pub name: Option<String>,
    pub description: Option<String>,
    pub color: Option<String>,
    /// `Some(None)` clears.
    pub owner_id: Option<Option<String>>,
    pub due_date: Option<Option<DateTime<Utc>>>,
}

/// Create a portfolio (members and up); the creator is its owner and first member.
pub async fn create(
    db: &Db,
    viewer: &str,
    workspace_id: &str,
    input: PortfolioInput,
    project_ids: &[String],
) -> Result<Portfolio> {
    require_role(db, viewer, workspace_id, Role::Member).await?;
    let name = super::clean_name(
        input.name.as_deref().unwrap_or_default(),
        "the portfolio name",
    )?;
    let owner = input
        .owner_id
        .flatten()
        .unwrap_or_else(|| viewer.to_owned());
    ensure_member_of(db, &owner, workspace_id).await?;
    for p in project_ids {
        ensure_project_in(db, p, workspace_id).await?;
        crate::repo::planning::ensure_project_visible(db, viewer, p).await?;
    }
    let id = super::new_id(prefix::PORTFOLIO);
    let mut tx = db.begin().await?;
    sqlx::query(
        r#"INSERT INTO portfolios (id, workspace_id, name, description, color, owner_id, due_date, created_by)
           VALUES ($1, $2, $3, $4, $5, $6, $7, $8)"#,
    )
    .bind(&id)
    .bind(workspace_id)
    .bind(&name)
    .bind(input.description.unwrap_or_default())
    .bind(input.color.filter(|c| !c.is_empty()).unwrap_or_else(|| "teal.400".into()))
    .bind(&owner)
    .bind(input.due_date.flatten())
    .bind(viewer)
    .execute(&mut *tx)
    .await?;
    sqlx::query("INSERT INTO portfolio_members (portfolio_id, teammate_id) VALUES ($1, $2) ON CONFLICT DO NOTHING")
        .bind(&id)
        .bind(viewer)
        .execute(&mut *tx)
        .await?;
    for p in project_ids {
        sqlx::query("INSERT INTO portfolio_projects (portfolio_id, project_id) VALUES ($1, $2) ON CONFLICT DO NOTHING")
            .bind(&id)
            .bind(p)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    get(db, viewer, &id).await
}

pub async fn update(db: &Db, viewer: &str, id: &str, input: PortfolioInput) -> Result<Portfolio> {
    let r = editable(db, viewer, id).await?;
    let name = match &input.name {
        Some(n) => Some(super::clean_name(n, "the portfolio name")?),
        None => None,
    };
    if let Some(Some(owner)) = &input.owner_id {
        ensure_member_of(db, owner, &r.workspace_id).await?;
    }
    sqlx::query(
        r#"UPDATE portfolios SET
             name = COALESCE($2, name),
             description = COALESCE($3, description),
             color = COALESCE($4, color),
             owner_id = CASE WHEN $5 THEN $6 ELSE owner_id END,
             due_date = CASE WHEN $7 THEN $8 ELSE due_date END,
             updated_at = now()
           WHERE id = $1"#,
    )
    .bind(id)
    .bind(name)
    .bind(input.description)
    .bind(input.color.filter(|c| !c.is_empty()))
    .bind(input.owner_id.is_some())
    .bind(input.owner_id.flatten())
    .bind(input.due_date.is_some())
    .bind(input.due_date.flatten())
    .execute(db)
    .await?;
    get(db, viewer, id).await
}

/// Delete a portfolio; returns its workspace id.
pub async fn delete(db: &Db, viewer: &str, id: &str) -> Result<String> {
    let r = editable(db, viewer, id).await?;
    sqlx::query("DELETE FROM portfolios WHERE id = $1")
        .bind(id)
        .execute(db)
        .await?;
    Ok(r.workspace_id)
}

/// Add (`add`) or remove a project.
pub async fn set_project(
    db: &Db,
    viewer: &str,
    id: &str,
    project_id: &str,
    add: bool,
) -> Result<Portfolio> {
    let r = editable(db, viewer, id).await?;
    if add {
        ensure_project_in(db, project_id, &r.workspace_id).await?;
        crate::repo::planning::ensure_project_visible(db, viewer, project_id).await?;
        sqlx::query("INSERT INTO portfolio_projects (portfolio_id, project_id) VALUES ($1, $2) ON CONFLICT DO NOTHING")
            .bind(id)
            .bind(project_id)
            .execute(db)
            .await?;
    } else {
        sqlx::query("DELETE FROM portfolio_projects WHERE portfolio_id = $1 AND project_id = $2")
            .bind(id)
            .bind(project_id)
            .execute(db)
            .await?;
    }
    sqlx::query("UPDATE portfolios SET updated_at = now() WHERE id = $1")
        .bind(id)
        .execute(db)
        .await?;
    get(db, viewer, id).await
}

/// Add (`add`) or remove a member (a workspace member).
pub async fn set_member(
    db: &Db,
    viewer: &str,
    id: &str,
    teammate_id: &str,
    add: bool,
) -> Result<Portfolio> {
    let r = editable(db, viewer, id).await?;
    if add {
        ensure_member_of(db, teammate_id, &r.workspace_id).await?;
        sqlx::query("INSERT INTO portfolio_members (portfolio_id, teammate_id) VALUES ($1, $2) ON CONFLICT DO NOTHING")
            .bind(id)
            .bind(teammate_id)
            .execute(db)
            .await?;
    } else {
        sqlx::query("DELETE FROM portfolio_members WHERE portfolio_id = $1 AND teammate_id = $2")
            .bind(id)
            .bind(teammate_id)
            .execute(db)
            .await?;
    }
    get(db, viewer, id).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration;

    #[test]
    fn statuses() {
        let now = Utc::now();
        assert_eq!(derive_status(0, 0, 0, None, now), "NOT_STARTED");
        assert_eq!(
            derive_status(3, 3, 0, Some(now - Duration::days(1)), now),
            "COMPLETE"
        );
        assert_eq!(
            derive_status(3, 1, 0, Some(now - Duration::days(1)), now),
            "OFF_TRACK"
        );
        assert_eq!(derive_status(3, 1, 1, None, now), "AT_RISK");
        assert_eq!(
            derive_status(3, 1, 0, Some(now + Duration::days(1)), now),
            "ON_TRACK"
        );
        assert_eq!(pct(1, 3), 33.3);
        assert!(severity("OFF_TRACK") > severity("AT_RISK"));
    }
}
