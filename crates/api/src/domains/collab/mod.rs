//! Collab domain group: workspace administration (members, roles, invites,
//! leave / remove / delete), portfolios, goals, advanced search + saved
//! searches + the workspace calendar, workspace messages and Inbox additions.
//! Business logic lives in `planio_core::repo::collab`.

use async_graphql::{MergedObject, MergedSubscription};

pub mod admin;
pub mod events;
pub mod goals;
pub mod inbox;
pub mod mail;
pub mod messages;
pub mod portfolios;
pub mod search;
pub mod types;

#[derive(MergedObject, Default)]
pub struct CollabQuery(
    admin::AdminQuery,
    portfolios::PortfolioQuery,
    goals::GoalQuery,
    search::SearchQuery,
    messages::MessageQuery,
    inbox::InboxQuery,
);

#[derive(MergedObject, Default)]
pub struct CollabMutation(
    admin::AdminMutation,
    portfolios::PortfolioMutation,
    goals::GoalMutation,
    search::SearchMutation,
    messages::MessageMutation,
    inbox::InboxMutation,
);

#[derive(MergedSubscription, Default)]
pub struct CollabSubscription(
    admin::AdminSubscription,
    portfolios::PortfolioSubscription,
    goals::GoalSubscription,
    search::SearchSubscription,
    messages::MessageSubscription,
);
