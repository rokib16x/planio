//! Tasks domain group: `task`, `teammate_task`, `project_task`, `deleted_task`.
//! Business logic lives in `planio_core::repo::tasks`; resolvers check access,
//! call it, and emit the events other clients subscribe to.

use async_graphql::{MergedObject, MergedSubscription};

pub mod deleted_task;
pub mod project_task;
pub mod task;
pub mod teammate_task;

/// The group's only custom query is `tasksDueSoon`.
pub type TasksQuery = teammate_task::TeammateTaskQuery;

#[derive(MergedObject, Default)]
pub struct TasksMutation(
    task::TaskMutation,
    teammate_task::TeammateTaskMutation,
    project_task::ProjectTaskMutation,
    deleted_task::DeletedTaskMutation,
);

#[derive(MergedSubscription, Default)]
pub struct TasksSubscription(
    task::TaskSubscription,
    teammate_task::TeammateTaskSubscription,
    project_task::ProjectTaskSubscription,
    deleted_task::DeletedTaskSubscription,
);
