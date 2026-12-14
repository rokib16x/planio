//! "Remind me" on a task, and the task's change history.

use async_graphql::{Context, ID, InputObject, Object, Subscription};
use futures::{Stream, StreamExt};
use planio_core::repo::{
    notify::{history, reminders as repo},
    planning::task_visible,
};

use super::objects::{TaskHistoryEntry, TaskReminder};
use crate::{
    context::{CtxExt, GqlResult},
    scalars::Time,
    subscription::{Scope, subscribe},
};

/// Bus topic of `taskHistoryChanged` (scope: task id).
pub const HISTORY_TOPIC: &str = "taskHistoryChanged";

#[derive(InputObject)]
pub struct CreateTaskReminderInput {
    pub task_id: ID,
    pub workspace_id: ID,
    /// When to remind (RFC 3339, not in the past).
    pub remind_at: Time,
    #[graphql(default)]
    pub note: String,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct DeleteTaskReminderInput {
    pub id: ID,
    pub request_id: String,
}

#[derive(Default)]
pub struct RemindersQuery;

#[Object]
impl RemindersQuery {
    /// The viewer's pending reminders: on a task, or in a workspace (soonest first).
    async fn my_task_reminders(
        &self,
        ctx: &Context<'_>,
        task_id: Option<ID>,
        workspace_id: Option<ID>,
    ) -> async_graphql::Result<Vec<TaskReminder>> {
        let viewer = ctx.viewer_id()?;
        Ok(repo::pending(
            ctx.db(),
            &viewer,
            task_id.as_ref().map(|t| t.as_str()),
            workspace_id.as_ref().map(|w| w.as_str()),
        )
        .await
        .gql()?
        .into_iter()
        .map(Into::into)
        .collect())
    }

    /// Who changed what on a task, oldest first (`NOT_FOUND` when hidden).
    async fn task_history(
        &self,
        ctx: &Context<'_>,
        task_id: ID,
    ) -> async_graphql::Result<Vec<TaskHistoryEntry>> {
        let viewer = ctx.viewer_id()?;
        Ok(history::list(ctx.db(), &viewer, &task_id)
            .await
            .gql()?
            .into_iter()
            .map(Into::into)
            .collect())
    }
}

#[derive(Default)]
pub struct RemindersMutation;

#[Object]
impl RemindersMutation {
    /// Remind the viewer about a task at a time (an Inbox entry, and an email
    /// per their preferences).
    async fn create_task_reminder(
        &self,
        ctx: &Context<'_>,
        input: CreateTaskReminderInput,
    ) -> async_graphql::Result<TaskReminder> {
        let viewer = ctx.viewer_id()?;
        let r = repo::create(
            ctx.db(),
            &viewer,
            &input.workspace_id,
            &input.task_id,
            input.remind_at.0,
            &input.note,
        )
        .await
        .gql()?;
        Ok(r.into())
    }

    /// Cancel one of the viewer's reminders. Returns its id.
    async fn delete_task_reminder(
        &self,
        ctx: &Context<'_>,
        input: DeleteTaskReminderInput,
    ) -> async_graphql::Result<ID> {
        let viewer = ctx.viewer_id()?;
        let r = repo::delete(ctx.db(), &viewer, &input.id).await.gql()?;
        Ok(ID(r.id))
    }
}

#[derive(Default)]
pub struct RemindersSubscription;

#[Subscription]
impl RemindersSubscription {
    /// The task's history changed (re-read `taskHistory`). Sends the task id.
    async fn task_history_changed(
        &self,
        ctx: &Context<'_>,
        task_id: ID,
    ) -> async_graphql::Result<impl Stream<Item = ID> + use<>> {
        let viewer = ctx.viewer_id()?;
        if !task_visible(ctx.db(), &viewer, &task_id).await.gql()? {
            return Err(async_graphql::Error::new("task not found"));
        }
        Ok(subscribe::<String>(
            ctx.bus(),
            HISTORY_TOPIC,
            Scope::Key(&task_id),
            String::new(),
        )
        .map(ID))
    }
}
