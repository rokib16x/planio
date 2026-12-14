//! `project` and `project_teammate` mutations and subscriptions.

use async_graphql::{Context, ID, InputObject, Object, Subscription};
use futures::{Stream, StreamExt};
use planio_core::{
    models,
    repo::{
        util::find,
        workspace::{ensure_member, projects as repo},
    },
};

use crate::{
    context::{CtxExt, GqlResult},
    generated::objects::{Project, ProjectTeammate},
    scalars::{Map, Time},
    subscription::{Scope, subscribe},
};

#[derive(InputObject)]
pub struct CreateProjectInput {
    pub workspace_id: ID,
    pub project_base_color_id: Option<ID>,
    pub project_light_color_id: Option<ID>,
    pub project_icon_id: Option<ID>,
    pub created_by: ID,
    pub name: String,
    pub description: Option<Map>,
    pub description_title: Option<String>,
    pub due_date: Option<Time>,
    /// Private to the project's members (Planio addition).
    pub is_private: Option<bool>,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct UpdateProjectInput {
    pub id: ID,
    pub project_base_color_id: Option<ID>,
    pub project_light_color_id: Option<ID>,
    pub project_icon_id: Option<ID>,
    pub created_by: Option<ID>,
    pub name: Option<String>,
    pub description: Option<Map>,
    pub description_title: Option<String>,
    pub due_date: Option<Time>,
    pub request_id: String,
    pub workspace_id: ID,
    pub clear_due_date: Option<bool>,
}

#[derive(InputObject)]
pub struct CreateProjectTeammateInput {
    pub project_id: ID,
    pub teammate_id: ID,
    pub role: String,
    pub is_owner: bool,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct UpdateProjectTeammateInput {
    pub id: ID,
    pub project_id: Option<ID>,
    pub teammate_id: Option<ID>,
    pub role: Option<String>,
    pub is_owner: Option<bool>,
    pub request_id: String,
    pub workspace_id: ID,
}

#[derive(InputObject)]
pub struct UpdateProjectTeammateOwnerInput {
    pub teammate_id: ID,
    pub project_id: ID,
    pub request_id: String,
    pub workspace_id: ID,
}

fn s(id: Option<ID>) -> Option<String> {
    id.map(|i| i.0)
}

#[derive(Default)]
pub struct ProjectsMutation;

#[Object]
impl ProjectsMutation {
    /// Also creates the owner membership, list columns, list status and a
    /// first section (see `repo::workspace::projects::create_project`).
    async fn create_project(
        &self,
        ctx: &Context<'_>,
        input: CreateProjectInput,
    ) -> async_graphql::Result<Project> {
        let viewer = ctx.viewer_id()?;
        let row = repo::create_project(
            ctx.db(),
            &viewer,
            repo::CreateProject {
                workspace_id: input.workspace_id.0,
                project_base_color_id: s(input.project_base_color_id),
                project_light_color_id: s(input.project_light_color_id),
                project_icon_id: s(input.project_icon_id),
                created_by: input.created_by.0,
                name: input.name,
                description: input.description.map(|m| m.0),
                description_title: input.description_title,
                due_date: input.due_date.map(|t| t.0),
                is_private: input.is_private.unwrap_or(false),
            },
        )
        .await
        .gql()?;
        // Broadcast new projects so other tabs see them right away.
        ctx.bus().emit(
            "projectUpdated",
            &row.workspace_id,
            &input.request_id,
            "",
            &row,
        );
        Ok(Project(row))
    }

    async fn update_project(
        &self,
        ctx: &Context<'_>,
        input: UpdateProjectInput,
    ) -> async_graphql::Result<Project> {
        let viewer = ctx.viewer_id()?;
        let workspace_id = input.workspace_id.0.clone();
        let row = repo::update_project(
            ctx.db(),
            &viewer,
            repo::UpdateProject {
                id: input.id.0,
                project_base_color_id: s(input.project_base_color_id),
                project_light_color_id: s(input.project_light_color_id),
                project_icon_id: s(input.project_icon_id),
                created_by: s(input.created_by),
                name: input.name,
                description: input.description.map(|m| m.0),
                description_title: input.description_title,
                due_date: input.due_date.map(|t| t.0),
                workspace_id: input.workspace_id.0,
                clear_due_date: input.clear_due_date.unwrap_or(false),
            },
        )
        .await
        .gql()?;
        // `projectUpdated` subscribers are filtered by `input.workspaceId`.
        ctx.bus().emit(
            "projectUpdated",
            &workspace_id,
            &input.request_id,
            &row.id,
            &row,
        );
        Ok(Project(row))
    }

    async fn create_project_teammate(
        &self,
        ctx: &Context<'_>,
        input: CreateProjectTeammateInput,
    ) -> async_graphql::Result<ProjectTeammate> {
        let viewer = ctx.viewer_id()?;
        let row = repo::create_project_teammate(
            ctx.db(),
            &viewer,
            repo::CreateProjectTeammate {
                project_id: input.project_id.0,
                teammate_id: input.teammate_id.0,
                role: input.role,
                is_owner: input.is_owner,
            },
        )
        .await
        .gql()?;
        emit_project_changed(ctx, &row.project_id, &input.request_id).await?;
        Ok(ProjectTeammate(row))
    }

    async fn update_project_teammate(
        &self,
        ctx: &Context<'_>,
        input: UpdateProjectTeammateInput,
    ) -> async_graphql::Result<ProjectTeammate> {
        let viewer = ctx.viewer_id()?;
        let (row, workspace_id) = repo::update_project_teammate(
            ctx.db(),
            &viewer,
            repo::UpdateProjectTeammate {
                id: input.id.0,
                project_id: s(input.project_id),
                teammate_id: s(input.teammate_id),
                role: input.role,
                is_owner: input.is_owner,
            },
        )
        .await
        .gql()?;
        ctx.bus().emit(
            "projectTeammateUpdated",
            &workspace_id,
            &input.request_id,
            &row.id,
            &row,
        );
        Ok(ProjectTeammate(row))
    }

    /// Re-broadcasts the project (`projectUpdated`).
    async fn update_project_teammate_owner(
        &self,
        ctx: &Context<'_>,
        input: UpdateProjectTeammateOwnerInput,
    ) -> async_graphql::Result<ProjectTeammate> {
        let viewer = ctx.viewer_id()?;
        let row = repo::update_project_teammate_owner(
            ctx.db(),
            &viewer,
            &input.teammate_id,
            &input.project_id,
            &input.workspace_id,
        )
        .await
        .gql()?;
        emit_project_changed(ctx, &row.project_id, &input.request_id).await?;
        Ok(ProjectTeammate(row))
    }
}

/// Re-broadcast a project after its membership changed, so other clients
/// refresh its teammates.
async fn emit_project_changed(
    ctx: &Context<'_>,
    project_id: &str,
    request_id: &str,
) -> async_graphql::Result<()> {
    let project = find::<models::Project>(ctx.db(), project_id).await.gql()?;
    ctx.bus().emit(
        "projectUpdated",
        &project.workspace_id,
        request_id,
        "",
        &project,
    );
    Ok(())
}

#[derive(Default)]
pub struct ProjectsSubscription;

#[Subscription]
impl ProjectsSubscription {
    /// Members of the workspace only.
    async fn project_updated(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = Project> + use<>> {
        let viewer = ctx.viewer_id()?;
        ensure_member(ctx.db(), &viewer, &workspace_id)
            .await
            .gql()?;
        Ok(subscribe::<models::Project>(
            ctx.bus(),
            "projectUpdated",
            Scope::Workspace(&workspace_id),
            request_id,
        )
        .map(Project))
    }

    /// Members of the project's workspace only.
    async fn project_teammate_updated(
        &self,
        ctx: &Context<'_>,
        id: ID,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = ProjectTeammate> + use<>> {
        let viewer = ctx.viewer_id()?;
        let row = find::<models::ProjectTeammate>(ctx.db(), &id).await.gql()?;
        let project = find::<models::Project>(ctx.db(), &row.project_id)
            .await
            .gql()?;
        ensure_member(ctx.db(), &viewer, &project.workspace_id)
            .await
            .gql()?;
        Ok(subscribe::<models::ProjectTeammate>(
            ctx.bus(),
            "projectTeammateUpdated",
            Scope::Key(&id),
            request_id,
        )
        .map(ProjectTeammate))
    }
}
