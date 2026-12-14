//! Shared task feature: GraphQL documents,
//! response normalization into the shared stores, optimistic task commands, live
//! subscriptions, date formatting and small task components (chips, check icon…).
//! The task views (`features/task_views`) and other features build on these.

pub mod commands;
pub mod components;
pub mod dates;
pub mod file_viewer;
pub mod graphql;
pub mod model;
pub mod subscriptions;

pub use commands::{AddTaskScope, TaskCommands};
pub use subscriptions::use_task_subscriptions;
