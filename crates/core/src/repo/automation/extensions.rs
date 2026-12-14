//! Extension points for areas built alongside this one.
//!
//! - **Custom fields** (`repo::fields`): [`copy_task_extras`] runs when a
//!   repeating task's next occurrence is created (copy the field values of
//!   `from` to `to` there), and [`custom_field_condition`] evaluates a rule's
//!   `CUSTOM_FIELD` condition. Until custom fields are wired in, copying is a
//!   no-op for them and the condition fails with a clear run-log message.
//! - **Notifications** (`repo::notify`): rules and schedulers broadcast
//!   ordinary task topics (`taskUpdated`, `taskAssigned`, …) under the request
//!   id `automation`, plus `automationRuleRan` per run; a notifier can listen
//!   on the event bus for those. Inside a rule's transaction the session
//!   settings `planio.automation_rule` (rule id), `planio.automation_rule_name`
//!   and `planio.actor` (the rule's author) are set, so the notification and
//!   history triggers attribute the change; runs also add an `automation_rule`
//!   task-history entry. Database triggers that record task history
//!   can attribute the change to the rule.

use sqlx::PgConnection;

use crate::Result;

/// Copy per-task data owned by other areas when a task repeats. Today: the
/// time estimate. Custom field values belong here once `repo::fields` exists.
pub async fn copy_task_extras(conn: &mut PgConnection, from: &str, to: &str) -> Result<()> {
    sqlx::query(
        r#"INSERT INTO task_time_estimates (task_id, minutes, updated_by)
           SELECT $2, minutes, updated_by FROM task_time_estimates WHERE task_id = $1
           ON CONFLICT (task_id) DO NOTHING"#,
    )
    .bind(from)
    .bind(to)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// Evaluate a `CUSTOM_FIELD` rule condition on a task.
pub async fn custom_field_condition(
    _conn: &mut PgConnection,
    _task_id: &str,
    field_id: &str,
    _value: &serde_json::Value,
) -> Result<bool> {
    Err(crate::Error::Invalid(format!(
        "custom field conditions are not available (field {field_id})"
    )))
}
