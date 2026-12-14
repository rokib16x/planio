//! `deleted_task`: the trash. `deletedTaskCreated` is filtered by workspace,
//! `deletedTaskUpdated` by the row id.

use async_graphql::{Context, ID, InputObject, Object, Subscription};
use futures::{Stream, StreamExt};
use planio_core::{
    models,
    repo::{tasks as repo, util::ensure_member},
};

use crate::{
    context::{CtxExt, GqlResult},
    generated::{objects::DeletedTask, queries::fetch_by_id},
    subscription::{Scope, subscribe},
};

#[derive(InputObject)]
pub struct CreateDeletedTaskInput {
    pub task_id: ID,
    pub workspace_id: ID,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct UpdateDeletedTaskInput {
    pub id: ID,
    pub task_id: Option<ID>,
    pub workspace_id: Option<ID>,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct UndeleteDeletedTaskInput {
    pub task_id: ID,
    pub request_id: String,
}

/// The viewer must belong to the workspace of the trash row `id`.
async fn ensure_deleted_task_access(
    ctx: &Context<'_>,
    viewer: &str,
    id: &str,
) -> async_graphql::Result<()> {
    let row = fetch_by_id::<models::DeletedTask>(ctx.db(), id, viewer)
        .await?
        .ok_or_else(|| {
            crate::context::gql_error(planio_core::Error::NotFound(format!("deleted_tasks {id}")))
        })?;
    ensure_member(ctx.db(), viewer, &row.workspace_id)
        .await
        .gql()
}

#[derive(Default)]
pub struct DeletedTaskMutation;

#[Object]
impl DeletedTaskMutation {
    async fn create_deleted_task(
        &self,
        ctx: &Context<'_>,
        input: CreateDeletedTaskInput,
    ) -> async_graphql::Result<DeletedTask> {
        let viewer = ctx.viewer_id()?;
        let db = ctx.db();
        repo::ensure_task_access(db, &viewer, &input.task_id, &input.workspace_id)
            .await
            .gql()?;
        let row = repo::create_deleted_task(db, &input.task_id, &input.workspace_id)
            .await
            .gql()?;
        ctx.bus().emit(
            "deletedTaskCreated",
            &row.workspace_id,
            &input.request_id,
            "",
            &row,
        );
        Ok(DeletedTask(row))
    }

    async fn update_deleted_task(
        &self,
        ctx: &Context<'_>,
        input: UpdateDeletedTaskInput,
    ) -> async_graphql::Result<DeletedTask> {
        let viewer = ctx.viewer_id()?;
        let db = ctx.db();
        ensure_deleted_task_access(ctx, &viewer, &input.id).await?;
        if let Some(ws) = &input.workspace_id {
            ensure_member(db, &viewer, ws).await.gql()?;
        }
        let row = repo::update_deleted_task(
            db,
            &input.id,
            input.task_id.as_ref().map(|v| v.as_str()),
            input.workspace_id.as_ref().map(|v| v.as_str()),
        )
        .await
        .gql()?;
        ctx.bus().emit(
            "deletedTaskUpdated",
            &row.workspace_id,
            &input.request_id,
            &row.id,
            &row,
        );
        Ok(DeletedTask(row))
    }

    /// Not broadcast.
    async fn undelete_deleted_task(
        &self,
        ctx: &Context<'_>,
        input: UndeleteDeletedTaskInput,
    ) -> async_graphql::Result<Vec<DeletedTask>> {
        let viewer = ctx.viewer_id()?;
        let db = ctx.db();
        for row in repo::deleted_tasks_of_task(db, &input.task_id)
            .await
            .gql()?
        {
            ensure_member(db, &viewer, &row.workspace_id).await.gql()?;
        }
        let rows = repo::undelete_deleted_task(db, &input.task_id)
            .await
            .gql()?;
        Ok(rows.into_iter().map(DeletedTask).collect())
    }
}

#[derive(Default)]
pub struct DeletedTaskSubscription;

#[Subscription]
impl DeletedTaskSubscription {
    async fn deleted_task_updated(
        &self,
        ctx: &Context<'_>,
        id: ID,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = DeletedTask> + use<>> {
        ensure_deleted_task_access(ctx, &ctx.viewer_id()?, &id).await?;
        Ok(subscribe::<models::DeletedTask>(
            ctx.bus(),
            "deletedTaskUpdated",
            Scope::Key(&id),
            request_id,
        )
        .map(DeletedTask))
    }

    async fn deleted_task_created(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = DeletedTask> + use<>> {
        ensure_member(ctx.db(), &ctx.viewer_id()?, &workspace_id)
            .await
            .gql()?;
        Ok(subscribe::<models::DeletedTask>(
            ctx.bus(),
            "deletedTaskCreated",
            Scope::Workspace(&workspace_id),
            request_id,
        )
        .map(DeletedTask))
    }
}
