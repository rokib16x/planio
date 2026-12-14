//! Notification tools: the Inbox (list, mark read, archive), "Remind me"
//! reminders and a task's change history.

use std::collections::HashMap;

use chrono::{DateTime, NaiveDate, NaiveTime, TimeZone, Utc};
use planio_core::models::notification::headline;
use rmcp::{
    handler::server::{common::Extension, wrapper::Parameters},
    schemars::{self, JsonSchema},
    tool, tool_router,
};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{ToolResult, done, opt, parse_offset, request_id, s};
use crate::{PlanioMcp, Principal};

#[derive(Debug, Deserialize, JsonSchema, Default)]
pub struct ListNotificationsParams {
    /// Workspace (optional when you belong to one workspace).
    pub workspace_id: Option<String>,
    /// Only unread entries (default false).
    pub unread_only: Option<bool>,
    /// The Archive instead of the Inbox (default false).
    pub archived: Option<bool>,
    /// Maximum entries, newest first (default 30, max 200).
    pub limit: Option<u32>,
}

#[derive(Debug, Deserialize, JsonSchema, Default)]
pub struct MarkReadParams {
    /// Workspace (optional when you belong to one workspace).
    pub workspace_id: Option<String>,
    /// Notification ids; omit to mark everything in the workspace read.
    pub notification_ids: Option<Vec<String>>,
    /// `false` marks the given ids unread (default true).
    pub read: Option<bool>,
}

#[derive(Debug, Deserialize, JsonSchema, Default)]
pub struct ArchiveParams {
    /// Workspace (optional when you belong to one workspace).
    pub workspace_id: Option<String>,
    /// Notification ids; omit to archive the whole Inbox of the workspace.
    pub notification_ids: Option<Vec<String>>,
    /// `false` moves the given ids back to the Inbox (default true).
    pub archived: Option<bool>,
}

#[derive(Debug, Deserialize, JsonSchema, Default)]
pub struct SetReminderParams {
    /// The task to be reminded about.
    pub task_id: String,
    /// When: an RFC 3339 timestamp (`2026-11-23T09:00:00+06:00`), or a day
    /// `YYYY-MM-DD` (with `time`, default 09:00) in `utc_offset`.
    pub at: String,
    /// Time of day `HH:MM` (24h) when `at` is a day.
    pub time: Option<String>,
    /// UTC offset for a day/time, e.g. `+06:00` (default `+00:00`).
    pub utc_offset: Option<String>,
    /// A note shown with the reminder.
    pub note: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema, Default)]
pub struct ListRemindersParams {
    /// Only reminders on this task.
    pub task_id: Option<String>,
    /// Workspace (optional when you belong to one workspace; ignored with `task_id`).
    pub workspace_id: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema, Default)]
pub struct CancelReminderParams {
    /// Reminder id (from `list_reminders` or `set_reminder`).
    pub reminder_id: String,
}

#[derive(Debug, Deserialize, JsonSchema, Default)]
pub struct TaskHistoryParams {
    /// Task id.
    pub task_id: String,
}

const NOTIFICATION_FIELDS: &str = "id kind category actorIds taskId projectId messageId data count isRead isArchived createdAt updatedAt task { id name completed } project { id name } tasks { id name }";

/// When a reminder should fire.
pub(crate) fn reminder_time(
    at: &str,
    time: Option<&str>,
    offset: Option<&str>,
) -> Result<String, String> {
    let at = at.trim();
    if let Ok(t) = DateTime::parse_from_rfc3339(at) {
        return Ok(t.with_timezone(&Utc).to_rfc3339());
    }
    let day = NaiveDate::parse_from_str(at, "%Y-%m-%d")
        .map_err(|_| format!("`at` must be RFC 3339 or YYYY-MM-DD, got `{at}`"))?;
    let t = match time.map(str::trim).filter(|t| !t.is_empty()) {
        Some(t) => NaiveTime::parse_from_str(t, "%H:%M")
            .map_err(|_| format!("time must be HH:MM (24h), got `{t}`"))?,
        None => NaiveTime::from_hms_opt(9, 0, 0).expect("valid time"),
    };
    let offset = parse_offset(offset.unwrap_or("+00:00"))?;
    offset
        .from_local_datetime(&day.and_time(t))
        .single()
        .map(|d| d.with_timezone(&Utc).to_rfc3339())
        .ok_or_else(|| "invalid date".into())
}

impl PlanioMcp {
    async fn names(&self, c: &Principal, ws: &str) -> Result<HashMap<String, String>, String> {
        Ok(self
            .people(c, ws)
            .await?
            .into_iter()
            .map(|p| (p.id, p.name))
            .collect())
    }

    /// A notification as the tools show it.
    fn notification_json(n: &Value, names: &HashMap<String, String>) -> Value {
        let actors: Vec<String> = n["actorIds"]
            .as_array()
            .map(|a| {
                a.iter()
                    .rev()
                    .filter_map(|id| id.as_str().and_then(|id| names.get(id).cloned()))
                    .collect()
            })
            .unwrap_or_default();
        let count = n["count"].as_i64().unwrap_or(1) as i32;
        let mut out = json!({
            "id": n["id"],
            "kind": n["kind"],
            "summary": headline(&s(n, "kind"), &actors, count, &n["data"]),
            "people": actors,
            "count": count,
            "read": n["isRead"],
            "archived": n["isArchived"],
            "createdAt": n["createdAt"],
            "updatedAt": n["updatedAt"],
        });
        if !n["task"].is_null() {
            out["task"] = n["task"].clone();
        }
        if !n["project"].is_null() {
            out["project"] = n["project"].clone();
        }
        if n["tasks"].as_array().is_some_and(|t| !t.is_empty()) {
            out["tasks"] = n["tasks"].clone();
        }
        for key in [
            "excerpt", "source", "status", "title", "note", "dueDate", "dueAt", "email",
        ] {
            if let Some(v) = n["data"].get(key)
                && !v.is_null()
            {
                out[key] = opt(v);
            }
        }
        out
    }

    /// The caller's notifications (shared by `list_notifications` and `list_inbox`).
    pub(crate) async fn notifications_impl(
        &self,
        c: &Principal,
        p: ListNotificationsParams,
    ) -> Result<Value, String> {
        let ws = self.workspace(c, p.workspace_id.as_deref()).await?;
        let limit = p.limit.unwrap_or(30).clamp(1, 200);
        let d = self
            .gql(
                c,
                &format!(
                    "query($ws: ID!, $a: Boolean!, $u: Boolean!, $n: Int!) {{
                       notifications(workspaceId: $ws, archived: $a, unreadOnly: $u, first: $n) {{ {NOTIFICATION_FIELDS} }}
                       notificationUnreadCount(workspaceId: $ws)
                     }}"
                ),
                json!({ "ws": ws, "a": p.archived.unwrap_or(false), "u": p.unread_only.unwrap_or(false), "n": limit }),
            )
            .await?;
        let names = self.names(c, &ws).await?;
        let items: Vec<Value> = d["notifications"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .iter()
            .map(|n| Self::notification_json(n, &names))
            .collect();
        Ok(json!({
            "workspaceId": ws,
            "unread": d["notificationUnreadCount"],
            "notifications": items,
        }))
    }
}

#[tool_router(router = notify_tools, vis = "pub(crate)")]
impl PlanioMcp {
    /// Your notifications (Inbox), newest first: assignments, @mentions,
    /// comments, likes, due dates, reminders, project updates. Each has an id
    /// for `mark_notifications_read` / `archive_notifications`.
    #[tool(annotations(title = "List notifications", read_only_hint = true))]
    async fn list_notifications(
        &self,
        Extension(c): Extension<Principal>,
        Parameters(p): Parameters<ListNotificationsParams>,
    ) -> ToolResult {
        done(self.notifications_impl(&c, p).await)
    }

    /// Mark notifications read (or unread), or everything in the workspace read.
    #[tool(annotations(
        title = "Mark notifications read",
        read_only_hint = false,
        destructive_hint = false,
        idempotent_hint = true
    ))]
    async fn mark_notifications_read(
        &self,
        Extension(c): Extension<Principal>,
        Parameters(p): Parameters<MarkReadParams>,
    ) -> ToolResult {
        done(
            async {
                let ws = self.workspace(&c, p.workspace_id.as_deref()).await?;
                let d = self
                    .gql(
                        &c,
                        "mutation($i: MarkNotificationsReadInput!) { markNotificationsRead(input: $i) }",
                        json!({ "i": { "workspaceId": ws, "ids": p.notification_ids, "read": p.read.unwrap_or(true), "requestId": request_id() } }),
                    )
                    .await?;
                Ok(json!({ "changed": d["markNotificationsRead"] }))
            }
            .await,
        )
    }

    /// Archive notifications (or the whole Inbox), or move them back.
    #[tool(annotations(
        title = "Archive notifications",
        read_only_hint = false,
        destructive_hint = false,
        idempotent_hint = true
    ))]
    async fn archive_notifications(
        &self,
        Extension(c): Extension<Principal>,
        Parameters(p): Parameters<ArchiveParams>,
    ) -> ToolResult {
        done(
            async {
                let ws = self.workspace(&c, p.workspace_id.as_deref()).await?;
                let d = self
                    .gql(
                        &c,
                        "mutation($i: ArchiveNotificationsInput!) { archiveNotifications(input: $i) }",
                        json!({ "i": { "workspaceId": ws, "ids": p.notification_ids, "archived": p.archived.unwrap_or(true), "requestId": request_id() } }),
                    )
                    .await?;
                Ok(json!({ "changed": d["archiveNotifications"] }))
            }
            .await,
        )
    }

    /// Remind yourself about a task at a time: you get an Inbox notification
    /// (and an email, per your settings) then.
    #[tool(annotations(
        title = "Set reminder",
        read_only_hint = false,
        destructive_hint = false
    ))]
    async fn set_reminder(
        &self,
        Extension(c): Extension<Principal>,
        Parameters(p): Parameters<SetReminderParams>,
    ) -> ToolResult {
        done(
            async {
                let ws = self.task_workspace(&c, &p.task_id).await?;
                let at = reminder_time(&p.at, p.time.as_deref(), p.utc_offset.as_deref())?;
                let d = self
                    .gql(
                        &c,
                        "mutation($i: CreateTaskReminderInput!) { createTaskReminder(input: $i) { id taskId remindAt note } }",
                        json!({ "i": { "taskId": p.task_id, "workspaceId": ws, "remindAt": at, "note": p.note.unwrap_or_default(), "requestId": request_id() } }),
                    )
                    .await?;
                Ok(json!({ "reminder": d["createTaskReminder"] }))
            }
            .await,
        )
    }

    /// Your pending reminders, soonest first (on one task, or in a workspace).
    #[tool(annotations(title = "List reminders", read_only_hint = true))]
    async fn list_reminders(
        &self,
        Extension(c): Extension<Principal>,
        Parameters(p): Parameters<ListRemindersParams>,
    ) -> ToolResult {
        done(
            async {
                let ws = match &p.task_id {
                    Some(_) => None,
                    None => Some(self.workspace(&c, p.workspace_id.as_deref()).await?),
                };
                let d = self
                    .gql(
                        &c,
                        "query($t: ID, $w: ID) { myTaskReminders(taskId: $t, workspaceId: $w) { id taskId remindAt note } }",
                        json!({ "t": p.task_id, "w": ws }),
                    )
                    .await?;
                Ok(json!({ "reminders": d["myTaskReminders"] }))
            }
            .await,
        )
    }

    /// Cancel one of your reminders.
    #[tool(annotations(
        title = "Cancel reminder",
        read_only_hint = false,
        destructive_hint = true
    ))]
    async fn cancel_reminder(
        &self,
        Extension(c): Extension<Principal>,
        Parameters(p): Parameters<CancelReminderParams>,
    ) -> ToolResult {
        done(
            async {
                let d = self
                    .gql(
                        &c,
                        "mutation($i: DeleteTaskReminderInput!) { deleteTaskReminder(input: $i) }",
                        json!({ "i": { "id": p.reminder_id, "requestId": request_id() } }),
                    )
                    .await?;
                Ok(json!({ "cancelled": d["deleteTaskReminder"] }))
            }
            .await,
        )
    }

    /// Who changed what on a task and when (name, description, assignee,
    /// dates, completion, priority, projects, sections, tags, …), oldest first.
    #[tool(annotations(title = "Task history", read_only_hint = true))]
    async fn task_history(
        &self,
        Extension(c): Extension<Principal>,
        Parameters(p): Parameters<TaskHistoryParams>,
    ) -> ToolResult {
        done(
            async {
                let ws = self.task_workspace(&c, &p.task_id).await?;
                let d = self
                    .gql(
                        &c,
                        "query($t: ID!) { taskHistory(taskId: $t) { field actorId oldValue newValue createdAt updatedAt } }",
                        json!({ "t": p.task_id }),
                    )
                    .await?;
                let names = self.names(&c, &ws).await?;
                let entries: Vec<Value> = d["taskHistory"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default()
                    .into_iter()
                    .map(|mut h| {
                        let who = h["actorId"]
                            .as_str()
                            .and_then(|id| names.get(id).cloned())
                            .unwrap_or_else(|| "Planio".into());
                        h["by"] = json!(who);
                        h
                    })
                    .collect();
                Ok(json!({ "taskId": p.task_id, "history": entries }))
            }
            .await,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reminder_times() {
        assert_eq!(
            reminder_time("2026-11-23", Some("09:30"), Some("+06:00")).unwrap(),
            "2026-11-23T03:30:00+00:00"
        );
        assert_eq!(
            reminder_time("2026-11-23T10:00:00Z", None, None).unwrap(),
            "2026-11-23T10:00:00+00:00"
        );
        assert!(reminder_time("tomorrow", None, None).is_err());
    }
}
