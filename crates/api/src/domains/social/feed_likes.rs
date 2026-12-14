//! Likes on feed comments. Planio notifies `taskFeedLikeCreated` /
//! `taskFeedLikeDeleted` subscribers of the input's workspace (skipping the
//! same `requestId`); `updateTaskFeedLike` notifies nobody.

use async_graphql::{Context, ID, InputObject, Object, Subscription};
use futures::{Stream, StreamExt};
use planio_core::{models, repo::social::feed_likes as repo};

use super::workspace_viewer;
use crate::{
    context::{CtxExt, GqlResult},
    generated::objects::TaskFeedLike,
    subscription::{Scope, subscribe},
};

#[derive(InputObject)]
pub struct CreateTaskFeedLikeInput {
    pub task_id: ID,
    pub teammate_id: ID,
    pub task_feed_id: ID,
    pub request_id: String,
    pub workspace_id: ID,
}

#[derive(InputObject)]
pub struct UpdateTaskFeedLikeInput {
    pub id: ID,
    pub task_id: Option<ID>,
    pub teammate_id: Option<ID>,
    pub task_feed_id: Option<ID>,
    pub request_id: String,
    pub workspace_id: ID,
}

#[derive(InputObject)]
pub struct DeleteTaskFeedLikeInput {
    pub id: ID,
    pub request_id: String,
    pub workspace_id: ID,
}

#[derive(Default)]
pub struct TaskFeedLikeMutation;

#[Object]
impl TaskFeedLikeMutation {
    async fn create_task_feed_like(
        &self,
        ctx: &Context<'_>,
        input: CreateTaskFeedLikeInput,
    ) -> async_graphql::Result<TaskFeedLike> {
        let viewer = workspace_viewer(ctx, &input.workspace_id).await?;
        let row = repo::create(
            ctx.db(),
            &viewer,
            repo::CreateTaskFeedLike {
                task_id: input.task_id.0,
                teammate_id: input.teammate_id.0,
                task_feed_id: input.task_feed_id.0,
                workspace_id: input.workspace_id.0.clone(),
            },
        )
        .await
        .gql()?;
        ctx.bus().emit(
            "taskFeedLikeCreated",
            &input.workspace_id,
            &input.request_id,
            &row.id,
            &row,
        );
        Ok(TaskFeedLike(row))
    }

    async fn update_task_feed_like(
        &self,
        ctx: &Context<'_>,
        input: UpdateTaskFeedLikeInput,
    ) -> async_graphql::Result<TaskFeedLike> {
        let viewer = workspace_viewer(ctx, &input.workspace_id).await?;
        let row = repo::update(
            ctx.db(),
            &viewer,
            repo::UpdateTaskFeedLike {
                id: input.id.0,
                task_id: input.task_id.map(|i| i.0),
                teammate_id: input.teammate_id.map(|i| i.0),
                task_feed_id: input.task_feed_id.map(|i| i.0),
                workspace_id: input.workspace_id.0,
            },
        )
        .await
        .gql()?;
        Ok(TaskFeedLike(row))
    }

    async fn delete_task_feed_like(
        &self,
        ctx: &Context<'_>,
        input: DeleteTaskFeedLikeInput,
    ) -> async_graphql::Result<TaskFeedLike> {
        let viewer = workspace_viewer(ctx, &input.workspace_id).await?;
        let row = repo::delete(ctx.db(), &viewer, &input.id, &input.workspace_id)
            .await
            .gql()?;
        ctx.bus().emit(
            "taskFeedLikeDeleted",
            &input.workspace_id,
            &input.request_id,
            &row.id,
            &row,
        );
        Ok(TaskFeedLike(row))
    }
}

#[derive(Default)]
pub struct TaskFeedLikeSubscription;

#[Subscription]
impl TaskFeedLikeSubscription {
    async fn task_feed_like_created(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = TaskFeedLike> + use<>> {
        workspace_viewer(ctx, &workspace_id).await?;
        Ok(subscribe::<models::TaskFeedLike>(
            ctx.bus(),
            "taskFeedLikeCreated",
            Scope::Workspace(&workspace_id),
            request_id,
        )
        .map(TaskFeedLike))
    }

    async fn task_feed_like_deleted(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = TaskFeedLike> + use<>> {
        workspace_viewer(ctx, &workspace_id).await?;
        Ok(subscribe::<models::TaskFeedLike>(
            ctx.bus(),
            "taskFeedLikeDeleted",
            Scope::Workspace(&workspace_id),
            request_id,
        )
        .map(TaskFeedLike))
    }
}
