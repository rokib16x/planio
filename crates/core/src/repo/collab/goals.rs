//! Goals: owner, time period, status, sub-goals, linked projects and tasks,
//! status updates / comments. Progress (0–100) comes from `progress_source`:
//! `MANUAL` (`manual_progress`), `PROJECTS` (average completion of the linked
//! projects), `TASKS` (share of linked tasks completed) or `SUB_GOALS`
//! (average progress of the sub-goals).

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use super::{
    portfolios::{ProjectSummary, project_summaries},
    prefix,
    roles::{Role, require_role},
};
use crate::{Error, Result, db::Db};

pub const STATUSES: [&str; 7] = [
    "ON_TRACK",
    "AT_RISK",
    "OFF_TRACK",
    "ACHIEVED",
    "PARTIAL",
    "MISSED",
    "DROPPED",
];
pub const SOURCES: [&str; 4] = ["MANUAL", "PROJECTS", "TASKS", "SUB_GOALS"];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct GoalRow {
    pub id: String,
    pub workspace_id: String,
    pub parent_goal_id: Option<String>,
    pub name: String,
    pub description: String,
    pub owner_id: Option<String>,
    pub time_period: String,
    pub due_date: Option<DateTime<Utc>>,
    pub status: String,
    pub progress_source: String,
    pub manual_progress: f64,
    pub created_by: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GoalTask {
    pub task_id: String,
    pub name: String,
    pub completed: bool,
    pub due_date: Option<DateTime<Utc>>,
    pub assignee_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Goal {
    #[serde(flatten)]
    pub row: GoalRow,
    pub progress: f64,
    pub projects: Vec<ProjectSummary>,
    pub tasks: Vec<GoalTask>,
    pub sub_goal_ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct GoalUpdate {
    pub id: String,
    pub goal_id: String,
    pub teammate_id: String,
    pub status: Option<String>,
    pub body: String,
    pub created_at: DateTime<Utc>,
}

const COLS: &str = "id, workspace_id, parent_goal_id, name, description, owner_id, time_period, due_date, status, progress_source, manual_progress, created_by, created_at, updated_at";

/// Every goal of the workspace with computed progress, by name.
async fn load_all(db: &Db, viewer: &str, workspace_id: &str) -> Result<Vec<Goal>> {
    let rows: Vec<GoalRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {COLS} FROM goals WHERE workspace_id = $1 ORDER BY lower(name), id"
    )))
    .bind(workspace_id)
    .fetch_all(db)
    .await?;
    let ids: Vec<String> = rows.iter().map(|r| r.id.clone()).collect();
    let project_links: Vec<(String, String)> = sqlx::query_as(
        "SELECT goal_id, project_id FROM goal_projects WHERE goal_id = ANY($1) ORDER BY created_at, project_id",
    )
    .bind(&ids)
    .fetch_all(db)
    .await?;
    type TaskRow = (
        String,
        String,
        String,
        bool,
        Option<DateTime<Utc>>,
        Option<String>,
    );
    let task_links: Vec<TaskRow> = sqlx::query_as(
        r#"SELECT gt.goal_id, t.id, t.name, t.completed, t.due_date, t.assignee_id
           FROM goal_tasks gt JOIN tasks t ON t.id = gt.task_id
           WHERE gt.goal_id = ANY($1) AND planio_task_visible(t.id, $2)
           ORDER BY gt.created_at, t.id"#,
    )
    .bind(&ids)
    .bind(viewer)
    .fetch_all(db)
    .await?;
    let mut project_ids: Vec<String> = project_links.iter().map(|(_, p)| p.clone()).collect();
    project_ids.sort();
    project_ids.dedup();
    let summaries: HashMap<String, ProjectSummary> = project_summaries(db, viewer, &project_ids)
        .await?
        .into_iter()
        .map(|s| (s.project_id.clone(), s))
        .collect();
    let mut goals: Vec<Goal> = rows
        .into_iter()
        .map(|row| {
            let projects = project_links
                .iter()
                .filter(|(g, _)| *g == row.id)
                .filter_map(|(_, p)| summaries.get(p).cloned())
                .collect();
            let tasks = task_links
                .iter()
                .filter(|t| t.0 == row.id)
                .map(|t| GoalTask {
                    task_id: t.1.clone(),
                    name: t.2.clone(),
                    completed: t.3,
                    due_date: t.4,
                    assignee_id: t.5.clone(),
                })
                .collect();
            Goal {
                progress: 0.0,
                projects,
                tasks,
                sub_goal_ids: Vec::new(),
                row,
            }
        })
        .collect();
    let children: Vec<(String, String)> = goals
        .iter()
        .filter_map(|g| g.row.parent_goal_id.clone().map(|p| (p, g.row.id.clone())))
        .collect();
    for g in &mut goals {
        g.sub_goal_ids = children
            .iter()
            .filter(|(p, _)| *p == g.row.id)
            .map(|(_, c)| c.clone())
            .collect();
    }
    let progress = compute_progress(&goals);
    for g in &mut goals {
        g.progress = progress.get(&g.row.id).copied().unwrap_or(0.0);
    }
    Ok(goals)
}

fn round1(x: f64) -> f64 {
    (x * 10.0).round() / 10.0
}

/// Progress of every goal (cycle-safe).
pub fn compute_progress(goals: &[Goal]) -> HashMap<String, f64> {
    fn one(
        id: &str,
        by_id: &HashMap<&str, &Goal>,
        memo: &mut HashMap<String, f64>,
        visiting: &mut HashSet<String>,
    ) -> f64 {
        if let Some(p) = memo.get(id) {
            return *p;
        }
        let Some(g) = by_id.get(id) else { return 0.0 };
        if !visiting.insert(id.to_owned()) {
            return 0.0;
        }
        let p = match g.row.progress_source.as_str() {
            "PROJECTS" if !g.projects.is_empty() => {
                g.projects.iter().map(|p| p.progress).sum::<f64>() / g.projects.len() as f64
            }
            "TASKS" if !g.tasks.is_empty() => {
                g.tasks.iter().filter(|t| t.completed).count() as f64 * 100.0 / g.tasks.len() as f64
            }
            "SUB_GOALS" if !g.sub_goal_ids.is_empty() => {
                let subs: Vec<f64> = g
                    .sub_goal_ids
                    .iter()
                    .map(|c| one(c, by_id, memo, visiting))
                    .collect();
                subs.iter().sum::<f64>() / subs.len() as f64
            }
            "MANUAL" => g.row.manual_progress,
            _ => 0.0,
        };
        visiting.remove(id);
        let p = round1(p.clamp(0.0, 100.0));
        memo.insert(id.to_owned(), p);
        p
    }
    let by_id: HashMap<&str, &Goal> = goals.iter().map(|g| (g.row.id.as_str(), g)).collect();
    let mut memo = HashMap::new();
    let mut visiting = HashSet::new();
    for g in goals {
        one(&g.row.id, &by_id, &mut memo, &mut visiting);
    }
    memo
}

/// The workspace's goals (members only).
pub async fn list(db: &Db, viewer: &str, workspace_id: &str) -> Result<Vec<Goal>> {
    require_role(db, viewer, workspace_id, Role::Guest).await?;
    load_all(db, viewer, workspace_id).await
}

async fn row(db: &Db, id: &str) -> Result<GoalRow> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {COLS} FROM goals WHERE id = $1"
    )))
    .bind(id)
    .fetch_optional(db)
    .await?
    .ok_or_else(|| Error::NotFound(format!("goal {id}")))
}

pub async fn get(db: &Db, viewer: &str, id: &str) -> Result<Goal> {
    let r = row(db, id).await?;
    require_role(db, viewer, &r.workspace_id, Role::Guest).await?;
    load_all(db, viewer, &r.workspace_id)
        .await?
        .into_iter()
        .find(|g| g.row.id == id)
        .ok_or_else(|| Error::NotFound(format!("goal {id}")))
}

/// Admins, the goal's owner or its creator (members and up) may edit.
async fn editable(db: &Db, viewer: &str, id: &str) -> Result<GoalRow> {
    let r = row(db, id).await?;
    let role = require_role(db, viewer, &r.workspace_id, Role::Member).await?;
    if role.is_admin() || r.owner_id.as_deref() == Some(viewer) || r.created_by == viewer {
        Ok(r)
    } else {
        Err(Error::Forbidden)
    }
}

#[derive(Debug, Clone, Default)]
pub struct GoalInput {
    pub name: Option<String>,
    pub description: Option<String>,
    /// `Some(None)` clears (top-level goal).
    pub parent_goal_id: Option<Option<String>>,
    pub owner_id: Option<Option<String>>,
    pub time_period: Option<String>,
    pub due_date: Option<Option<DateTime<Utc>>>,
    pub status: Option<String>,
    pub progress_source: Option<String>,
    pub manual_progress: Option<f64>,
}

async fn validate(
    db: &Db,
    workspace_id: &str,
    goal_id: Option<&str>,
    input: &GoalInput,
) -> Result<()> {
    if let Some(s) = &input.status
        && !STATUSES.contains(&s.as_str())
    {
        return Err(Error::Invalid(format!("unknown goal status {s:?}")));
    }
    if let Some(s) = &input.progress_source
        && !SOURCES.contains(&s.as_str())
    {
        return Err(Error::Invalid(format!("unknown progress source {s:?}")));
    }
    if let Some(p) = input.manual_progress
        && !(0.0..=100.0).contains(&p)
    {
        return Err(Error::Invalid("progress must be between 0 and 100".into()));
    }
    if let Some(Some(owner)) = &input.owner_id
        && super::role_of(db, owner, workspace_id).await?.is_none()
    {
        return Err(Error::Invalid(
            "the owner must be a member of the workspace".into(),
        ));
    }
    if let Some(Some(parent)) = &input.parent_goal_id {
        let p = row(db, parent).await?;
        if p.workspace_id != workspace_id {
            return Err(Error::Invalid(
                "the parent goal is in another workspace".into(),
            ));
        }
        // No cycles: walk up from the parent.
        if let Some(me) = goal_id {
            let mut cur = Some(p);
            let mut seen = HashSet::new();
            while let Some(g) = cur {
                if g.id == me || !seen.insert(g.id.clone()) {
                    return Err(Error::Invalid("a goal can't be its own sub-goal".into()));
                }
                cur = match g.parent_goal_id {
                    Some(pid) => Some(row(db, &pid).await?),
                    None => None,
                };
            }
        }
    }
    Ok(())
}

/// Create a goal (members and up). The owner defaults to the creator.
pub async fn create(db: &Db, viewer: &str, workspace_id: &str, input: GoalInput) -> Result<Goal> {
    require_role(db, viewer, workspace_id, Role::Member).await?;
    let name = super::clean_name(input.name.as_deref().unwrap_or_default(), "the goal name")?;
    validate(db, workspace_id, None, &input).await?;
    let id = super::new_id(prefix::GOAL);
    sqlx::query(
        r#"INSERT INTO goals (id, workspace_id, parent_goal_id, name, description, owner_id, time_period,
                              due_date, status, progress_source, manual_progress, created_by)
           VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)"#,
    )
    .bind(&id)
    .bind(workspace_id)
    .bind(input.parent_goal_id.flatten())
    .bind(&name)
    .bind(input.description.unwrap_or_default())
    .bind(input.owner_id.unwrap_or_else(|| Some(viewer.to_owned())))
    .bind(input.time_period.unwrap_or_default().trim())
    .bind(input.due_date.flatten())
    .bind(input.status.unwrap_or_else(|| "ON_TRACK".into()))
    .bind(input.progress_source.unwrap_or_else(|| "MANUAL".into()))
    .bind(input.manual_progress.unwrap_or(0.0))
    .bind(viewer)
    .execute(db)
    .await?;
    get(db, viewer, &id).await
}

pub async fn update(db: &Db, viewer: &str, id: &str, input: GoalInput) -> Result<Goal> {
    let r = editable(db, viewer, id).await?;
    let name = match &input.name {
        Some(n) => Some(super::clean_name(n, "the goal name")?),
        None => None,
    };
    validate(db, &r.workspace_id, Some(id), &input).await?;
    sqlx::query(
        r#"UPDATE goals SET
             name = COALESCE($2, name),
             description = COALESCE($3, description),
             parent_goal_id = CASE WHEN $4 THEN $5 ELSE parent_goal_id END,
             owner_id = CASE WHEN $6 THEN $7 ELSE owner_id END,
             time_period = COALESCE($8, time_period),
             due_date = CASE WHEN $9 THEN $10 ELSE due_date END,
             status = COALESCE($11, status),
             progress_source = COALESCE($12, progress_source),
             manual_progress = COALESCE($13, manual_progress),
             updated_at = now()
           WHERE id = $1"#,
    )
    .bind(id)
    .bind(name)
    .bind(input.description)
    .bind(input.parent_goal_id.is_some())
    .bind(input.parent_goal_id.flatten())
    .bind(input.owner_id.is_some())
    .bind(input.owner_id.flatten())
    .bind(input.time_period.map(|t| t.trim().to_owned()))
    .bind(input.due_date.is_some())
    .bind(input.due_date.flatten())
    .bind(input.status)
    .bind(input.progress_source)
    .bind(input.manual_progress)
    .execute(db)
    .await?;
    get(db, viewer, id).await
}

/// Delete a goal and its sub-goals; returns the workspace id.
pub async fn delete(db: &Db, viewer: &str, id: &str) -> Result<String> {
    let r = editable(db, viewer, id).await?;
    sqlx::query("DELETE FROM goals WHERE id = $1")
        .bind(id)
        .execute(db)
        .await?;
    Ok(r.workspace_id)
}

/// Link (`add`) or unlink a project of the goal's workspace.
pub async fn set_project(
    db: &Db,
    viewer: &str,
    id: &str,
    project_id: &str,
    add: bool,
) -> Result<Goal> {
    let r = editable(db, viewer, id).await?;
    if add {
        let ws: Option<String> =
            sqlx::query_scalar("SELECT workspace_id FROM projects WHERE id = $1")
                .bind(project_id)
                .fetch_optional(db)
                .await?;
        if ws.as_deref() != Some(r.workspace_id.as_str()) {
            return Err(Error::Invalid(
                "the project is not in this workspace".into(),
            ));
        }
        crate::repo::planning::ensure_project_visible(db, viewer, project_id).await?;
        sqlx::query("INSERT INTO goal_projects (goal_id, project_id) VALUES ($1, $2) ON CONFLICT DO NOTHING")
            .bind(id)
            .bind(project_id)
            .execute(db)
            .await?;
    } else {
        sqlx::query("DELETE FROM goal_projects WHERE goal_id = $1 AND project_id = $2")
            .bind(id)
            .bind(project_id)
            .execute(db)
            .await?;
    }
    get(db, viewer, id).await
}

/// Link (`add`) or unlink a task the viewer can see in the goal's workspace.
pub async fn set_task(db: &Db, viewer: &str, id: &str, task_id: &str, add: bool) -> Result<Goal> {
    let r = editable(db, viewer, id).await?;
    if add {
        let visible: bool = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
            "SELECT EXISTS (SELECT 1 FROM ({}) v WHERE v.task_id = $3)",
            super::VISIBLE_TASKS
        )))
        .bind(&r.workspace_id)
        .bind(viewer)
        .bind(task_id)
        .fetch_one(db)
        .await?;
        if !visible {
            return Err(Error::Invalid("the task is not in this workspace".into()));
        }
        sqlx::query(
            "INSERT INTO goal_tasks (goal_id, task_id) VALUES ($1, $2) ON CONFLICT DO NOTHING",
        )
        .bind(id)
        .bind(task_id)
        .execute(db)
        .await?;
    } else {
        sqlx::query("DELETE FROM goal_tasks WHERE goal_id = $1 AND task_id = $2")
            .bind(id)
            .bind(task_id)
            .execute(db)
            .await?;
    }
    get(db, viewer, id).await
}

/// Updates and comments of a goal, oldest first.
pub async fn updates(db: &Db, viewer: &str, goal_id: &str) -> Result<Vec<GoalUpdate>> {
    let r = row(db, goal_id).await?;
    require_role(db, viewer, &r.workspace_id, Role::Guest).await?;
    Ok(sqlx::query_as(
        "SELECT id, goal_id, teammate_id, status, body, created_at FROM goal_updates WHERE goal_id = $1 ORDER BY created_at, id",
    )
    .bind(goal_id)
    .fetch_all(db)
    .await?)
}

/// Post a comment (any member, guests included) or, with `status`, a status
/// update that also sets the goal's status (needs edit rights).
pub async fn add_update(
    db: &Db,
    viewer: &str,
    goal_id: &str,
    status: Option<String>,
    body: &str,
) -> Result<(GoalUpdate, String)> {
    let r = row(db, goal_id).await?;
    require_role(db, viewer, &r.workspace_id, Role::Guest).await?;
    let body = body.trim();
    if body.is_empty() && status.is_none() {
        return Err(Error::Invalid("write something first".into()));
    }
    let mut tx = db.begin().await?;
    if let Some(s) = &status {
        editable(db, viewer, goal_id).await?;
        if !STATUSES.contains(&s.as_str()) {
            return Err(Error::Invalid(format!("unknown goal status {s:?}")));
        }
        sqlx::query("UPDATE goals SET status = $2, updated_at = now() WHERE id = $1")
            .bind(goal_id)
            .bind(s)
            .execute(&mut *tx)
            .await?;
    }
    let u: GoalUpdate = sqlx::query_as(
        r#"INSERT INTO goal_updates (id, goal_id, teammate_id, status, body) VALUES ($1, $2, $3, $4, $5)
           RETURNING id, goal_id, teammate_id, status, body, created_at"#,
    )
    .bind(super::new_id(prefix::GOAL_UPDATE))
    .bind(goal_id)
    .bind(viewer)
    .bind(&status)
    .bind(body)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok((u, r.workspace_id))
}

/// Delete your own update (or any, as an admin).
pub async fn delete_update(db: &Db, viewer: &str, update_id: &str) -> Result<(String, String)> {
    let (goal_id, author, workspace_id): (String, String, String) = sqlx::query_as(
        "SELECT u.goal_id, u.teammate_id, g.workspace_id FROM goal_updates u JOIN goals g ON g.id = u.goal_id WHERE u.id = $1",
    )
    .bind(update_id)
    .fetch_optional(db)
    .await?
    .ok_or_else(|| Error::NotFound(format!("goal update {update_id}")))?;
    let role = require_role(db, viewer, &workspace_id, Role::Guest).await?;
    if author != viewer && !role.is_admin() {
        return Err(Error::Forbidden);
    }
    sqlx::query("DELETE FROM goal_updates WHERE id = $1")
        .bind(update_id)
        .execute(db)
        .await?;
    Ok((goal_id, workspace_id))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn goal(id: &str, parent: Option<&str>, source: &str, manual: f64) -> Goal {
        Goal {
            row: GoalRow {
                id: id.into(),
                workspace_id: "w".into(),
                parent_goal_id: parent.map(Into::into),
                name: id.into(),
                description: String::new(),
                owner_id: None,
                time_period: String::new(),
                due_date: None,
                status: "ON_TRACK".into(),
                progress_source: source.into(),
                manual_progress: manual,
                created_by: "t".into(),
                created_at: Utc::now(),
                updated_at: Utc::now(),
            },
            progress: 0.0,
            projects: vec![],
            tasks: vec![],
            sub_goal_ids: vec![],
        }
    }

    #[test]
    fn progress_rolls_up() {
        let mut root = goal("a", None, "SUB_GOALS", 0.0);
        root.sub_goal_ids = vec!["b".into(), "c".into()];
        let b = goal("b", Some("a"), "MANUAL", 50.0);
        let mut c = goal("c", Some("a"), "TASKS", 0.0);
        c.tasks = (0..4)
            .map(|i| GoalTask {
                task_id: i.to_string(),
                name: String::new(),
                completed: i == 0,
                due_date: None,
                assignee_id: None,
            })
            .collect();
        let p = compute_progress(&[root, b, c]);
        assert_eq!(p["b"], 50.0);
        assert_eq!(p["c"], 25.0);
        assert_eq!(p["a"], 37.5);
        // A cycle doesn't loop forever.
        let mut x = goal("x", Some("y"), "SUB_GOALS", 0.0);
        x.sub_goal_ids = vec!["y".into()];
        let mut y = goal("y", Some("x"), "SUB_GOALS", 0.0);
        y.sub_goal_ids = vec!["x".into()];
        let p = compute_progress(&[x, y]);
        assert_eq!(p["x"], 0.0);
    }
}
