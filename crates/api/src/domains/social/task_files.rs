//! Task files. Planio notifies `taskFileUpdated(id:)` subscribers of the
//! updated file (skipping the same `requestId`). Uploading bytes is not a
//! GraphQL operation: see `planio_core::repo::social::files`.
//!
//! `deleteTaskFile` / `undeleteTaskFile`: the uploader, the task's assignee or
//! its creator may delete a file; the bytes are kept for a day so Undo works.
//! The workspace-scoped `taskFileCreated` (createTaskFile, uploads and
//! undeleteTaskFile) and `taskFileDeleted` subscriptions keep open task
//! details in sync.

use async_graphql::{Context, ID, InputObject, Object, Subscription};
use futures::{Stream, StreamExt};
use planio_core::{
    models,
    repo::social::{self as social_repo, task_files as repo},
};

use super::workspace_viewer;
use crate::{
    context::{CtxExt, GqlResult},
    generated::objects::TaskFile,
    scalars::Time,
    subscription::{Scope, subscribe},
};

/// Topic of `taskFileCreated` (also emitted by the server's upload endpoint).
pub const TASK_FILE_CREATED: &str = "taskFileCreated";
/// Topic of `taskFileDeleted`.
pub const TASK_FILE_DELETED: &str = "taskFileDeleted";

#[derive(InputObject)]
pub struct CreateTaskFileInput {
    pub name: String,
    pub src: String,
    pub task_id: ID,
    pub project_id: ID,
    pub task_feed_id: ID,
    pub file_type_id: ID,
    pub attached: bool,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct UpdateTaskFileInput {
    pub id: ID,
    pub name: Option<String>,
    pub src: Option<String>,
    pub task_id: Option<ID>,
    pub project_id: Option<ID>,
    pub task_feed_id: Option<ID>,
    pub file_type_id: Option<ID>,
    pub attached: Option<bool>,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct DeleteTaskFileInput {
    pub id: ID,
    pub workspace_id: ID,
    pub request_id: String,
}

/// The row returned by `deleteTaskFile`, to restore it.
#[derive(InputObject)]
pub struct UndeleteTaskFileInput {
    pub id: ID,
    pub name: String,
    pub src: String,
    pub task_id: ID,
    pub project_id: ID,
    pub task_feed_id: ID,
    pub file_type_id: ID,
    pub attached: bool,
    pub created_at: Time,
    pub updated_at: Time,
    pub workspace_id: ID,
    pub request_id: String,
}

#[derive(Default)]
pub struct TaskFileMutation;

#[Object]
impl TaskFileMutation {
    async fn create_task_file(
        &self,
        ctx: &Context<'_>,
        input: CreateTaskFileInput,
    ) -> async_graphql::Result<TaskFile> {
        let viewer = ctx.viewer_id()?;
        let (row, workspace) = repo::create(
            ctx.db(),
            &viewer,
            repo::CreateTaskFile {
                name: input.name,
                src: input.src,
                task_id: input.task_id.0,
                project_id: input.project_id.0,
                task_feed_id: input.task_feed_id.0,
                file_type_id: input.file_type_id.0,
                attached: input.attached,
            },
        )
        .await
        .gql()?;
        ctx.bus().emit(
            TASK_FILE_CREATED,
            &workspace,
            &input.request_id,
            &row.id,
            &row,
        );
        Ok(TaskFile(row))
    }

    async fn update_task_file(
        &self,
        ctx: &Context<'_>,
        input: UpdateTaskFileInput,
    ) -> async_graphql::Result<TaskFile> {
        let viewer = ctx.viewer_id()?;
        let (row, workspace) = repo::update(
            ctx.db(),
            &viewer,
            repo::UpdateTaskFile {
                id: input.id.0,
                name: input.name,
                src: input.src,
                task_id: input.task_id.map(|i| i.0),
                project_id: input.project_id.map(|i| i.0),
                task_feed_id: input.task_feed_id.map(|i| i.0),
                file_type_id: input.file_type_id.map(|i| i.0),
                attached: input.attached,
            },
        )
        .await
        .gql()?;
        ctx.bus().emit(
            "taskFileUpdated",
            &workspace,
            &input.request_id,
            &row.id,
            &row,
        );
        Ok(TaskFile(row))
    }

    /// Delete a file (Planio). Returns the removed row, which the client keeps
    /// for `undeleteTaskFile`.
    async fn delete_task_file(
        &self,
        ctx: &Context<'_>,
        input: DeleteTaskFileInput,
    ) -> async_graphql::Result<TaskFile> {
        let viewer = workspace_viewer(ctx, &input.workspace_id).await?;
        let row = repo::delete(ctx.db(), &viewer, &input.id, &input.workspace_id)
            .await
            .gql()?;
        ctx.bus().emit(
            TASK_FILE_DELETED,
            &input.workspace_id,
            &input.request_id,
            &row.id,
            &row,
        );
        Ok(TaskFile(row))
    }

    /// Restore a file removed by `deleteTaskFile` with its id and timestamps (Planio).
    async fn undelete_task_file(
        &self,
        ctx: &Context<'_>,
        input: UndeleteTaskFileInput,
    ) -> async_graphql::Result<TaskFile> {
        let viewer = workspace_viewer(ctx, &input.workspace_id).await?;
        let file = models::TaskFile {
            id: input.id.0,
            name: input.name,
            src: input.src,
            attached: input.attached,
            created_at: input.created_at.0,
            updated_at: input.updated_at.0,
            file_type_id: input.file_type_id.0,
            project_id: input.project_id.0,
            task_id: input.task_id.0,
            task_feed_id: input.task_feed_id.0,
        };
        let row = repo::undelete(ctx.db(), &viewer, &input.workspace_id, file)
            .await
            .gql()?;
        ctx.bus().emit(
            TASK_FILE_CREATED,
            &input.workspace_id,
            &input.request_id,
            &row.id,
            &row,
        );
        Ok(TaskFile(row))
    }
}

#[derive(Default)]
pub struct TaskFileSubscription;

#[Subscription]
impl TaskFileSubscription {
    async fn task_file_updated(
        &self,
        ctx: &Context<'_>,
        id: ID,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = TaskFile> + use<>> {
        let viewer = ctx.viewer_id()?;
        social_repo::viewer_task_file_workspace(ctx.db(), &viewer, &id)
            .await
            .gql()?;
        Ok(
            subscribe::<models::TaskFile>(
                ctx.bus(),
                "taskFileUpdated",
                Scope::Key(&id),
                request_id,
            )
            .map(TaskFile),
        )
    }

    /// A file was attached in the workspace: created, uploaded or restored (Planio).
    async fn task_file_created(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = TaskFile> + use<>> {
        workspace_viewer(ctx, &workspace_id).await?;
        Ok(subscribe::<models::TaskFile>(
            ctx.bus(),
            TASK_FILE_CREATED,
            Scope::Workspace(&workspace_id),
            request_id,
        )
        .map(TaskFile))
    }

    /// A file was deleted in the workspace (Planio).
    async fn task_file_deleted(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = TaskFile> + use<>> {
        workspace_viewer(ctx, &workspace_id).await?;
        Ok(subscribe::<models::TaskFile>(
            ctx.bus(),
            TASK_FILE_DELETED,
            Scope::Workspace(&workspace_id),
            request_id,
        )
        .map(TaskFile))
    }
}
