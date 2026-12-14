//! Task collaborators. Planio notifies `taskCollaboratorCreated`,
//! `taskCollaboratorUpdated` and `taskCollaboratorDeleted` subscribers of the
//! input's workspace (skipping the same `requestId`).

use async_graphql::{Context, ID, InputObject, Object, Subscription};
use futures::{Stream, StreamExt};
use planio_core::{models, repo::social::collaborators as repo};

use super::workspace_viewer;
use crate::{
    context::{CtxExt, GqlResult},
    generated::objects::TaskCollaborator,
    subscription::{Scope, subscribe},
};

#[derive(InputObject)]
pub struct CreateTaskCollaboratorInput {
    pub task_id: ID,
    pub teammate_id: ID,
    pub workspace_id: ID,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct UpdateTaskCollaboratorInput {
    pub id: ID,
    pub task_id: Option<ID>,
    pub teammate_id: Option<ID>,
    pub workspace_id: ID,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct DeleteTaskCollaboratorInput {
    pub id: ID,
    pub workspace_id: ID,
    pub request_id: String,
}

#[derive(Default)]
pub struct TaskCollaboratorMutation;

#[Object]
impl TaskCollaboratorMutation {
    async fn create_task_collaborator(
        &self,
        ctx: &Context<'_>,
        input: CreateTaskCollaboratorInput,
    ) -> async_graphql::Result<TaskCollaborator> {
        let viewer = workspace_viewer(ctx, &input.workspace_id).await?;
        let row = repo::create(
            ctx.db(),
            &viewer,
            repo::CreateTaskCollaborator {
                task_id: input.task_id.0,
                teammate_id: input.teammate_id.0,
                workspace_id: input.workspace_id.0.clone(),
            },
        )
        .await
        .gql()?;
        ctx.bus().emit(
            "taskCollaboratorCreated",
            &input.workspace_id,
            &input.request_id,
            &row.id,
            &row,
        );
        Ok(TaskCollaborator(row))
    }

    async fn update_task_collaborator(
        &self,
        ctx: &Context<'_>,
        input: UpdateTaskCollaboratorInput,
    ) -> async_graphql::Result<TaskCollaborator> {
        let viewer = workspace_viewer(ctx, &input.workspace_id).await?;
        let row = repo::update(
            ctx.db(),
            &viewer,
            repo::UpdateTaskCollaborator {
                id: input.id.0,
                task_id: input.task_id.map(|i| i.0),
                teammate_id: input.teammate_id.map(|i| i.0),
                workspace_id: input.workspace_id.0.clone(),
            },
        )
        .await
        .gql()?;
        ctx.bus().emit(
            "taskCollaboratorUpdated",
            &input.workspace_id,
            &input.request_id,
            &row.id,
            &row,
        );
        Ok(TaskCollaborator(row))
    }

    async fn delete_task_collaborator(
        &self,
        ctx: &Context<'_>,
        input: DeleteTaskCollaboratorInput,
    ) -> async_graphql::Result<TaskCollaborator> {
        let viewer = workspace_viewer(ctx, &input.workspace_id).await?;
        let row = repo::delete(ctx.db(), &viewer, &input.id, &input.workspace_id)
            .await
            .gql()?;
        ctx.bus().emit(
            "taskCollaboratorDeleted",
            &input.workspace_id,
            &input.request_id,
            &row.id,
            &row,
        );
        Ok(TaskCollaborator(row))
    }
}

#[derive(Default)]
pub struct TaskCollaboratorSubscription;

#[Subscription]
impl TaskCollaboratorSubscription {
    async fn task_collaborator_updated(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = TaskCollaborator> + use<>> {
        workspace_viewer(ctx, &workspace_id).await?;
        Ok(stream(
            ctx,
            "taskCollaboratorUpdated",
            &workspace_id,
            request_id,
        ))
    }

    async fn task_collaborator_created(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = TaskCollaborator> + use<>> {
        workspace_viewer(ctx, &workspace_id).await?;
        Ok(stream(
            ctx,
            "taskCollaboratorCreated",
            &workspace_id,
            request_id,
        ))
    }

    async fn task_collaborator_deleted(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = TaskCollaborator> + use<>> {
        workspace_viewer(ctx, &workspace_id).await?;
        Ok(stream(
            ctx,
            "taskCollaboratorDeleted",
            &workspace_id,
            request_id,
        ))
    }
}

fn stream(
    ctx: &Context<'_>,
    topic: &'static str,
    workspace_id: &str,
    request_id: String,
) -> impl Stream<Item = TaskCollaborator> + use<> {
    subscribe::<models::TaskCollaborator>(
        ctx.bus(),
        topic,
        Scope::Workspace(workspace_id),
        request_id,
    )
    .map(TaskCollaborator)
}
