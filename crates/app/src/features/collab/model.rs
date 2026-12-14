//! Client-side shapes of the collab API (serde camelCase, missing fields default).

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Member {
    pub id: String,
    pub workspace_id: String,
    pub teammate_id: String,
    pub name: String,
    pub email: String,
    pub image: String,
    /// `OWNER` | `ADMIN` | `MEMBER` | `GUEST`
    pub role: String,
    pub joined_at: String,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Invite {
    pub id: String,
    pub workspace_id: String,
    pub email: String,
    pub role: String,
    pub invited_by: String,
    pub status: String,
    pub created_at: String,
    pub expires_at: String,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CreatedInvite {
    pub token: String,
    pub path: String,
    pub email_sent: bool,
    pub invite: Invite,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct InvitePreview {
    pub workspace_id: String,
    pub workspace_name: String,
    pub invited_by_name: String,
    pub email: String,
    pub role: String,
    pub status: String,
    pub expires_at: String,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DeletedWorkspace {
    pub id: String,
    pub name: String,
    pub deleted_by: String,
    pub deleted_at: String,
    pub restore_until: String,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Usage {
    pub owners: i64,
    pub admins: i64,
    pub members: i64,
    pub guests: i64,
    pub pending_invites: i64,
    pub projects: i64,
    pub tasks: i64,
    pub completed_tasks: i64,
    pub overdue_tasks: i64,
    pub portfolios: i64,
    pub goals: i64,
    pub messages: i64,
    pub saved_searches: i64,
    pub created_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct MembershipEvent {
    pub workspace_id: String,
    pub teammate_id: String,
    pub kind: String,
    pub member: Option<Member>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ProjectSummary {
    pub project_id: String,
    pub name: String,
    pub due_date: Option<String>,
    pub owner_id: String,
    pub total_tasks: i64,
    pub completed_tasks: i64,
    pub overdue_tasks: i64,
    pub status: String,
    pub progress: f64,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Portfolio {
    pub id: String,
    pub workspace_id: String,
    pub name: String,
    pub description: String,
    pub color: String,
    pub owner_id: Option<String>,
    pub due_date: Option<String>,
    pub created_by: String,
    pub created_at: String,
    pub updated_at: String,
    pub status: String,
    pub progress: f64,
    pub projects: Vec<ProjectSummary>,
    pub member_ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PortfolioEvent {
    pub id: String,
    pub deleted: bool,
    pub portfolio: Option<Portfolio>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct GoalTask {
    pub task_id: String,
    pub name: String,
    pub completed: bool,
    pub due_date: Option<String>,
    pub assignee_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Goal {
    pub id: String,
    pub workspace_id: String,
    pub parent_goal_id: Option<String>,
    pub name: String,
    pub description: String,
    pub owner_id: Option<String>,
    pub time_period: String,
    pub due_date: Option<String>,
    pub status: String,
    pub progress_source: String,
    pub manual_progress: f64,
    pub progress: f64,
    pub sub_goal_ids: Vec<String>,
    pub projects: Vec<ProjectSummary>,
    pub tasks: Vec<GoalTask>,
    pub created_by: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct GoalUpdate {
    pub id: String,
    pub goal_id: String,
    pub teammate_id: String,
    pub status: Option<String>,
    pub body: String,
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct GoalEvent {
    pub id: String,
    pub deleted: bool,
    pub updates_changed: bool,
    pub goal: Option<Goal>,
}

/// The search filters (the API's `TaskSearchInput`; also the saved JSON).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TaskSearch {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub assignee_ids: Vec<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub unassigned: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub project_ids: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub section_ids: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tag_ids: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub due_from: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub due_to: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub completed: Option<bool>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub created_by_ids: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub priorities: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sort: Option<String>,
    /// Custom field filters (`features::fields`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub field_filters: Vec<planio_core::models::fields::FieldFilter>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SavedSearch {
    pub id: String,
    pub workspace_id: String,
    pub teammate_id: String,
    pub name: String,
    pub filters: Value,
    pub created_at: String,
    pub updated_at: String,
}

impl SavedSearch {
    pub fn search(&self) -> TaskSearch {
        serde_json::from_value(self.filters.clone()).unwrap_or_default()
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SavedSearchEvent {
    pub id: String,
    pub deleted: bool,
    pub saved_search: Option<SavedSearch>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Message {
    pub id: String,
    pub workspace_id: String,
    pub parent_id: Option<String>,
    pub title: String,
    pub body: Value,
    pub author_id: String,
    pub edited: bool,
    pub like_teammate_ids: Vec<String>,
    pub reply_count: i64,
    pub last_activity_at: String,
    pub mention_ids: Vec<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct MessageEvent {
    pub id: String,
    pub thread_id: String,
    pub deleted: bool,
    pub message: Option<Message>,
}

/// Human labels.
pub fn status_label(s: &str) -> &'static str {
    match s {
        "ON_TRACK" => "On track",
        "AT_RISK" => "At risk",
        "OFF_TRACK" => "Off track",
        "COMPLETE" => "Complete",
        "NOT_STARTED" => "No tasks yet",
        "ACHIEVED" => "Achieved",
        "PARTIAL" => "Partial",
        "MISSED" => "Missed",
        "DROPPED" => "Dropped",
        _ => "Unknown",
    }
}

pub fn role_label(r: &str) -> &'static str {
    match r {
        "OWNER" => "Owner",
        "ADMIN" => "Admin",
        "GUEST" => "Guest",
        _ => "Member",
    }
}

pub fn is_admin(role: &str) -> bool {
    role == "OWNER" || role == "ADMIN"
}
