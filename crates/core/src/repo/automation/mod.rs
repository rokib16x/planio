//! Work management: recurring tasks, project rules, time tracking and
//! workload (migration `0014_automation.sql`, API `domains/automation`).
//!
//! - [`recurrence`]: repeat rules on tasks; the next occurrence is created when
//!   the current one is completed (queued by a trigger) or on its due day
//!   ([`recurrence::run_scheduled`]).
//! - [`rules`]: per-project "when / if / then" rules (CRUD, templates, run log).
//! - [`engine`]: drains `automation_events` (filled by triggers on tasks,
//!   project tasks, tags and comments), evaluates rules and applies their
//!   actions; [`engine::scan_due`] fires the due-date triggers.
//! - [`time`]: estimates, timers and time entries, totals and reports.
//! - [`workload`]: capacity per teammate and the per-day workload grid.
//! - [`worker`]: the background loops (several server instances are safe:
//!   rows are claimed with `FOR UPDATE SKIP LOCKED`, scans hold an advisory lock).
//! - [`extensions`]: hooks for custom fields and notifications.
//!
//! Changes made in the background are broadcast with [`Outbox`] under the
//! request id [`AUTOMATION_REQUEST_ID`], so every open tab applies them.

pub mod engine;
pub mod extensions;
pub mod recurrence;
pub mod rules;
pub mod time;
pub mod tz;
pub mod worker;
pub mod workload;

use serde::Serialize;

use crate::{Error, Result, db::Db, events::EventBus};

/// Request id of changes made by rules and schedulers.
pub const AUTOMATION_REQUEST_ID: &str = "automation";

/// Id prefixes of this area's tables.
pub const RECURRENCE_PREFIX: &str = "0WR";
pub const OCCURRENCE_PREFIX: &str = "0WO";
pub const RULE_PREFIX: &str = "0WU";
pub const RUN_PREFIX: &str = "0WN";
pub const TIME_ENTRY_PREFIX: &str = "0WT";

/// Events to broadcast once the transaction that caused them commits.
#[derive(Debug, Default)]
pub struct Outbox {
    events: Vec<(String, String, String, serde_json::Value)>,
}

impl Outbox {
    pub fn push<T: Serialize>(
        &mut self,
        topic: &str,
        workspace_id: &str,
        scope: &str,
        payload: &T,
    ) {
        self.events.push((
            topic.to_owned(),
            workspace_id.to_owned(),
            scope.to_owned(),
            serde_json::to_value(payload).unwrap_or_default(),
        ));
    }

    pub fn is_empty(&self) -> bool {
        self.events.is_empty()
    }

    pub fn len(&self) -> usize {
        self.events.len()
    }

    /// Topics queued so far (tests, logs).
    pub fn topics(&self) -> Vec<&str> {
        self.events.iter().map(|e| e.0.as_str()).collect()
    }

    pub fn extend(&mut self, other: Outbox) {
        self.events.extend(other.events);
    }

    /// Publish everything as `request_id`.
    pub fn flush_as(self, bus: &EventBus, request_id: &str) {
        for (topic, ws, scope, payload) in self.events {
            bus.publish(crate::events::Event {
                workspace_id: ws,
                request_id: request_id.to_owned(),
                topic,
                scope,
                payload,
            });
        }
    }

    /// Publish everything as [`AUTOMATION_REQUEST_ID`].
    pub fn flush(self, bus: &EventBus) {
        self.flush_as(bus, AUTOMATION_REQUEST_ID);
    }
}

/// The workspace of a task (through My Tasks rows, projects or a parent).
pub async fn task_workspace(db: &Db, task_id: &str) -> Result<String> {
    let mut conn = db.acquire().await?;
    task_workspace_in(&mut conn, task_id).await
}

pub(crate) async fn task_workspace_in(
    conn: &mut sqlx::PgConnection,
    task_id: &str,
) -> Result<String> {
    let ws: Option<String> = sqlx::query_scalar(
        r#"WITH RECURSIVE chain(id, depth) AS (
             SELECT $1::varchar, 0
             UNION ALL
             SELECT t.task_parent_id, c.depth + 1 FROM tasks t JOIN chain c ON t.id = c.id
             WHERE t.task_parent_id IS NOT NULL AND c.depth < 32
           )
           SELECT ws FROM (
             SELECT tt.workspace_id AS ws, c.depth FROM chain c JOIN teammate_tasks tt ON tt.task_id = c.id
             UNION ALL
             SELECT p.workspace_id, c.depth FROM chain c
               JOIN project_tasks pt ON pt.task_id = c.id JOIN projects p ON p.id = pt.project_id
             UNION ALL
             SELECT d.workspace_id, c.depth FROM chain c JOIN deleted_tasks d ON d.task_id = c.id
           ) x ORDER BY depth LIMIT 1"#,
    )
    .bind(task_id)
    .fetch_optional(&mut *conn)
    .await?;
    ws.ok_or_else(|| Error::NotFound(format!("workspace of task {task_id}")))
}

/// A database error as a short message for the run log.
pub(crate) fn describe(e: &Error) -> String {
    match e {
        Error::Invalid(m) | Error::Conflict(m) | Error::NotFound(m) | Error::Internal(m) => {
            m.clone()
        }
        Error::Forbidden => "not allowed".into(),
        Error::Unauthorized => "not signed in".into(),
    }
}
