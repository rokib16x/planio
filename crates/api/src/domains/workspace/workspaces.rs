//! `workspace`, `workspace_teammate` and `teammate` mutations and subscriptions.

use async_graphql::{Context, ID, InputObject, Object, Subscription};
use futures::{Stream, StreamExt};
use planio_core::{
    models,
    repo::{
        util::find,
        workspace::{ensure_member, workspaces as repo},
    },
};

use crate::{
    context::{CtxExt, GqlResult},
    generated::objects::{Teammate, Workspace, WorkspaceTeammate},
    scalars::Map,
    subscription::{Scope, subscribe},
};

#[derive(InputObject)]
pub struct CreateWorkspaceInput {
    pub name: String,
    pub created_by: ID,
    pub description: Option<Map>,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct UpdateWorkspaceInput {
    pub id: ID,
    pub name: Option<String>,
    pub created_by: Option<ID>,
    pub description: Option<Map>,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct CreateWorkspaceTeammateInput {
    pub workspace_id: ID,
    pub teammate_id: ID,
    pub role: String,
    pub is_owner: bool,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct UpdateWorkspaceTeammateInput {
    pub id: ID,
    pub workspace_id: Option<ID>,
    pub teammate_id: Option<ID>,
    pub role: Option<String>,
    pub is_owner: Option<bool>,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct CreateTeammateInput {
    pub name: String,
    pub image: String,
    pub email: String,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct UpdateTeammateInput {
    pub id: ID,
    pub name: Option<String>,
    pub image: Option<String>,
    pub email: Option<String>,
    pub request_id: String,
}

fn s(id: Option<ID>) -> Option<String> {
    id.map(|i| i.0)
}

#[derive(Default)]
pub struct WorkspacesMutation;

#[Object]
impl WorkspacesMutation {
    /// Also makes the creator the owner (Planio; see `repo::workspace::workspaces`).
    async fn create_workspace(
        &self,
        ctx: &Context<'_>,
        input: CreateWorkspaceInput,
    ) -> async_graphql::Result<Workspace> {
        let viewer = ctx.viewer_id()?;
        let row = repo::create_workspace(
            ctx.db(),
            &viewer,
            repo::CreateWorkspace {
                name: input.name,
                created_by: input.created_by.0,
                description: input.description.map(|m| m.0),
            },
        )
        .await
        .gql()?;
        Ok(Workspace(row))
    }

    async fn update_workspace(
        &self,
        ctx: &Context<'_>,
        input: UpdateWorkspaceInput,
    ) -> async_graphql::Result<Workspace> {
        let viewer = ctx.viewer_id()?;
        let row = repo::update_workspace(
            ctx.db(),
            &viewer,
            repo::UpdateWorkspace {
                id: input.id.0,
                name: input.name,
                created_by: s(input.created_by),
                description: input.description.map(|m| m.0),
            },
        )
        .await
        .gql()?;
        ctx.bus().emit(
            "workspaceUpdated",
            &row.id,
            &input.request_id,
            &row.id,
            &row,
        );
        Ok(Workspace(row))
    }

    async fn create_workspace_teammate(
        &self,
        ctx: &Context<'_>,
        input: CreateWorkspaceTeammateInput,
    ) -> async_graphql::Result<WorkspaceTeammate> {
        let viewer = ctx.viewer_id()?;
        let row = repo::create_workspace_teammate(
            ctx.db(),
            &viewer,
            repo::CreateWorkspaceTeammate {
                workspace_id: input.workspace_id.0,
                teammate_id: input.teammate_id.0,
                role: input.role,
                is_owner: input.is_owner,
            },
        )
        .await
        .gql()?;
        Ok(WorkspaceTeammate(row))
    }

    async fn update_workspace_teammate(
        &self,
        ctx: &Context<'_>,
        input: UpdateWorkspaceTeammateInput,
    ) -> async_graphql::Result<WorkspaceTeammate> {
        let viewer = ctx.viewer_id()?;
        let row = repo::update_workspace_teammate(
            ctx.db(),
            &viewer,
            repo::UpdateWorkspaceTeammate {
                id: input.id.0,
                workspace_id: s(input.workspace_id),
                teammate_id: s(input.teammate_id),
                role: input.role,
                is_owner: input.is_owner,
            },
        )
        .await
        .gql()?;
        ctx.bus().emit(
            "workspaceTeammateUpdated",
            &row.workspace_id,
            &input.request_id,
            &row.id,
            &row,
        );
        Ok(WorkspaceTeammate(row))
    }

    /// Creates a teammate without a password (Planio sign-up is `/api/auth`).
    async fn create_teammate(
        &self,
        ctx: &Context<'_>,
        input: CreateTeammateInput,
    ) -> async_graphql::Result<Teammate> {
        ctx.viewer_id()?;
        let row = repo::create_teammate(
            ctx.db(),
            repo::CreateTeammate {
                name: input.name,
                image: input.image,
                email: input.email,
            },
        )
        .await
        .gql()?;
        Ok(Teammate(row))
    }

    /// Only the viewer's own profile.
    async fn update_teammate(
        &self,
        ctx: &Context<'_>,
        input: UpdateTeammateInput,
    ) -> async_graphql::Result<Teammate> {
        let viewer = ctx.viewer_id()?;
        let row = repo::update_teammate(
            ctx.db(),
            &viewer,
            repo::UpdateTeammate {
                id: input.id.0,
                name: input.name,
                image: input.image,
                email: input.email,
            },
        )
        .await
        .gql()?;
        ctx.bus()
            .emit("teammateUpdated", "", &input.request_id, &row.id, &row);
        Ok(Teammate(row))
    }
}

#[derive(Default)]
pub struct WorkspacesSubscription;

#[Subscription]
impl WorkspacesSubscription {
    /// Members of the workspace only.
    async fn workspace_updated(
        &self,
        ctx: &Context<'_>,
        id: ID,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = Workspace> + use<>> {
        let viewer = ctx.viewer_id()?;
        ensure_member(ctx.db(), &viewer, &id).await.gql()?;
        Ok(subscribe::<models::Workspace>(
            ctx.bus(),
            "workspaceUpdated",
            Scope::Key(&id),
            request_id,
        )
        .map(Workspace))
    }

    /// Members of the membership's workspace only.
    async fn workspace_teammate_updated(
        &self,
        ctx: &Context<'_>,
        id: ID,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = WorkspaceTeammate> + use<>> {
        let viewer = ctx.viewer_id()?;
        let row = find::<models::WorkspaceTeammate>(ctx.db(), &id)
            .await
            .gql()?;
        ensure_member(ctx.db(), &viewer, &row.workspace_id)
            .await
            .gql()?;
        Ok(subscribe::<models::WorkspaceTeammate>(
            ctx.bus(),
            "workspaceTeammateUpdated",
            Scope::Key(&id),
            request_id,
        )
        .map(WorkspaceTeammate))
    }

    async fn teammate_updated(
        &self,
        ctx: &Context<'_>,
        id: ID,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = Teammate> + use<>> {
        ctx.viewer_id()?;
        Ok(
            subscribe::<models::Teammate>(
                ctx.bus(),
                "teammateUpdated",
                Scope::Key(&id),
                request_id,
            )
            .map(Teammate),
        )
    }
}
