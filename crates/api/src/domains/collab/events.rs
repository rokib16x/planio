//! Event-bus payloads of the collab group (core rows, so they round-trip
//! through JSON) and their conversion to the GraphQL event types.

use async_graphql::ID;
use planio_core::repo::collab::{admin, goals, messages, portfolios, search};
use serde::{Deserialize, Serialize};

use super::types::{
    GoalEvent, MembershipEvent, PortfolioEvent, SavedSearchEvent, WorkspaceMessageEvent,
};

pub const MEMBERS_CHANGED: &str = "workspaceMembersChanged";
pub const MY_MEMBERSHIP_CHANGED: &str = "myMembershipChanged";
pub const PORTFOLIO_CHANGED: &str = "portfolioChanged";
pub const GOAL_CHANGED: &str = "goalChanged";
pub const SAVED_SEARCH_CHANGED: &str = "savedSearchChanged";
pub const MESSAGE_CHANGED: &str = "workspaceMessageChanged";

#[derive(Serialize, Deserialize)]
pub struct MembershipBus {
    pub workspace_id: String,
    pub teammate_id: String,
    pub kind: String,
    pub member: Option<admin::Member>,
}

impl From<MembershipBus> for MembershipEvent {
    fn from(b: MembershipBus) -> Self {
        Self {
            workspace_id: ID(b.workspace_id),
            teammate_id: ID(b.teammate_id),
            kind: b.kind,
            member: b.member.map(Into::into),
        }
    }
}

#[derive(Serialize, Deserialize)]
pub struct PortfolioBus {
    pub id: String,
    pub deleted: bool,
    pub portfolio: Option<portfolios::Portfolio>,
}

impl From<PortfolioBus> for PortfolioEvent {
    fn from(b: PortfolioBus) -> Self {
        Self {
            id: ID(b.id),
            deleted: b.deleted,
            portfolio: b.portfolio.map(Into::into),
        }
    }
}

#[derive(Serialize, Deserialize)]
pub struct GoalBus {
    pub id: String,
    pub deleted: bool,
    pub updates_changed: bool,
    pub goal: Option<goals::Goal>,
}

impl From<GoalBus> for GoalEvent {
    fn from(b: GoalBus) -> Self {
        Self {
            id: ID(b.id),
            deleted: b.deleted,
            updates_changed: b.updates_changed,
            goal: b.goal.map(Into::into),
        }
    }
}

#[derive(Serialize, Deserialize)]
pub struct SavedSearchBus {
    pub id: String,
    pub deleted: bool,
    pub saved_search: Option<search::SavedSearch>,
}

impl From<SavedSearchBus> for SavedSearchEvent {
    fn from(b: SavedSearchBus) -> Self {
        Self {
            id: ID(b.id),
            deleted: b.deleted,
            saved_search: b.saved_search.map(Into::into),
        }
    }
}

#[derive(Serialize, Deserialize)]
pub struct MessageBus {
    pub id: String,
    pub thread_id: String,
    pub deleted: bool,
    pub message: Option<messages::Message>,
}

impl From<MessageBus> for WorkspaceMessageEvent {
    fn from(b: MessageBus) -> Self {
        Self {
            id: ID(b.id),
            thread_id: ID(b.thread_id),
            deleted: b.deleted,
            message: b.message.map(Into::into),
        }
    }
}

/// Scope key of a teammate's saved searches in a workspace.
pub fn saved_search_key(workspace_id: &str, teammate_id: &str) -> String {
    format!("{workspace_id}:{teammate_id}")
}
