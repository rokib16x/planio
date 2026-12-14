//! `project_task`: tasks in projects; subscriptions filtered by workspace.

use async_graphql::{Context, ID, InputObject, Object, Subscription};
use futures::{Stream, StreamExt};
use planio_core::{
    models,
    repo::{tasks as repo, util::ensure_member},
};

use crate::{
    context::{CtxExt, GqlResult, gql_error},
    generated::objects::ProjectTask,
    subscription::{Scope, subscribe},
};

#[derive(InputObject)]
pub struct CreateProjectTaskInput {
    pub project_id: ID,
    pub project_task_section_id: ID,
    pub created_by: ID,
    pub workspace_id: ID,
    pub task_parent_id: Option<ID>,
    pub request_id: String,
}

#[derive(InputObject)]
#[graphql(name = "CreateProjectTaskByTaskIDInput")]
pub struct CreateProjectTaskByTaskIdInput {
    pub project_id: ID,
    pub task_id: ID,
    pub workspace_id: ID,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct UpdateProjectTaskInput {
    pub id: ID,
    pub workspace_id: ID,
    pub task_id: Option<ID>,
    pub project_id: Option<ID>,
    pub project_task_section_id: Option<ID>,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct DeleteProjectTaskInput {
    pub id: ID,
    pub workspace_id: ID,
    pub request_id: String,
}

async fn ensure_project_task(
    ctx: &Context<'_>,
    viewer: &str,
    id: &str,
    workspace_id: &str,
) -> async_graphql::Result<()> {
    ensure_member(ctx.db(), viewer, workspace_id).await.gql()?;
    let ws = repo::project_task_workspace_id(ctx.db(), id).await.gql()?;
    if ws == workspace_id {
        Ok(())
    } else {
        Err(gql_error(planio_core::Error::Forbidden))
    }
}

/// The section must belong to the project.
async fn ensure_section_in_project(
    ctx: &Context<'_>,
    section_id: &str,
    project_id: &str,
) -> async_graphql::Result<()> {
    let project: Option<String> =
        sqlx::query_scalar("SELECT project_id FROM project_task_sections WHERE id = $1")
            .bind(section_id)
            .fetch_optional(ctx.db())
            .await
            .gql()?;
    match project {
        Some(p) if p == project_id => Ok(()),
        _ => Err(gql_error(planio_core::Error::Forbidden)),
    }
}

#[derive(Default)]
pub struct ProjectTaskMutation;

#[Object]
impl ProjectTaskMutation {
    async fn create_project_task(
        &self,
        ctx: &Context<'_>,
        input: CreateProjectTaskInput,
    ) -> async_graphql::Result<ProjectTask> {
        let viewer = ctx.viewer_id()?;
        let db = ctx.db();
        ensure_member(db, &viewer, &input.workspace_id)
            .await
            .gql()?;
        repo::ensure_project_in_workspace(db, &input.project_id, &input.workspace_id)
            .await
            .gql()?;
        planio_core::repo::planning::ensure_project_writable(db, &viewer, &input.project_id)
            .await
            .gql()?;
        // Created as the viewer, in a section of this project, under a parent
        // they may change (security review).
        if input.created_by.as_str() != viewer {
            return Err(gql_error(planio_core::Error::Forbidden));
        }
        ensure_section_in_project(ctx, &input.project_task_section_id, &input.project_id).await?;
        if let Some(parent) = &input.task_parent_id {
            repo::ensure_task_access(db, &viewer, parent, &input.workspace_id)
                .await
                .gql()?;
        }
        let row = repo::create_project_task(
            db,
            &input.project_id,
            &input.project_task_section_id,
            &input.created_by,
            input.task_parent_id.as_ref().map(|v| v.as_str()),
        )
        .await
        .gql()?;
        ctx.bus().emit(
            "projectTaskCreated",
            &input.workspace_id,
            &input.request_id,
            "",
            &row,
        );
        Ok(ProjectTask(row))
    }

    async fn create_project_task_by_task_id(
        &self,
        ctx: &Context<'_>,
        input: CreateProjectTaskByTaskIdInput,
    ) -> async_graphql::Result<ProjectTask> {
        let viewer = ctx.viewer_id()?;
        let db = ctx.db();
        repo::ensure_task_access(db, &viewer, &input.task_id, &input.workspace_id)
            .await
            .gql()?;
        repo::ensure_project_in_workspace(db, &input.project_id, &input.workspace_id)
            .await
            .gql()?;
        planio_core::repo::planning::ensure_project_writable(db, &viewer, &input.project_id)
            .await
            .gql()?;
        let row = repo::create_project_task_by_task_id(db, &input.project_id, &input.task_id)
            .await
            .gql()?;
        ctx.bus().emit(
            "projectTaskCreatedByTaskId",
            &input.workspace_id,
            &input.request_id,
            "",
            &row,
        );
        Ok(ProjectTask(row))
    }

    async fn update_project_task(
        &self,
        ctx: &Context<'_>,
        input: UpdateProjectTaskInput,
    ) -> async_graphql::Result<ProjectTask> {
        let viewer = ctx.viewer_id()?;
        let db = ctx.db();
        ensure_project_task(ctx, &viewer, &input.id, &input.workspace_id).await?;
        // The row's project (current and new) must be writable for the viewer,
        // a new task theirs to change, and the section in the target project.
        let (current_project, current_task): (String, String) =
            sqlx::query_as("SELECT project_id, task_id FROM project_tasks WHERE id = $1")
                .bind(input.id.as_str())
                .fetch_one(db)
                .await
                .gql()?;
        planio_core::repo::planning::ensure_project_writable(db, &viewer, &current_project)
            .await
            .gql()?;
        if let Some(project_id) = &input.project_id {
            repo::ensure_project_in_workspace(db, project_id, &input.workspace_id)
                .await
                .gql()?;
            planio_core::repo::planning::ensure_project_writable(db, &viewer, project_id)
                .await
                .gql()?;
        }
        if let Some(task_id) = input
            .task_id
            .as_ref()
            .filter(|t| t.as_str() != current_task)
        {
            repo::ensure_task_access(db, &viewer, task_id, &input.workspace_id)
                .await
                .gql()?;
        }
        if let Some(section) = &input.project_task_section_id {
            let project = input.project_id.as_deref().unwrap_or(&current_project);
            ensure_section_in_project(ctx, section, project).await?;
        }
        let row = repo::update_project_task(
            db,
            &input.id,
            input.task_id.as_ref().map(|v| v.as_str()),
            input.project_id.as_ref().map(|v| v.as_str()),
            input.project_task_section_id.as_ref().map(|v| v.as_str()),
        )
        .await
        .gql()?;
        ctx.bus().emit(
            "projectTaskUpdated",
            &input.workspace_id,
            &input.request_id,
            "",
            &row,
        );
        Ok(ProjectTask(row))
    }

    async fn delete_project_task(
        &self,
        ctx: &Context<'_>,
        input: DeleteProjectTaskInput,
    ) -> async_graphql::Result<ProjectTask> {
        let viewer = ctx.viewer_id()?;
        ensure_project_task(ctx, &viewer, &input.id, &input.workspace_id).await?;
        let row = repo::delete_project_task(ctx.db(), &input.id).await.gql()?;
        ctx.bus().emit(
            "projectTaskDeleted",
            &input.workspace_id,
            &input.request_id,
            "",
            &row,
        );
        Ok(ProjectTask(row))
    }
}

#[derive(Default)]
pub struct ProjectTaskSubscription;

impl ProjectTaskSubscription {
    async fn stream(
        ctx: &Context<'_>,
        topic: &'static str,
        workspace_id: &str,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = ProjectTask> + use<>> {
        ensure_member(ctx.db(), &ctx.viewer_id()?, workspace_id)
            .await
            .gql()?;
        Ok(subscribe::<models::ProjectTask>(
            ctx.bus(),
            topic,
            Scope::Workspace(workspace_id),
            request_id,
        )
        .map(ProjectTask))
    }
}

#[Subscription]
impl ProjectTaskSubscription {
    async fn project_task_updated(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = ProjectTask> + use<>> {
        Self::stream(ctx, "projectTaskUpdated", &workspace_id, request_id).await
    }

    async fn project_task_created(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = ProjectTask> + use<>> {
        Self::stream(ctx, "projectTaskCreated", &workspace_id, request_id).await
    }

    async fn project_task_created_by_task_id(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = ProjectTask> + use<>> {
        Self::stream(ctx, "projectTaskCreatedByTaskId", &workspace_id, request_id).await
    }

    async fn project_task_deleted(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = ProjectTask> + use<>> {
        Self::stream(ctx, "projectTaskDeleted", &workspace_id, request_id).await
    }
}
