//! Rule execution.
//!
//! [`process_pending`] claims queued `automation_events` one at a time
//! (`FOR UPDATE SKIP LOCKED`, so several workers share the queue), and in
//! the same transaction runs every enabled rule of the event's project whose
//! trigger matches and whose conditions hold, each in a savepoint: a failing
//! rule logs an error run and leaves the others alone. Changes are broadcast
//! after the commit ([`Outbox`]).
//!
//! Loop protection: a rule's actions run with `planio.automation_rule` and
//! `planio.automation_depth` set, which the queue triggers copy onto the
//! events they cause. A rule never reacts to an event it caused itself, and a
//! chain of rules stops after [`MAX_DEPTH`] steps (logged as skipped).
//!
//! Privacy: actions run as the system with the rule author's access. When the
//! author can no longer see the project the rule fails; people a rule assigns
//! or adds as collaborators must be able to see the project; "add to another
//! project" needs a project the author may see. Comments are posted under the
//! author's name and attributed to "Rule: <name>".

use chrono::{DateTime, Utc};
use serde_json::{Value, json};
use sqlx::{Acquire, PgConnection};

use super::{
    Outbox, RUN_PREFIX,
    rules::{self, Definition, Rule, RuleRan, RuleRun},
    tz,
};
use crate::{
    Error, Result,
    db::Db,
    events::EventBus,
    id::{Prefixed, new_id},
    models::{
        ProjectTask, Task, TaskCollaborator, TaskFeed, TaskTag, TeammateTask,
        automation::{Action, Condition, Trigger},
    },
    repo::tasks::{AssignTaskResult, UnassignTaskResult, insert_first_feed},
};

/// Longest chain of rules triggering rules.
pub const MAX_DEPTH: i32 = 5;
/// Run-log rows kept per rule.
pub const RUNS_KEPT: i64 = 50;

/// A queued change.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct EventRow {
    pub id: i64,
    pub kind: String,
    pub task_id: String,
    pub project_id: Option<String>,
    pub data: Value,
    pub rule_id: Option<String>,
    pub depth: i32,
    pub created_at: DateTime<Utc>,
}

/// What fires a rule.
#[derive(Debug, Clone)]
pub struct Fire {
    pub kind: String,
    pub task_id: String,
    pub data: Value,
    pub caused_by: Option<String>,
    pub depth: i32,
}

/// Drain the queue. Returns how many events were handled.
pub async fn process_pending(db: &Db, bus: &EventBus) -> Result<usize> {
    let mut n = 0;
    loop {
        let mut tx = db.begin().await?;
        let ev: Option<EventRow> = sqlx::query_as(
            r#"DELETE FROM automation_events WHERE id = (
                 SELECT id FROM automation_events ORDER BY id FOR UPDATE SKIP LOCKED LIMIT 1
               ) RETURNING *"#,
        )
        .fetch_optional(&mut *tx)
        .await?;
        let Some(ev) = ev else { break };
        let mut out = Outbox::default();
        if let Err(e) = handle(&mut tx, &ev, &mut out).await {
            // Drop the event (it is deleted with this commit) rather than
            // retrying it forever.
            tracing::warn!(event = ev.id, kind = %ev.kind, error = %e, "automation event failed");
            out = Outbox::default();
        }
        tx.commit().await?;
        out.flush(bus);
        n += 1;
        if n >= 10_000 {
            break;
        }
    }
    Ok(n)
}

/// Session settings for the changes that follow (transaction-local):
/// `planio.automation_rule` / `planio.automation_depth` (loop protection,
/// copied onto queued events) and `planio.actor`, the teammate the
/// notification and history triggers attribute changes to (the rule's
/// author, or the repeating task's creator). `planio.automation_rule_name`
/// carries the rule's name for triggers that want it.
async fn set_actor(
    conn: &mut PgConnection,
    rule: &str,
    depth: i32,
    actor: &str,
    rule_name: &str,
) -> Result<()> {
    sqlx::query(
        r#"SELECT set_config('planio.automation_rule', $1, true), set_config('planio.automation_depth', $2, true),
                  set_config('planio.actor', $3, true), set_config('planio.automation_rule_name', $4, true)"#,
    )
    .bind(rule)
    .bind(depth.to_string())
    .bind(actor)
    .bind(rule_name)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

async fn handle(conn: &mut PgConnection, ev: &EventRow, out: &mut Outbox) -> Result<()> {
    if ev.kind == "RECUR" {
        if ev.depth >= MAX_DEPTH {
            return Ok(());
        }
        // Changes from creating the occurrence may trigger rules (one step deeper).
        let creator: Option<String> =
            sqlx::query_scalar("SELECT created_by FROM task_recurrences WHERE task_id = $1")
                .bind(&ev.task_id)
                .fetch_optional(&mut *conn)
                .await?;
        set_actor(conn, "", ev.depth + 1, creator.as_deref().unwrap_or(""), "").await?;
        let mut sp = conn.begin().await?;
        let mut local = Outbox::default();
        match super::recurrence::on_completed(&mut sp, &ev.task_id, &mut local).await {
            Ok(_) => {
                sp.commit().await?;
                out.extend(local);
            }
            Err(e) => {
                sp.rollback().await?;
                tracing::warn!(task = %ev.task_id, error = %e, "next occurrence failed");
            }
        }
        set_actor(conn, "", 0, "", "").await?;
        return Ok(());
    }
    let Some(project) = &ev.project_id else {
        return Ok(());
    };
    let rules: Vec<Rule> = sqlx::query_as(
        r#"SELECT * FROM automation_rules WHERE project_id = $1 AND enabled AND trigger->>'type' = $2
           ORDER BY position, created_at, id"#,
    )
    .bind(project)
    .bind(&ev.kind)
    .fetch_all(&mut *conn)
    .await?;
    let fire = Fire {
        kind: ev.kind.clone(),
        task_id: ev.task_id.clone(),
        data: ev.data.clone(),
        caused_by: ev.rule_id.clone(),
        depth: ev.depth,
    };
    for rule in rules {
        run_rule(conn, &rule, &fire, out).await?;
    }
    Ok(())
}

fn data_str<'a>(data: &'a Value, key: &str) -> Option<&'a str> {
    data.get(key).and_then(Value::as_str)
}

/// Whether the trigger's narrowing (section, assignee, tag, priority) matches.
pub fn trigger_matches(t: &Trigger, data: &Value) -> bool {
    let is = |want: &Option<String>, key: &str| {
        want.as_deref()
            .is_none_or(|w| data_str(data, key) == Some(w))
    };
    match t {
        Trigger::TaskAdded { section_id } | Trigger::MovedToSection { section_id } => {
            is(section_id, "sectionId")
        }
        Trigger::AssigneeChanged { teammate_id } => is(teammate_id, "to"),
        Trigger::TagAdded { tag_id } => is(tag_id, "tagId"),
        Trigger::PriorityChanged { priority_id } => is(priority_id, "to"),
        _ => true,
    }
}

async fn load_task(conn: &mut PgConnection, id: &str) -> Result<Task> {
    sqlx::query_as("SELECT * FROM tasks WHERE id = $1")
        .bind(id)
        .fetch_optional(&mut *conn)
        .await?
        .ok_or_else(|| Error::NotFound(format!("tasks {id}")))
}

async fn placement(
    conn: &mut PgConnection,
    task: &str,
    project: &str,
) -> Result<Option<ProjectTask>> {
    Ok(sqlx::query_as(
        "SELECT * FROM project_tasks WHERE task_id = $1 AND project_id = $2 ORDER BY id LIMIT 1",
    )
    .bind(task)
    .bind(project)
    .fetch_optional(&mut *conn)
    .await?)
}

/// Evaluate the conditions on the task as it is now.
async fn conditions_hold(
    conn: &mut PgConnection,
    rule: &Rule,
    d: &Definition,
    task_id: &str,
) -> Result<bool> {
    if d.conditions.is_empty() {
        return Ok(true);
    }
    let t = load_task(conn, task_id).await?;
    for c in &d.conditions {
        let ok = match c {
            Condition::SectionIs { section_id } => placement(conn, task_id, &rule.project_id)
                .await?
                .is_some_and(|p| &p.project_task_section_id == section_id),
            Condition::AssigneeIs { teammate_id } => t.assignee_id == *teammate_id,
            Condition::HasTag { tag_id } => {
                sqlx::query_scalar(
                    "SELECT EXISTS (SELECT 1 FROM task_tags WHERE task_id = $1 AND tag_id = $2)",
                )
                .bind(task_id)
                .bind(tag_id)
                .fetch_one(&mut *conn)
                .await?
            }
            Condition::PriorityIs { priority_id } => t.task_priority_id == *priority_id,
            Condition::DueDateSet => t.due_date.is_some(),
            Condition::DueDateUnset => t.due_date.is_none(),
            Condition::CustomField { field_id, value } => {
                super::extensions::custom_field_condition(conn, task_id, field_id, value).await?
            }
        };
        if !ok {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Record a run, bump the rule's counters and announce it.
async fn log_run(
    conn: &mut PgConnection,
    rule: &Rule,
    fire: &Fire,
    status: &str,
    message: &str,
    changes: &[String],
    out: &mut Outbox,
) -> Result<RuleRun> {
    let run: RuleRun = sqlx::query_as(
        r#"INSERT INTO automation_rule_runs (id, rule_id, task_id, status, event, message, changes, depth)
           VALUES ($1, $2, $3, $4, $5, $6, $7, $8) RETURNING *"#,
    )
    .bind(new_id(RUN_PREFIX))
    .bind(&rule.id)
    .bind(&fire.task_id)
    .bind(status)
    .bind(&fire.kind)
    .bind(message)
    .bind(json!(changes))
    .bind(fire.depth)
    .fetch_one(&mut *conn)
    .await?;
    sqlx::query(
        r#"UPDATE automation_rules SET
             run_count = run_count + CASE WHEN $2 = 'SUCCESS' THEN 1 ELSE 0 END,
             error_count = error_count + CASE WHEN $2 = 'ERROR' THEN 1 ELSE 0 END,
             last_run_at = now()
           WHERE id = $1"#,
    )
    .bind(&rule.id)
    .bind(status)
    .execute(&mut *conn)
    .await?;
    sqlx::query(
        r#"DELETE FROM automation_rule_runs WHERE rule_id = $1 AND id NOT IN (
             SELECT id FROM automation_rule_runs WHERE rule_id = $1 ORDER BY created_at DESC, id DESC LIMIT $2)"#,
    )
    .bind(&rule.id)
    .bind(RUNS_KEPT)
    .execute(&mut *conn)
    .await?;
    out.push(
        rules::RUN_TOPIC,
        &rule.workspace_id,
        &rule.project_id,
        &RuleRan {
            project_id: rule.project_id.clone(),
            rule_name: rule.name.clone(),
            run: run.clone(),
        },
    );
    Ok(run)
}

/// Run one rule for one firing (trigger already matched by kind).
pub async fn run_rule(
    conn: &mut PgConnection,
    rule: &Rule,
    fire: &Fire,
    out: &mut Outbox,
) -> Result<()> {
    if fire.caused_by.as_deref() == Some(rule.id.as_str()) {
        return Ok(());
    }
    let d = match rule.definition() {
        Ok(d) => d,
        Err(e) => {
            log_run(conn, rule, fire, "ERROR", &super::describe(&e), &[], out).await?;
            return Ok(());
        }
    };
    if d.trigger.kind() != fire.kind || !trigger_matches(&d.trigger, &fire.data) {
        return Ok(());
    }
    // The task must still be in the project (and not in the trash).
    if placement(conn, &fire.task_id, &rule.project_id)
        .await?
        .is_none()
    {
        return Ok(());
    }
    if fire.depth >= MAX_DEPTH {
        log_run(
            conn,
            rule,
            fire,
            "SKIPPED",
            &format!("Stopped: rules triggered each other more than {MAX_DEPTH} times in a row"),
            &[],
            out,
        )
        .await?;
        return Ok(());
    }
    let mut sp = conn.begin().await?;
    let result: Result<Option<Vec<String>>> = async {
        if !conditions_hold(&mut sp, rule, &d, &fire.task_id).await? {
            return Ok(None);
        }
        // The author's access.
        rules::person_can_see(
            &mut sp,
            &rule.created_by,
            &rule.project_id,
            &rule.workspace_id,
        )
        .await
        .map_err(|_| Error::Invalid("the rule's author can no longer see this project".into()))?;
        set_actor(
            &mut sp,
            &rule.id,
            fire.depth + 1,
            &rule.created_by,
            &rule.name,
        )
        .await?;
        let mut changes = Vec::new();
        let mut local = Outbox::default();
        for a in &d.actions {
            if let Some(c) = apply(&mut sp, rule, &fire.task_id, a, &mut local).await? {
                changes.push(c);
            }
        }
        if !changes.is_empty() {
            // Task history: "Rule: <name>" and what it changed.
            crate::repo::notify::history::record(
                &mut sp,
                &fire.task_id,
                "automation_rule",
                None,
                Some(json!({ "rule": rule.name, "ruleId": rule.id, "changes": changes })),
            )
            .await?;
        }
        set_actor(&mut sp, "", 0, "", "").await?;
        out.extend(local);
        Ok(Some(changes))
    }
    .await;
    match result {
        Ok(None) => {
            sp.rollback().await?;
        }
        Ok(Some(changes)) => {
            sp.commit().await?;
            let message = if changes.is_empty() {
                "Nothing to change".to_owned()
            } else {
                String::new()
            };
            log_run(conn, rule, fire, "SUCCESS", &message, &changes, out).await?;
        }
        Err(e) => {
            sp.rollback().await?;
            log_run(conn, rule, fire, "ERROR", &super::describe(&e), &[], out).await?;
        }
    }
    Ok(())
}

async fn name_of(conn: &mut PgConnection, table: &str, id: &str) -> String {
    sqlx::query_scalar::<_, String>(sqlx::AssertSqlSafe(format!(
        "SELECT name FROM {table} WHERE id = $1"
    )))
    .bind(id)
    .fetch_optional(&mut *conn)
    .await
    .ok()
    .flatten()
    .filter(|n| !n.is_empty())
    .unwrap_or_else(|| "Untitled".into())
}

async fn update_task(
    conn: &mut PgConnection,
    sql: &str,
    task_id: &str,
    out: &mut Outbox,
    ws: &str,
) -> Result<Task> {
    let t: Task = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "UPDATE tasks SET {sql}, updated_at = now() WHERE id = $1 RETURNING *"
    )))
    .bind(task_id)
    .fetch_one(&mut *conn)
    .await?;
    out.push("taskUpdated", ws, "", &t);
    Ok(t)
}

/// Apply one action; `Some(summary)` when something changed.
async fn apply(
    conn: &mut PgConnection,
    rule: &Rule,
    task_id: &str,
    action: &Action,
    out: &mut Outbox,
) -> Result<Option<String>> {
    let ws = rule.workspace_id.as_str();
    let project = rule.project_id.as_str();
    let t = load_task(conn, task_id).await?;
    match action {
        Action::MoveToSection { section_id } => {
            let ok: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM project_task_sections WHERE id = $1 AND project_id = $2)",
            )
            .bind(section_id)
            .bind(project)
            .fetch_one(&mut *conn)
            .await?;
            if !ok {
                return Err(Error::Invalid("the section no longer exists".into()));
            }
            let cur = placement(conn, task_id, project).await?;
            if cur
                .as_ref()
                .is_some_and(|p| &p.project_task_section_id == section_id)
            {
                return Ok(None);
            }
            let rows: Vec<ProjectTask> = sqlx::query_as(
                r#"UPDATE project_tasks SET project_task_section_id = $3,
                          position = COALESCE((SELECT MAX(position) FROM project_tasks WHERE project_task_section_id = $3), 0) + 1,
                          updated_at = now()
                   WHERE task_id = $1 AND project_id = $2 RETURNING *"#,
            )
            .bind(task_id)
            .bind(project)
            .bind(section_id)
            .fetch_all(&mut *conn)
            .await?;
            for r in &rows {
                out.push("projectTaskUpdated", ws, "", r);
            }
            let name = name_of(conn, "project_task_sections", section_id).await;
            Ok(Some(format!("Moved to {name}")))
        }
        Action::MarkComplete => {
            if t.completed {
                return Ok(None);
            }
            update_task(
                conn,
                "completed = true, completed_at = now()",
                task_id,
                out,
                ws,
            )
            .await?;
            Ok(Some("Marked complete".into()))
        }
        Action::MarkIncomplete => {
            if !t.completed {
                return Ok(None);
            }
            update_task(
                conn,
                "completed = false, completed_at = NULL",
                task_id,
                out,
                ws,
            )
            .await?;
            Ok(Some("Marked incomplete".into()))
        }
        Action::Assign { teammate_id } => {
            if t.assignee_id.as_deref() == Some(teammate_id) {
                return Ok(None);
            }
            rules::person_can_see(conn, teammate_id, project, ws).await?;
            let task: Task = sqlx::query_as(
                "UPDATE tasks SET assignee_id = $2, updated_at = now() WHERE id = $1 RETURNING *",
            )
            .bind(task_id)
            .bind(teammate_id)
            .fetch_one(&mut *conn)
            .await?;
            sqlx::query("DELETE FROM teammate_tasks WHERE task_id = $1")
                .bind(task_id)
                .execute(&mut *conn)
                .await?;
            let section: String = sqlx::query_scalar(
                r#"SELECT id FROM teammate_task_sections
                   WHERE teammate_id = $1 AND workspace_id = $2 AND assigned ORDER BY created_at, id LIMIT 1"#,
            )
            .bind(teammate_id)
            .bind(ws)
            .fetch_optional(&mut *conn)
            .await?
            .ok_or_else(|| Error::Invalid("the assignee has no My Tasks in this workspace".into()))?;
            let tt: TeammateTask = sqlx::query_as(
                r#"INSERT INTO teammate_tasks (id, task_id, teammate_id, teammate_task_section_id, workspace_id)
                   VALUES ($1, $2, $3, $4, $5) RETURNING *"#,
            )
            .bind(TeammateTask::new_id())
            .bind(task_id)
            .bind(teammate_id)
            .bind(section)
            .bind(ws)
            .fetch_one(&mut *conn)
            .await?;
            out.push(
                "taskAssigned",
                ws,
                "",
                &AssignTaskResult {
                    task: task.clone(),
                    teammate_task: tt,
                },
            );
            out.push("taskUpdated", ws, "", &task);
            let name = name_of(conn, "teammates", teammate_id).await;
            Ok(Some(format!("Assigned to {name}")))
        }
        Action::Unassign => {
            if t.assignee_id.is_none() {
                return Ok(None);
            }
            let task: Task = sqlx::query_as(
                "UPDATE tasks SET assignee_id = NULL, updated_at = now() WHERE id = $1 RETURNING *",
            )
            .bind(task_id)
            .fetch_one(&mut *conn)
            .await?;
            let removed: Option<String> = sqlx::query_scalar(
                "DELETE FROM teammate_tasks WHERE id = (SELECT id FROM teammate_tasks WHERE task_id = $1 ORDER BY id LIMIT 1) RETURNING id",
            )
            .bind(task_id)
            .fetch_optional(&mut *conn)
            .await?;
            if let Some(tt) = removed {
                out.push(
                    "taskUnassigned",
                    ws,
                    "",
                    &UnassignTaskResult {
                        task: task.clone(),
                        teammate_task_id: tt,
                    },
                );
            }
            out.push("taskUpdated", ws, "", &task);
            Ok(Some("Unassigned".into()))
        }
        Action::SetDueDate { days } => match days {
            None => {
                if t.due_date.is_none() && t.due_time.is_none() {
                    return Ok(None);
                }
                update_task(conn, "due_date = NULL, due_time = NULL", task_id, out, ws).await?;
                Ok(Some("Cleared the due date".into()))
            }
            Some(days) => {
                let tz_name = tz::of_teammate(conn, &rule.created_by).await?;
                let day = tz::today(conn, &tz_name).await? + chrono::Duration::days(*days as i64);
                let at = tz::end_of_day(conn, day, &tz_name).await?;
                if t.due_date == Some(at) && t.due_time.is_none() {
                    return Ok(None);
                }
                let task: Task = sqlx::query_as(
                    "UPDATE tasks SET due_date = $2, due_time = NULL, updated_at = now() WHERE id = $1 RETURNING *",
                )
                .bind(task_id)
                .bind(at)
                .fetch_one(&mut *conn)
                .await?;
                out.push("taskUpdated", ws, "", &task);
                Ok(Some(format!(
                    "Set the due date to {}",
                    day.format("%Y-%m-%d")
                )))
            }
        },
        Action::SetPriority { priority_id } => {
            if t.task_priority_id == *priority_id {
                return Ok(None);
            }
            let task: Task = sqlx::query_as(
                "UPDATE tasks SET task_priority_id = $2, updated_at = now() WHERE id = $1 RETURNING *",
            )
            .bind(task_id)
            .bind(priority_id)
            .fetch_one(&mut *conn)
            .await?;
            out.push("taskUpdated", ws, "", &task);
            Ok(Some(match priority_id {
                Some(p) => format!(
                    "Set priority to {}",
                    name_of(conn, "task_priorities", p).await
                ),
                None => "Cleared the priority".into(),
            }))
        }
        Action::AddTag { tag_id } => {
            let has: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM task_tags WHERE task_id = $1 AND tag_id = $2)",
            )
            .bind(task_id)
            .bind(tag_id)
            .fetch_one(&mut *conn)
            .await?;
            if has {
                return Ok(None);
            }
            let ok: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM tags WHERE id = $1 AND workspace_id = $2)",
            )
            .bind(tag_id)
            .bind(ws)
            .fetch_one(&mut *conn)
            .await?;
            if !ok {
                return Err(Error::Invalid("the tag no longer exists".into()));
            }
            let row: TaskTag = sqlx::query_as(
                "INSERT INTO task_tags (id, task_id, tag_id) VALUES ($1, $2, $3) RETURNING *",
            )
            .bind(TaskTag::new_id())
            .bind(task_id)
            .bind(tag_id)
            .fetch_one(&mut *conn)
            .await?;
            out.push("taskTagCreated", ws, &row.id, &row);
            let all = crate::repo::social::task_tags::of_task(conn, task_id).await?;
            out.push("taskTagsUpdated", ws, task_id, &all);
            Ok(Some(format!(
                "Added tag {}",
                name_of(conn, "tags", tag_id).await
            )))
        }
        Action::RemoveTag { tag_id } => {
            let rows: Vec<TaskTag> = sqlx::query_as(
                "DELETE FROM task_tags WHERE task_id = $1 AND tag_id = $2 RETURNING *",
            )
            .bind(task_id)
            .bind(tag_id)
            .fetch_all(&mut *conn)
            .await?;
            if rows.is_empty() {
                return Ok(None);
            }
            for r in &rows {
                out.push("taskTagDeleted", ws, &r.id, r);
            }
            let all = crate::repo::social::task_tags::of_task(conn, task_id).await?;
            out.push("taskTagsUpdated", ws, task_id, &all);
            Ok(Some(format!(
                "Removed tag {}",
                name_of(conn, "tags", tag_id).await
            )))
        }
        Action::AddCollaborator { teammate_id } => {
            let has: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM task_collaborators WHERE task_id = $1 AND teammate_id = $2)",
            )
            .bind(task_id)
            .bind(teammate_id)
            .fetch_one(&mut *conn)
            .await?;
            if has {
                return Ok(None);
            }
            rules::person_can_see(conn, teammate_id, project, ws).await?;
            let row: TaskCollaborator = sqlx::query_as(
                "INSERT INTO task_collaborators (id, task_id, teammate_id) VALUES ($1, $2, $3) RETURNING *",
            )
            .bind(TaskCollaborator::new_id())
            .bind(task_id)
            .bind(teammate_id)
            .fetch_one(&mut *conn)
            .await?;
            out.push("taskCollaboratorCreated", ws, &row.id, &row);
            Ok(Some(format!(
                "Added {} as a collaborator",
                name_of(conn, "teammates", teammate_id).await
            )))
        }
        Action::AddComment { text } => {
            let row: TaskFeed = sqlx::query_as(
                "INSERT INTO task_feeds (id, description, task_id, teammate_id) VALUES ($1, $2, $3, $4) RETURNING *",
            )
            .bind(TaskFeed::new_id())
            .bind(crate::repo::planning::text::text_doc(text.trim()))
            .bind(task_id)
            .bind(&rule.created_by)
            .fetch_one(&mut *conn)
            .await?;
            sqlx::query(
                "INSERT INTO automation_feed_attributions (task_feed_id, rule_id, rule_name) VALUES ($1, $2, $3)",
            )
            .bind(&row.id)
            .bind(&rule.id)
            .bind(&rule.name)
            .execute(&mut *conn)
            .await?;
            out.push("taskFeedCreated", ws, &row.id, &row);
            Ok(Some("Added a comment".into()))
        }
        Action::CreateSubtasks { names } => {
            let mut n = 0;
            for name in names.iter().map(|s| s.trim()).filter(|s| !s.is_empty()) {
                let sub: Task = sqlx::query_as(
                    r#"INSERT INTO tasks (id, created_by, name, description, task_parent_id)
                       VALUES ($1, $2, $3, $4, $5) RETURNING *"#,
                )
                .bind(Task::new_id())
                .bind(&rule.created_by)
                .bind(name.chars().take(255).collect::<String>())
                .bind(crate::repo::tasks::default_description())
                .bind(task_id)
                .fetch_one(&mut *conn)
                .await?;
                insert_first_feed(conn, &sub.id, &rule.created_by).await?;
                out.push("taskUpdated", ws, "", &sub);
                n += 1;
            }
            Ok((n > 0).then(|| {
                if n == 1 {
                    "Created a subtask".to_owned()
                } else {
                    format!("Created {n} subtasks")
                }
            }))
        }
        Action::AddToProject {
            project_id,
            section_id,
        } => {
            if placement(conn, task_id, project_id).await?.is_some() {
                return Ok(None);
            }
            rules::target_project_ok(conn, &rule.created_by, project, project_id, ws).await?;
            let section: String = match section_id {
                Some(s) => s.clone(),
                None => sqlx::query_scalar(
                    "SELECT id FROM project_task_sections WHERE project_id = $1 ORDER BY position, created_at, id LIMIT 1",
                )
                .bind(project_id)
                .fetch_optional(&mut *conn)
                .await?
                .ok_or_else(|| Error::Invalid("the other project has no sections".into()))?,
            };
            let row: ProjectTask = sqlx::query_as(
                r#"INSERT INTO project_tasks (id, project_id, project_task_section_id, task_id)
                   VALUES ($1, $2, $3, $4) RETURNING *"#,
            )
            .bind(ProjectTask::new_id())
            .bind(project_id)
            .bind(section)
            .bind(task_id)
            .fetch_one(&mut *conn)
            .await?;
            out.push("projectTaskCreated", ws, "", &row);
            Ok(Some(format!(
                "Added to {}",
                name_of(conn, "projects", project_id).await
            )))
        }
    }
}

/// Fire due-date triggers: `DUE_SOON` for tasks due within the rule's hours,
/// `OVERDUE` for tasks that became overdue after the rule was created. Each
/// fires once per rule, task and due date. Returns how many rules ran.
pub async fn scan_due(db: &Db, bus: &EventBus, now: DateTime<Utc>) -> Result<usize> {
    let rules: Vec<Rule> = sqlx::query_as(
        r#"SELECT r.* FROM automation_rules r JOIN projects p ON p.id = r.project_id
           WHERE r.enabled AND r.trigger->>'type' IN ('DUE_SOON', 'OVERDUE')
             AND p.deleted_at IS NULL AND p.archived_at IS NULL"#,
    )
    .fetch_all(db)
    .await?;
    let mut ran = 0;
    for rule in rules {
        let Ok(d) = rule.definition() else { continue };
        let (lo, hi) = match d.trigger {
            Trigger::DueSoon { hours } => (now, now + chrono::Duration::hours(hours as i64)),
            Trigger::Overdue => (rule.created_at, now),
            _ => continue,
        };
        let due: Vec<(String, DateTime<Utc>)> = sqlx::query_as(
            r#"SELECT t.id, COALESCE(t.due_time, t.due_date) AS due FROM tasks t
               JOIN project_tasks pt ON pt.task_id = t.id
               WHERE pt.project_id = $1 AND NOT t.completed
                 AND COALESCE(t.due_time, t.due_date) > $2 AND COALESCE(t.due_time, t.due_date) <= $3
                 AND NOT EXISTS (SELECT 1 FROM automation_due_fired f
                                 WHERE f.rule_id = $4 AND f.task_id = t.id AND f.due_at = COALESCE(t.due_time, t.due_date))
               LIMIT 500"#,
        )
        .bind(&rule.project_id)
        .bind(lo)
        .bind(hi)
        .bind(&rule.id)
        .fetch_all(db)
        .await?;
        for (task_id, due_at) in due {
            let mut tx = db.begin().await?;
            let claimed = sqlx::query(
                "INSERT INTO automation_due_fired (rule_id, task_id, due_at) VALUES ($1, $2, $3) ON CONFLICT DO NOTHING",
            )
            .bind(&rule.id)
            .bind(&task_id)
            .bind(due_at)
            .execute(&mut *tx)
            .await?
            .rows_affected();
            if claimed == 0 {
                continue;
            }
            let mut out = Outbox::default();
            let fire = Fire {
                kind: d.trigger.kind().to_owned(),
                task_id,
                data: json!({}),
                caused_by: None,
                depth: 0,
            };
            run_rule(&mut tx, &rule, &fire, &mut out).await?;
            tx.commit().await?;
            out.flush(bus);
            ran += 1;
        }
    }
    Ok(ran)
}
