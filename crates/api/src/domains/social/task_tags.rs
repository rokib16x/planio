//! Tags on tasks. Planio notifies `taskTagCreated` / `taskTagDeleted`
//! subscribers of the input's workspace (skipping the same `requestId`), and
//! publishes the task's full tag list to `taskTagsUpdated(taskId:)` after
//! every create, update and delete, keyed by task id.

use async_graphql::{Context, ID, InputObject, Object, Subscription};
use futures::{Stream, StreamExt};
use planio_core::{
    models,
    repo::social::{self as social_repo, task_tags as repo},
};

use super::workspace_viewer;
use crate::{
    context::{CtxExt, GqlResult},
    generated::objects::TaskTag,
    subscription::{Scope, subscribe},
};

#[derive(InputObject)]
pub struct CreateTaskTagInput {
    pub task_id: ID,
    pub tag_id: ID,
    pub workspace_id: ID,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct UpdateTaskTagInput {
    pub id: ID,
    pub task_id: Option<ID>,
    pub tag_id: Option<ID>,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct DeleteTaskTagInput {
    pub id: ID,
    pub workspace_id: ID,
    pub request_id: String,
}

fn emit_tags_updated(ctx: &Context<'_>, change: &repo::TaskTagChange, request_id: &str) {
    ctx.bus().emit(
        "taskTagsUpdated",
        &change.workspace_id,
        request_id,
        &change.task_tag.task_id,
        &change.task_tags,
    );
}

#[derive(Default)]
pub struct TaskTagMutation;

#[Object]
impl TaskTagMutation {
    async fn create_task_tag(
        &self,
        ctx: &Context<'_>,
        input: CreateTaskTagInput,
    ) -> async_graphql::Result<TaskTag> {
        let viewer = workspace_viewer(ctx, &input.workspace_id).await?;
        let change = repo::create(
            ctx.db(),
            &viewer,
            repo::CreateTaskTag {
                task_id: input.task_id.0,
                tag_id: input.tag_id.0,
                workspace_id: input.workspace_id.0.clone(),
            },
        )
        .await
        .gql()?;
        let row = &change.task_tag;
        ctx.bus().emit(
            "taskTagCreated",
            &input.workspace_id,
            &input.request_id,
            &row.id,
            row,
        );
        emit_tags_updated(ctx, &change, &input.request_id);
        Ok(TaskTag(change.task_tag))
    }

    async fn update_task_tag(
        &self,
        ctx: &Context<'_>,
        input: UpdateTaskTagInput,
    ) -> async_graphql::Result<TaskTag> {
        let viewer = ctx.viewer_id()?;
        let change = repo::update(
            ctx.db(),
            &viewer,
            repo::UpdateTaskTag {
                id: input.id.0,
                task_id: input.task_id.map(|i| i.0),
                tag_id: input.tag_id.map(|i| i.0),
            },
        )
        .await
        .gql()?;
        emit_tags_updated(ctx, &change, &input.request_id);
        Ok(TaskTag(change.task_tag))
    }

    async fn delete_task_tag(
        &self,
        ctx: &Context<'_>,
        input: DeleteTaskTagInput,
    ) -> async_graphql::Result<TaskTag> {
        let viewer = workspace_viewer(ctx, &input.workspace_id).await?;
        let change = repo::delete(ctx.db(), &viewer, &input.id, &input.workspace_id)
            .await
            .gql()?;
        let row = &change.task_tag;
        ctx.bus().emit(
            "taskTagDeleted",
            &input.workspace_id,
            &input.request_id,
            &row.id,
            row,
        );
        emit_tags_updated(ctx, &change, &input.request_id);
        Ok(TaskTag(change.task_tag))
    }
}

#[derive(Default)]
pub struct TaskTagSubscription;

#[Subscription]
impl TaskTagSubscription {
    async fn task_tags_updated(
        &self,
        ctx: &Context<'_>,
        task_id: ID,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = Vec<TaskTag>> + use<>> {
        let viewer = ctx.viewer_id()?;
        social_repo::viewer_task_workspace(ctx.db(), &viewer, &task_id)
            .await
            .gql()?;
        Ok(subscribe::<Vec<models::TaskTag>>(
            ctx.bus(),
            "taskTagsUpdated",
            Scope::Key(&task_id),
            request_id,
        )
        .map(|rows| rows.into_iter().map(TaskTag).collect()))
    }

    async fn task_tag_created(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = TaskTag> + use<>> {
        workspace_viewer(ctx, &workspace_id).await?;
        Ok(subscribe::<models::TaskTag>(
            ctx.bus(),
            "taskTagCreated",
            Scope::Workspace(&workspace_id),
            request_id,
        )
        .map(TaskTag))
    }

    async fn task_tag_deleted(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = TaskTag> + use<>> {
        workspace_viewer(ctx, &workspace_id).await?;
        Ok(subscribe::<models::TaskTag>(
            ctx.bus(),
            "taskTagDeleted",
            Scope::Workspace(&workspace_id),
            request_id,
        )
        .map(TaskTag))
    }
}
