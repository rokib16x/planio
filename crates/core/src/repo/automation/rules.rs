//! Project rules: create, edit, enable / disable, delete, templates and the
//! run log. Execution is in [`super::engine`].
//!
//! Ids in a rule are checked when it is saved (and again when it runs):
//! sections must be the project's, tags the workspace's, people members of
//! the workspace who can see the project (so a rule can't hand a private
//! project's task to an outsider), and "add to another project" targets a
//! project of the workspace the rule's author may see and change.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::PgConnection;

use super::{Outbox, RULE_PREFIX};
use crate::{
    Error, Result,
    db::Db,
    id::{Prefixed, new_id},
    models::{
        ProjectTaskSection,
        automation::{Action, Condition, RuleTemplate, Trigger, rule_templates, validate_rule},
    },
};

pub const RULES_TOPIC: &str = "automationRulesChanged";
pub const RUN_TOPIC: &str = "automationRuleRan";

/// An `automation_rules` row.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Rule {
    pub id: String,
    pub project_id: String,
    pub workspace_id: String,
    pub name: String,
    pub enabled: bool,
    pub trigger: serde_json::Value,
    pub conditions: serde_json::Value,
    pub actions: serde_json::Value,
    pub created_by: String,
    pub run_count: i32,
    pub error_count: i32,
    pub last_run_at: Option<DateTime<Utc>>,
    pub position: f64,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// A rule's definition, parsed.
#[derive(Debug, Clone)]
pub struct Definition {
    pub trigger: Trigger,
    pub conditions: Vec<Condition>,
    pub actions: Vec<Action>,
}

impl Rule {
    pub fn definition(&self) -> Result<Definition> {
        let bad = |what: &str, e: serde_json::Error| Error::Invalid(format!("{what}: {e}"));
        Ok(Definition {
            trigger: serde_json::from_value(self.trigger.clone()).map_err(|e| bad("trigger", e))?,
            conditions: serde_json::from_value(self.conditions.clone())
                .map_err(|e| bad("conditions", e))?,
            actions: serde_json::from_value(self.actions.clone()).map_err(|e| bad("actions", e))?,
        })
    }
}

/// An `automation_rule_runs` row.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct RuleRun {
    pub id: String,
    pub rule_id: String,
    pub task_id: Option<String>,
    pub status: String,
    pub event: String,
    pub message: String,
    pub changes: serde_json::Value,
    pub depth: i32,
    pub created_at: DateTime<Utc>,
}

/// `automationRulesChanged` payload.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RulesChange {
    pub project_id: String,
    pub rule_id: String,
    /// The rule after the change; `None` when deleted.
    pub rule: Option<Rule>,
}

/// `automationRuleRan` payload.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuleRan {
    pub project_id: String,
    pub rule_name: String,
    pub run: RuleRun,
}

/// What a rule is made of (create / replace).
#[derive(Debug, Clone, Deserialize)]
pub struct RuleInput {
    pub name: String,
    pub enabled: bool,
    pub trigger: serde_json::Value,
    pub conditions: serde_json::Value,
    pub actions: serde_json::Value,
}

/// Parse JSON parts into a definition (user-facing errors).
pub fn parse(
    trigger: &serde_json::Value,
    conditions: &serde_json::Value,
    actions: &serde_json::Value,
) -> Result<Definition> {
    let bad = |what: &str, e: serde_json::Error| Error::Invalid(format!("invalid {what}: {e}"));
    let conditions = if conditions.is_null() {
        serde_json::json!([])
    } else {
        conditions.clone()
    };
    Ok(Definition {
        trigger: serde_json::from_value(trigger.clone()).map_err(|e| bad("trigger", e))?,
        conditions: serde_json::from_value(conditions).map_err(|e| bad("conditions", e))?,
        actions: serde_json::from_value(actions.clone()).map_err(|e| bad("actions", e))?,
    })
}

async fn section_in_project(conn: &mut PgConnection, section: &str, project: &str) -> Result<()> {
    let ok: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM project_task_sections WHERE id = $1 AND project_id = $2)",
    )
    .bind(section)
    .bind(project)
    .fetch_one(&mut *conn)
    .await?;
    ok.then_some(())
        .ok_or_else(|| Error::Invalid(format!("section {section} is not in the project")))
}

/// The teammate is a member of the workspace and may see the project.
pub(crate) async fn person_can_see(
    conn: &mut PgConnection,
    teammate: &str,
    project: &str,
    workspace: &str,
) -> Result<()> {
    let ok: bool = sqlx::query_scalar(
        r#"SELECT EXISTS (SELECT 1 FROM workspace_teammates WHERE teammate_id = $1 AND workspace_id = $3)
              AND planio_project_visible($2, $1)"#,
    )
    .bind(teammate)
    .bind(project)
    .bind(workspace)
    .fetch_one(&mut *conn)
    .await?;
    ok.then_some(()).ok_or_else(|| {
        Error::Invalid(format!(
            "teammate {teammate} is not a member who can see this project"
        ))
    })
}

async fn tag_in_workspace(conn: &mut PgConnection, tag: &str, workspace: &str) -> Result<()> {
    let ok: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM tags WHERE id = $1 AND workspace_id = $2)",
    )
    .bind(tag)
    .bind(workspace)
    .fetch_one(&mut *conn)
    .await?;
    ok.then_some(())
        .ok_or_else(|| Error::Invalid(format!("tag {tag} is not in the workspace")))
}

async fn priority_exists(conn: &mut PgConnection, id: &str) -> Result<()> {
    let ok: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM task_priorities WHERE id = $1)")
            .bind(id)
            .fetch_one(&mut *conn)
            .await?;
    ok.then_some(())
        .ok_or_else(|| Error::Invalid(format!("unknown priority {id}")))
}

/// The target of "add to another project": same workspace, live, and the
/// author may see and change it.
pub(crate) async fn target_project_ok(
    conn: &mut PgConnection,
    author: &str,
    project: &str,
    target: &str,
    workspace: &str,
) -> Result<()> {
    if project == target {
        return Err(Error::Invalid("pick a project other than this one".into()));
    }
    let ok: bool = sqlx::query_scalar(
        r#"SELECT EXISTS (SELECT 1 FROM projects WHERE id = $1 AND workspace_id = $2
                           AND deleted_at IS NULL AND archived_at IS NULL)
              AND planio_project_visible($1, $3)"#,
    )
    .bind(target)
    .bind(workspace)
    .bind(author)
    .fetch_one(&mut *conn)
    .await?;
    ok.then_some(()).ok_or_else(|| {
        Error::Invalid("the other project isn't available to the rule's author".into())
    })
}

/// Check every id of a definition against the project.
pub(crate) async fn check_ids(
    conn: &mut PgConnection,
    author: &str,
    project: &str,
    workspace: &str,
    d: &Definition,
) -> Result<()> {
    match &d.trigger {
        Trigger::TaskAdded {
            section_id: Some(s),
        }
        | Trigger::MovedToSection {
            section_id: Some(s),
        } => section_in_project(conn, s, project).await?,
        Trigger::AssigneeChanged {
            teammate_id: Some(t),
        } => person_can_see(conn, t, project, workspace).await?,
        Trigger::TagAdded { tag_id: Some(t) } => tag_in_workspace(conn, t, workspace).await?,
        Trigger::PriorityChanged {
            priority_id: Some(p),
        } => priority_exists(conn, p).await?,
        _ => {}
    }
    for c in &d.conditions {
        match c {
            Condition::SectionIs { section_id } => {
                section_in_project(conn, section_id, project).await?
            }
            Condition::AssigneeIs {
                teammate_id: Some(t),
            } => person_can_see(conn, t, project, workspace).await?,
            Condition::HasTag { tag_id } => tag_in_workspace(conn, tag_id, workspace).await?,
            Condition::PriorityIs {
                priority_id: Some(p),
            } => priority_exists(conn, p).await?,
            _ => {}
        }
    }
    for a in &d.actions {
        match a {
            Action::MoveToSection { section_id } => {
                section_in_project(conn, section_id, project).await?
            }
            Action::Assign { teammate_id } | Action::AddCollaborator { teammate_id } => {
                person_can_see(conn, teammate_id, project, workspace).await?
            }
            Action::SetPriority {
                priority_id: Some(p),
            } => priority_exists(conn, p).await?,
            Action::AddTag { tag_id } | Action::RemoveTag { tag_id } => {
                tag_in_workspace(conn, tag_id, workspace).await?
            }
            Action::AddToProject {
                project_id,
                section_id,
            } => {
                target_project_ok(conn, author, project, project_id, workspace).await?;
                if let Some(s) = section_id {
                    section_in_project(conn, s, project_id).await?;
                }
            }
            _ => {}
        }
    }
    Ok(())
}

fn definition_json(
    d: &Definition,
) -> Result<(serde_json::Value, serde_json::Value, serde_json::Value)> {
    let j =
        |v: serde_json::Result<serde_json::Value>| v.map_err(|e| Error::Internal(e.to_string()));
    Ok((
        j(serde_json::to_value(&d.trigger))?,
        j(serde_json::to_value(&d.conditions))?,
        j(serde_json::to_value(&d.actions))?,
    ))
}

fn changed(rule: &Rule, out: &mut Outbox) {
    out.push(
        RULES_TOPIC,
        &rule.workspace_id,
        &rule.project_id,
        &RulesChange {
            project_id: rule.project_id.clone(),
            rule_id: rule.id.clone(),
            rule: Some(rule.clone()),
        },
    );
}

/// The project's rules in order.
pub async fn list(db: &Db, project_id: &str) -> Result<Vec<Rule>> {
    Ok(sqlx::query_as(
        "SELECT * FROM automation_rules WHERE project_id = $1 ORDER BY position, created_at, id",
    )
    .bind(project_id)
    .fetch_all(db)
    .await?)
}

pub async fn find(db: &Db, id: &str) -> Result<Rule> {
    sqlx::query_as("SELECT * FROM automation_rules WHERE id = $1")
        .bind(id)
        .fetch_optional(db)
        .await?
        .ok_or_else(|| Error::NotFound(format!("automation_rules {id}")))
}

/// `createAutomationRule`. The caller checks the viewer may change the project.
pub async fn create(
    db: &Db,
    viewer: &str,
    project_id: &str,
    input: RuleInput,
) -> Result<(Rule, Outbox)> {
    let d = parse(&input.trigger, &input.conditions, &input.actions)?;
    validate_rule(&input.name, &d.trigger, &d.conditions, &d.actions).map_err(Error::Invalid)?;
    let mut tx = db.begin().await?;
    let ws: String = sqlx::query_scalar("SELECT workspace_id FROM projects WHERE id = $1")
        .bind(project_id)
        .fetch_one(&mut *tx)
        .await?;
    check_ids(&mut tx, viewer, project_id, &ws, &d).await?;
    let (t, c, a) = definition_json(&d)?;
    let rule: Rule = sqlx::query_as(
        r#"INSERT INTO automation_rules (id, project_id, workspace_id, name, enabled, trigger, conditions, actions, created_by, position)
           VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9,
                   COALESCE((SELECT MAX(position) FROM automation_rules WHERE project_id = $2), 0) + 1)
           RETURNING *"#,
    )
    .bind(new_id(RULE_PREFIX))
    .bind(project_id)
    .bind(&ws)
    .bind(input.name.trim())
    .bind(input.enabled)
    .bind(t)
    .bind(c)
    .bind(a)
    .bind(viewer)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    let mut out = Outbox::default();
    changed(&rule, &mut out);
    Ok((rule, out))
}

/// `updateAutomationRule`: replace the definition (and name / enabled). The
/// editor becomes the rule's author (its actions run with their access).
pub async fn update(db: &Db, viewer: &str, id: &str, input: RuleInput) -> Result<(Rule, Outbox)> {
    let d = parse(&input.trigger, &input.conditions, &input.actions)?;
    validate_rule(&input.name, &d.trigger, &d.conditions, &d.actions).map_err(Error::Invalid)?;
    let mut tx = db.begin().await?;
    let cur: Rule = sqlx::query_as("SELECT * FROM automation_rules WHERE id = $1 FOR UPDATE")
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| Error::NotFound(format!("automation_rules {id}")))?;
    check_ids(&mut tx, viewer, &cur.project_id, &cur.workspace_id, &d).await?;
    let (t, c, a) = definition_json(&d)?;
    let rule: Rule = sqlx::query_as(
        r#"UPDATE automation_rules SET name = $2, enabled = $3, trigger = $4, conditions = $5,
                  actions = $6, created_by = $7, updated_at = now()
           WHERE id = $1 RETURNING *"#,
    )
    .bind(id)
    .bind(input.name.trim())
    .bind(input.enabled)
    .bind(t)
    .bind(c)
    .bind(a)
    .bind(viewer)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    let mut out = Outbox::default();
    changed(&rule, &mut out);
    Ok((rule, out))
}

/// `setAutomationRuleEnabled`.
pub async fn set_enabled(db: &Db, id: &str, enabled: bool) -> Result<(Rule, Outbox)> {
    let rule: Rule = sqlx::query_as(
        "UPDATE automation_rules SET enabled = $2, updated_at = now() WHERE id = $1 RETURNING *",
    )
    .bind(id)
    .bind(enabled)
    .fetch_optional(db)
    .await?
    .ok_or_else(|| Error::NotFound(format!("automation_rules {id}")))?;
    let mut out = Outbox::default();
    changed(&rule, &mut out);
    Ok((rule, out))
}

/// `deleteAutomationRule`.
pub async fn delete(db: &Db, id: &str) -> Result<(Rule, Outbox)> {
    let rule: Rule = sqlx::query_as("DELETE FROM automation_rules WHERE id = $1 RETURNING *")
        .bind(id)
        .fetch_optional(db)
        .await?
        .ok_or_else(|| Error::NotFound(format!("automation_rules {id}")))?;
    let mut out = Outbox::default();
    out.push(
        RULES_TOPIC,
        &rule.workspace_id,
        &rule.project_id,
        &RulesChange {
            project_id: rule.project_id.clone(),
            rule_id: rule.id.clone(),
            rule: None,
        },
    );
    Ok((rule, out))
}

/// The newest runs of a rule.
pub async fn runs(db: &Db, rule_id: &str, limit: i64) -> Result<Vec<RuleRun>> {
    Ok(sqlx::query_as(
        "SELECT * FROM automation_rule_runs WHERE rule_id = $1 ORDER BY created_at DESC, id DESC LIMIT $2",
    )
    .bind(rule_id)
    .bind(limit.clamp(1, 100))
    .fetch_all(db)
    .await?)
}

/// A rule run on a task, with the rule's name (task detail activity).
#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct TaskRuleRun {
    pub id: String,
    pub rule_id: String,
    pub rule_name: String,
    pub project_id: String,
    pub status: String,
    pub event: String,
    pub message: String,
    pub changes: serde_json::Value,
    pub created_at: DateTime<Utc>,
}

/// Successful rule runs on a task in projects the viewer may see.
pub async fn task_runs(db: &Db, viewer: &str, task_id: &str) -> Result<Vec<TaskRuleRun>> {
    Ok(sqlx::query_as(
        r#"SELECT u.id, u.rule_id, r.name AS rule_name, r.project_id, u.status, u.event, u.message,
                  u.changes, u.created_at
           FROM automation_rule_runs u JOIN automation_rules r ON r.id = u.rule_id
           WHERE u.task_id = $1 AND u.status = 'SUCCESS' AND planio_project_visible(r.project_id, $2)
           ORDER BY u.created_at DESC, u.id DESC LIMIT 50"#,
    )
    .bind(task_id)
    .bind(viewer)
    .fetch_all(db)
    .await?)
}

/// Comments posted by rules: `(task_feed_id, rule_name)` for a task.
pub async fn feed_attributions(db: &Db, task_id: &str) -> Result<Vec<(String, String)>> {
    Ok(sqlx::query_as(
        r#"SELECT a.task_feed_id, a.rule_name FROM automation_feed_attributions a
           JOIN task_feeds f ON f.id = a.task_feed_id WHERE f.task_id = $1 ORDER BY a.created_at"#,
    )
    .bind(task_id)
    .fetch_all(db)
    .await?)
}

pub fn templates() -> Vec<RuleTemplate> {
    rule_templates()
}

/// Replace template placeholders (`{section:Name}`, `{priority:HIGH}`) with
/// ids, creating missing sections. Returns the definition and the sections
/// it created.
async fn resolve_template(
    conn: &mut PgConnection,
    project_id: &str,
    t: &RuleTemplate,
) -> Result<(
    serde_json::Value,
    serde_json::Value,
    Vec<ProjectTaskSection>,
)> {
    let mut created = Vec::new();
    let mut map: Vec<(String, String)> = Vec::new();
    for name in &t.needs_sections {
        let found: Option<String> = sqlx::query_scalar(
            r#"SELECT id FROM project_task_sections WHERE project_id = $1 AND lower(name) = lower($2)
               ORDER BY position, created_at LIMIT 1"#,
        )
        .bind(project_id)
        .bind(name)
        .fetch_optional(&mut *conn)
        .await?;
        let id = match found {
            Some(id) => id,
            None => {
                let s: ProjectTaskSection = sqlx::query_as(
                    "INSERT INTO project_task_sections (id, name, project_id) VALUES ($1, $2, $3) RETURNING *",
                )
                .bind(ProjectTaskSection::new_id())
                .bind(name)
                .bind(project_id)
                .fetch_one(&mut *conn)
                .await?;
                let id = s.id.clone();
                created.push(s);
                id
            }
        };
        map.push((models_section_placeholder(name), id));
    }
    for p in ["LOW", "MEDIUM", "HIGH"] {
        let id: Option<String> = sqlx::query_scalar(
            "SELECT id FROM task_priorities WHERE priority_type = $1 ORDER BY id LIMIT 1",
        )
        .bind(p)
        .fetch_optional(&mut *conn)
        .await?;
        if let Some(id) = id {
            map.push((format!("{{priority:{p}}}"), id));
        }
    }
    let replace = |v: serde_json::Value| -> Result<serde_json::Value> {
        let mut s = v.to_string();
        for (k, id) in &map {
            s = s.replace(k, id);
        }
        serde_json::from_str(&s).map_err(|e| Error::Internal(e.to_string()))
    };
    let trigger =
        replace(serde_json::to_value(&t.trigger).map_err(|e| Error::Internal(e.to_string()))?)?;
    let actions =
        replace(serde_json::to_value(&t.actions).map_err(|e| Error::Internal(e.to_string()))?)?;
    Ok((trigger, actions, created))
}

fn models_section_placeholder(name: &str) -> String {
    crate::models::automation::section_placeholder(name)
}

/// `createAutomationRuleFromTemplate`.
pub async fn create_from_template(
    db: &Db,
    viewer: &str,
    project_id: &str,
    key: &str,
) -> Result<(Rule, Vec<ProjectTaskSection>, Outbox)> {
    let t = rule_templates()
        .into_iter()
        .find(|t| t.key == key)
        .ok_or_else(|| Error::Invalid(format!("unknown rule template {key}")))?;
    let mut tx = db.begin().await?;
    let (trigger, actions, sections) = resolve_template(&mut tx, project_id, &t).await?;
    tx.commit().await?;
    let (rule, mut out) = create(
        db,
        viewer,
        project_id,
        RuleInput {
            name: t.name.clone(),
            enabled: true,
            trigger,
            conditions: serde_json::json!([]),
            actions,
        },
    )
    .await?;
    for s in &sections {
        out.push("projectTaskSectionCreated", &rule.workspace_id, "", s);
    }
    Ok((rule, sections, out))
}
