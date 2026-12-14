//! Task likes. Planio notifies `taskLikeCreated` / `taskLikeDeleted`
//! subscribers of the input's workspace (skipping the same `requestId`);
//! `updateTaskLike` notifies nobody.

use async_graphql::{Context, ID, InputObject, Object, Subscription};
use futures::{Stream, StreamExt};
use planio_core::{models, repo::social::likes as repo};

use super::workspace_viewer;
use crate::{
    context::{CtxExt, GqlResult},
    generated::objects::TaskLike,
    subscription::{Scope, subscribe},
};

#[derive(InputObject)]
pub struct CreateTaskLikeInput {
    pub task_id: ID,
    pub teammate_id: ID,
    pub workspace_id: ID,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct UpdateTaskLikeInput {
    pub id: ID,
    pub task_id: Option<ID>,
    pub teammate_id: Option<ID>,
    pub request_id: String,
    pub workspace_id: ID,
}

#[derive(InputObject)]
pub struct DeleteTaskLikeInput {
    pub id: ID,
    pub request_id: String,
    pub workspace_id: ID,
}

#[derive(Default)]
pub struct TaskLikeMutation;

#[Object]
impl TaskLikeMutation {
    async fn create_task_like(
        &self,
        ctx: &Context<'_>,
        input: CreateTaskLikeInput,
    ) -> async_graphql::Result<TaskLike> {
        let viewer = workspace_viewer(ctx, &input.workspace_id).await?;
        let row = repo::create(
            ctx.db(),
            &viewer,
            repo::CreateTaskLike {
                task_id: input.task_id.0,
                teammate_id: input.teammate_id.0,
                workspace_id: input.workspace_id.0.clone(),
            },
        )
        .await
        .gql()?;
        ctx.bus().emit(
            "taskLikeCreated",
            &input.workspace_id,
            &input.request_id,
            &row.id,
            &row,
        );
        Ok(TaskLike(row))
    }

    async fn update_task_like(
        &self,
        ctx: &Context<'_>,
        input: UpdateTaskLikeInput,
    ) -> async_graphql::Result<TaskLike> {
        let viewer = workspace_viewer(ctx, &input.workspace_id).await?;
        let row = repo::update(
            ctx.db(),
            &viewer,
            repo::UpdateTaskLike {
                id: input.id.0,
                task_id: input.task_id.map(|i| i.0),
                teammate_id: input.teammate_id.map(|i| i.0),
                workspace_id: input.workspace_id.0,
            },
        )
        .await
        .gql()?;
        Ok(TaskLike(row))
    }

    async fn delete_task_like(
        &self,
        ctx: &Context<'_>,
        input: DeleteTaskLikeInput,
    ) -> async_graphql::Result<TaskLike> {
        let viewer = workspace_viewer(ctx, &input.workspace_id).await?;
        let row = repo::delete(ctx.db(), &viewer, &input.id, &input.workspace_id)
            .await
            .gql()?;
        ctx.bus().emit(
            "taskLikeDeleted",
            &input.workspace_id,
            &input.request_id,
            &row.id,
            &row,
        );
        Ok(TaskLike(row))
    }
}

#[derive(Default)]
pub struct TaskLikeSubscription;

#[Subscription]
impl TaskLikeSubscription {
    async fn task_like_created(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = TaskLike> + use<>> {
        workspace_viewer(ctx, &workspace_id).await?;
        Ok(subscribe::<models::TaskLike>(
            ctx.bus(),
            "taskLikeCreated",
            Scope::Workspace(&workspace_id),
            request_id,
        )
        .map(TaskLike))
    }

    async fn task_like_deleted(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = TaskLike> + use<>> {
        workspace_viewer(ctx, &workspace_id).await?;
        Ok(subscribe::<models::TaskLike>(
            ctx.bus(),
            "taskLikeDeleted",
            Scope::Workspace(&workspace_id),
            request_id,
        )
        .map(TaskLike))
    }
}
