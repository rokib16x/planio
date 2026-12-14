//! Output types of the collab group (built from `planio_core::repo::collab`
//! rows; events travel on the bus as the core rows, see `events`).

use async_graphql::{Enum, ID, SimpleObject};
use chrono::{DateTime, Utc};
use planio_core::repo::collab::{admin, goals, messages, portfolios, roles::Role, search};

use crate::scalars::{Map, fmt_time};

fn t(d: &DateTime<Utc>) -> String {
    fmt_time(d)
}

fn ot(d: &Option<DateTime<Utc>>) -> Option<String> {
    d.as_ref().map(fmt_time)
}

/// A workspace role (see `planio_core::repo::collab::roles` for what each may do).
#[derive(Enum, Copy, Clone, Debug, Eq, PartialEq)]
pub enum WorkspaceRole {
    Owner,
    Admin,
    Member,
    Guest,
}

impl From<Role> for WorkspaceRole {
    fn from(r: Role) -> Self {
        match r {
            Role::Owner => Self::Owner,
            Role::Admin => Self::Admin,
            Role::Member => Self::Member,
            Role::Guest => Self::Guest,
        }
    }
}

impl From<WorkspaceRole> for Role {
    fn from(r: WorkspaceRole) -> Self {
        match r {
            WorkspaceRole::Owner => Role::Owner,
            WorkspaceRole::Admin => Role::Admin,
            WorkspaceRole::Member => Role::Member,
            WorkspaceRole::Guest => Role::Guest,
        }
    }
}

#[derive(SimpleObject, Clone, Debug)]
pub struct WorkspaceMember {
    /// The membership (`WorkspaceTeammate`) id.
    pub id: ID,
    pub workspace_id: ID,
    pub teammate_id: ID,
    pub name: String,
    pub email: String,
    pub image: String,
    pub role: WorkspaceRole,
    pub joined_at: String,
}

impl From<admin::Member> for WorkspaceMember {
    fn from(m: admin::Member) -> Self {
        Self {
            role: m.role().into(),
            id: ID(m.id),
            workspace_id: ID(m.workspace_id),
            teammate_id: ID(m.teammate_id),
            name: m.name,
            email: m.email,
            image: m.image,
            joined_at: t(&m.created_at),
        }
    }
}

#[derive(SimpleObject, Clone, Debug)]
pub struct WorkspaceInvite {
    pub id: ID,
    pub workspace_id: ID,
    pub email: String,
    pub role: WorkspaceRole,
    pub invited_by: ID,
    /// `PENDING`, `ACCEPTED`, `REVOKED` or `EXPIRED`.
    pub status: String,
    pub created_at: String,
    pub expires_at: String,
}

impl From<admin::Invite> for WorkspaceInvite {
    fn from(i: admin::Invite) -> Self {
        Self {
            status: i.status().to_owned(),
            role: Role::parse(&i.role).unwrap_or(Role::Member).into(),
            id: ID(i.id),
            workspace_id: ID(i.workspace_id),
            email: i.email,
            invited_by: ID(i.invited_by),
            created_at: t(&i.created_at),
            expires_at: t(&i.expires_at),
        }
    }
}

#[derive(SimpleObject, Clone, Debug)]
pub struct CreatedWorkspaceInvite {
    pub invite: WorkspaceInvite,
    /// The secret token; the link is shown only now.
    pub token: String,
    /// The invite page path (`/invite/<token>`); prefix it with the app's origin.
    pub path: String,
    /// Whether an email was sent (only when SMTP is configured).
    pub email_sent: bool,
}

#[derive(SimpleObject, Clone, Debug)]
pub struct InvitePreview {
    pub workspace_id: ID,
    pub workspace_name: String,
    pub invited_by_name: String,
    pub email: String,
    pub role: WorkspaceRole,
    pub status: String,
    pub expires_at: String,
}

impl From<admin::InvitePreview> for InvitePreview {
    fn from(p: admin::InvitePreview) -> Self {
        Self {
            role: Role::parse(&p.role).unwrap_or(Role::Member).into(),
            workspace_id: ID(p.workspace_id),
            workspace_name: p.workspace_name,
            invited_by_name: p.invited_by_name,
            email: p.email,
            status: p.status,
            expires_at: t(&p.expires_at),
        }
    }
}

#[derive(SimpleObject, Clone, Debug)]
pub struct DeletedWorkspace {
    pub id: ID,
    pub name: String,
    pub deleted_by: ID,
    pub deleted_at: String,
    pub restore_until: String,
}

impl From<admin::DeletedWorkspace> for DeletedWorkspace {
    fn from(d: admin::DeletedWorkspace) -> Self {
        Self {
            id: ID(d.id),
            name: d.name,
            deleted_by: ID(d.deleted_by),
            deleted_at: t(&d.deleted_at),
            restore_until: t(&d.restore_until),
        }
    }
}

#[derive(SimpleObject, Clone, Debug)]
pub struct WorkspaceUsage {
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

impl From<admin::Usage> for WorkspaceUsage {
    fn from(u: admin::Usage) -> Self {
        Self {
            owners: u.owners,
            admins: u.admins,
            members: u.members,
            guests: u.guests,
            pending_invites: u.pending_invites,
            projects: u.projects,
            tasks: u.tasks,
            completed_tasks: u.completed_tasks,
            overdue_tasks: u.overdue_tasks,
            portfolios: u.portfolios,
            goals: u.goals,
            messages: u.messages,
            saved_searches: u.saved_searches,
            created_at: ot(&u.created_at),
        }
    }
}

#[derive(SimpleObject, Clone, Debug)]
pub struct RemoveWorkspaceMemberPayload {
    pub workspace_id: ID,
    pub teammate_id: ID,
    pub reassigned_task_ids: Vec<ID>,
    pub unassigned_task_ids: Vec<ID>,
}

impl From<&admin::RemovedMember> for RemoveWorkspaceMemberPayload {
    fn from(r: &admin::RemovedMember) -> Self {
        Self {
            workspace_id: ID(r.workspace_id.clone()),
            teammate_id: ID(r.teammate_id.clone()),
            reassigned_task_ids: r.reassigned.iter().map(|a| ID(a.task.id.clone())).collect(),
            unassigned_task_ids: r.unassigned.iter().map(|a| ID(a.task.id.clone())).collect(),
        }
    }
}

/// A membership change: `JOINED`, `ROLE_CHANGED`, `REMOVED`, `LEFT`,
/// `INVITES_CHANGED`, `WORKSPACE_DELETED`, `WORKSPACE_RESTORED`, `WORKSPACE_RENAMED`.
#[derive(SimpleObject, Clone, Debug)]
pub struct MembershipEvent {
    pub workspace_id: ID,
    /// The member concerned (empty for invite and workspace events).
    pub teammate_id: ID,
    pub kind: String,
    pub member: Option<WorkspaceMember>,
}

// ---------------------------------------------------------------------------

#[derive(SimpleObject, Clone, Debug)]
pub struct ProjectSummary {
    pub project_id: ID,
    pub name: String,
    pub due_date: Option<String>,
    pub owner_id: ID,
    pub total_tasks: i64,
    pub completed_tasks: i64,
    pub overdue_tasks: i64,
    /// `ON_TRACK`, `AT_RISK`, `OFF_TRACK`, `COMPLETE` or `NOT_STARTED`.
    pub status: String,
    /// 0–100.
    pub progress: f64,
}

impl From<portfolios::ProjectSummary> for ProjectSummary {
    fn from(p: portfolios::ProjectSummary) -> Self {
        Self {
            due_date: ot(&p.due_date),
            project_id: ID(p.project_id),
            name: p.name,
            owner_id: ID(p.owner_id),
            total_tasks: p.total_tasks,
            completed_tasks: p.completed_tasks,
            overdue_tasks: p.overdue_tasks,
            status: p.status,
            progress: p.progress,
        }
    }
}

#[derive(SimpleObject, Clone, Debug)]
pub struct Portfolio {
    pub id: ID,
    pub workspace_id: ID,
    pub name: String,
    pub description: String,
    pub color: String,
    pub owner_id: Option<ID>,
    pub due_date: Option<String>,
    pub created_by: ID,
    pub created_at: String,
    pub updated_at: String,
    /// The worst status of its projects.
    pub status: String,
    pub progress: f64,
    pub projects: Vec<ProjectSummary>,
    pub member_ids: Vec<ID>,
}

impl From<portfolios::Portfolio> for Portfolio {
    fn from(p: portfolios::Portfolio) -> Self {
        let r = p.row;
        Self {
            id: ID(r.id),
            workspace_id: ID(r.workspace_id),
            name: r.name,
            description: r.description,
            color: r.color,
            owner_id: r.owner_id.map(ID),
            due_date: ot(&r.due_date),
            created_by: ID(r.created_by),
            created_at: t(&r.created_at),
            updated_at: t(&r.updated_at),
            status: p.status,
            progress: p.progress,
            projects: p.projects.into_iter().map(Into::into).collect(),
            member_ids: p.member_ids.into_iter().map(ID).collect(),
        }
    }
}

#[derive(SimpleObject, Clone, Debug)]
pub struct PortfolioEvent {
    pub id: ID,
    pub deleted: bool,
    pub portfolio: Option<Portfolio>,
}

// ---------------------------------------------------------------------------

#[derive(SimpleObject, Clone, Debug)]
pub struct GoalTaskLink {
    pub task_id: ID,
    pub name: String,
    pub completed: bool,
    pub due_date: Option<String>,
    pub assignee_id: Option<ID>,
}

#[derive(SimpleObject, Clone, Debug)]
pub struct Goal {
    pub id: ID,
    pub workspace_id: ID,
    pub parent_goal_id: Option<ID>,
    pub name: String,
    pub description: String,
    pub owner_id: Option<ID>,
    pub time_period: String,
    pub due_date: Option<String>,
    /// `ON_TRACK`, `AT_RISK`, `OFF_TRACK`, `ACHIEVED`, `PARTIAL`, `MISSED`, `DROPPED`.
    pub status: String,
    /// `MANUAL`, `PROJECTS`, `TASKS` or `SUB_GOALS`.
    pub progress_source: String,
    pub manual_progress: f64,
    /// 0–100, from `progressSource`.
    pub progress: f64,
    pub projects: Vec<ProjectSummary>,
    pub tasks: Vec<GoalTaskLink>,
    pub sub_goal_ids: Vec<ID>,
    pub created_by: ID,
    pub created_at: String,
    pub updated_at: String,
}

impl From<goals::Goal> for Goal {
    fn from(g: goals::Goal) -> Self {
        let r = g.row;
        Self {
            id: ID(r.id),
            workspace_id: ID(r.workspace_id),
            parent_goal_id: r.parent_goal_id.map(ID),
            name: r.name,
            description: r.description,
            owner_id: r.owner_id.map(ID),
            time_period: r.time_period,
            due_date: ot(&r.due_date),
            status: r.status,
            progress_source: r.progress_source,
            manual_progress: r.manual_progress,
            progress: g.progress,
            projects: g.projects.into_iter().map(Into::into).collect(),
            tasks: g
                .tasks
                .into_iter()
                .map(|t| GoalTaskLink {
                    task_id: ID(t.task_id),
                    name: t.name,
                    completed: t.completed,
                    due_date: ot(&t.due_date),
                    assignee_id: t.assignee_id.map(ID),
                })
                .collect(),
            sub_goal_ids: g.sub_goal_ids.into_iter().map(ID).collect(),
            created_by: ID(r.created_by),
            created_at: t(&r.created_at),
            updated_at: t(&r.updated_at),
        }
    }
}

#[derive(SimpleObject, Clone, Debug)]
pub struct GoalUpdate {
    pub id: ID,
    pub goal_id: ID,
    pub teammate_id: ID,
    /// Set for status updates, null for comments.
    pub status: Option<String>,
    pub body: String,
    pub created_at: String,
}

impl From<goals::GoalUpdate> for GoalUpdate {
    fn from(u: goals::GoalUpdate) -> Self {
        Self {
            id: ID(u.id),
            goal_id: ID(u.goal_id),
            teammate_id: ID(u.teammate_id),
            status: u.status,
            body: u.body,
            created_at: t(&u.created_at),
        }
    }
}

/// A goal changed (`goal` is null when it was deleted); `updatesChanged` when
/// its updates/comments changed.
#[derive(SimpleObject, Clone, Debug)]
pub struct GoalEvent {
    pub id: ID,
    pub deleted: bool,
    pub updates_changed: bool,
    pub goal: Option<Goal>,
}

// ---------------------------------------------------------------------------

#[derive(SimpleObject, Clone, Debug)]
pub struct SavedSearch {
    pub id: ID,
    pub workspace_id: ID,
    pub teammate_id: ID,
    pub name: String,
    /// The filters, as `TaskSearchInput` JSON.
    pub filters: Map,
    pub created_at: String,
    pub updated_at: String,
}

impl From<search::SavedSearch> for SavedSearch {
    fn from(s: search::SavedSearch) -> Self {
        Self {
            id: ID(s.id),
            workspace_id: ID(s.workspace_id),
            teammate_id: ID(s.teammate_id),
            name: s.name,
            filters: Map(s.filters),
            created_at: t(&s.created_at),
            updated_at: t(&s.updated_at),
        }
    }
}

#[derive(SimpleObject, Clone, Debug)]
pub struct SavedSearchEvent {
    pub id: ID,
    pub deleted: bool,
    pub saved_search: Option<SavedSearch>,
}

// ---------------------------------------------------------------------------

#[derive(SimpleObject, Clone, Debug)]
pub struct WorkspaceMessage {
    pub id: ID,
    pub workspace_id: ID,
    /// The thread a reply belongs to (null for threads).
    pub parent_id: Option<ID>,
    pub title: String,
    /// ProseMirror document.
    pub body: Map,
    pub author_id: ID,
    pub edited: bool,
    pub like_teammate_ids: Vec<ID>,
    pub reply_count: i64,
    pub last_activity_at: String,
    /// Teammates @mentioned in the body.
    pub mention_ids: Vec<ID>,
    pub created_at: String,
    pub updated_at: String,
}

impl From<messages::Message> for WorkspaceMessage {
    fn from(m: messages::Message) -> Self {
        let r = m.row;
        Self {
            id: ID(r.id),
            workspace_id: ID(r.workspace_id),
            parent_id: r.parent_id.map(ID),
            title: r.title,
            body: Map(r.body),
            author_id: ID(r.author_id),
            edited: r.edited,
            like_teammate_ids: m.like_teammate_ids.into_iter().map(ID).collect(),
            reply_count: m.reply_count,
            last_activity_at: t(&m.last_activity_at),
            mention_ids: m.mention_ids.into_iter().map(ID).collect(),
            created_at: t(&r.created_at),
            updated_at: t(&r.updated_at),
        }
    }
}

#[derive(SimpleObject, Clone, Debug)]
pub struct WorkspaceMessageThread {
    pub thread: WorkspaceMessage,
    pub replies: Vec<WorkspaceMessage>,
}

/// A message changed: `message` is null when deleted; `threadId` is the
/// thread it belongs to (itself for a thread).
#[derive(SimpleObject, Clone, Debug)]
pub struct WorkspaceMessageEvent {
    pub id: ID,
    pub thread_id: ID,
    pub deleted: bool,
    pub message: Option<WorkspaceMessage>,
}
