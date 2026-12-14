//! Favorite projects and workspaces. `favoriteProject(s)` / `favoriteWorkspace(s)`
//! (`where:` / connection queries) are generated; this adds the id lists,
//! the mutations and the subscriptions. All of them act on the viewer's own
//! favorites only (`teammateId` must be the viewer).

use async_graphql::{Context, ID, InputObject, Object, Subscription};
use futures::{Stream, StreamExt};
use planio_core::{
    models,
    repo::workspace::{ensure_self, favorites as repo},
};

use crate::{
    context::{CtxExt, GqlResult},
    generated::objects::{FavoriteProject, FavoriteWorkspace},
    subscription::{Scope, subscribe},
};

#[derive(InputObject)]
pub struct CreateFavoriteProjectInput {
    pub project_id: ID,
    pub teammate_id: ID,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct DeleteFavoriteProjectInput {
    pub project_id: ID,
    pub teammate_id: ID,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct CreateFavoriteWorkspaceInput {
    pub workspace_id: ID,
    pub teammate_id: ID,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct DeleteFavoriteWorkspaceInput {
    pub workspace_id: ID,
    pub teammate_id: ID,
    pub request_id: String,
}

fn ids(v: Vec<String>) -> Vec<ID> {
    v.into_iter().map(ID).collect()
}

#[derive(Default)]
pub struct FavoritesQuery;

#[Object]
impl FavoritesQuery {
    async fn favorite_project_ids(
        &self,
        ctx: &Context<'_>,
        teammate_id: ID,
    ) -> async_graphql::Result<Vec<ID>> {
        let viewer = ctx.viewer_id()?;
        ensure_self(&viewer, &teammate_id).gql()?;
        Ok(ids(repo::favorite_project_ids(ctx.db(), &teammate_id)
            .await
            .gql()?))
    }

    async fn favorite_workspace_ids(
        &self,
        ctx: &Context<'_>,
        teammate_id: ID,
        workspace_id: Option<ID>,
    ) -> async_graphql::Result<Vec<ID>> {
        let viewer = ctx.viewer_id()?;
        ensure_self(&viewer, &teammate_id).gql()?;
        Ok(ids(repo::favorite_workspace_ids(
            ctx.db(),
            &teammate_id,
            workspace_id.as_ref().map(|w| w.as_str()),
        )
        .await
        .gql()?))
    }
}

#[derive(Default)]
pub struct FavoritesMutation;

#[Object]
impl FavoritesMutation {
    async fn create_favorite_project(
        &self,
        ctx: &Context<'_>,
        input: CreateFavoriteProjectInput,
    ) -> async_graphql::Result<FavoriteProject> {
        let viewer = ctx.viewer_id()?;
        let (row, ids) =
            repo::create_favorite_project(ctx.db(), &viewer, &input.project_id, &input.teammate_id)
                .await
                .gql()?;
        let bus = ctx.bus();
        // `favoriteProjectCreated` goes to the teammate's other tabs.
        bus.emit(
            "favoriteProjectCreated",
            "",
            &input.request_id,
            &row.teammate_id,
            &row,
        );
        bus.emit(
            "favoriteProjectIdsUpdated",
            "",
            &input.request_id,
            &row.teammate_id,
            &ids,
        );
        Ok(FavoriteProject(row))
    }

    async fn delete_favorite_project(
        &self,
        ctx: &Context<'_>,
        input: DeleteFavoriteProjectInput,
    ) -> async_graphql::Result<FavoriteProject> {
        let viewer = ctx.viewer_id()?;
        let (row, ids) =
            repo::delete_favorite_project(ctx.db(), &viewer, &input.project_id, &input.teammate_id)
                .await
                .gql()?;
        ctx.bus().emit(
            "favoriteProjectIdsUpdated",
            "",
            &input.request_id,
            &row.teammate_id,
            &ids,
        );
        Ok(FavoriteProject(row))
    }

    async fn create_favorite_workspace(
        &self,
        ctx: &Context<'_>,
        input: CreateFavoriteWorkspaceInput,
    ) -> async_graphql::Result<FavoriteWorkspace> {
        let viewer = ctx.viewer_id()?;
        let (row, ids) = repo::create_favorite_workspace(
            ctx.db(),
            &viewer,
            &input.workspace_id,
            &input.teammate_id,
        )
        .await
        .gql()?;
        ctx.bus().emit(
            "favoriteWorkspaceIdsUpdated",
            &row.workspace_id,
            &input.request_id,
            &row.teammate_id,
            &ids,
        );
        Ok(FavoriteWorkspace(row))
    }

    async fn delete_favorite_workspace(
        &self,
        ctx: &Context<'_>,
        input: DeleteFavoriteWorkspaceInput,
    ) -> async_graphql::Result<FavoriteWorkspace> {
        let viewer = ctx.viewer_id()?;
        let (row, ids) = repo::delete_favorite_workspace(
            ctx.db(),
            &viewer,
            &input.workspace_id,
            &input.teammate_id,
        )
        .await
        .gql()?;
        ctx.bus().emit(
            "favoriteWorkspaceIdsUpdated",
            &row.workspace_id,
            &input.request_id,
            &row.teammate_id,
            &ids,
        );
        Ok(FavoriteWorkspace(row))
    }
}

#[derive(Default)]
pub struct FavoritesSubscription;

#[Subscription]
impl FavoritesSubscription {
    async fn favorite_project_created(
        &self,
        ctx: &Context<'_>,
        teammate_id: ID,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = FavoriteProject> + use<>> {
        let viewer = ctx.viewer_id()?;
        ensure_self(&viewer, &teammate_id).gql()?;
        Ok(subscribe::<models::FavoriteProject>(
            ctx.bus(),
            "favoriteProjectCreated",
            Scope::Key(&teammate_id),
            request_id,
        )
        .map(FavoriteProject))
    }

    async fn favorite_project_ids_updated(
        &self,
        ctx: &Context<'_>,
        teammate_id: ID,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = Vec<ID>> + use<>> {
        let viewer = ctx.viewer_id()?;
        ensure_self(&viewer, &teammate_id).gql()?;
        Ok(subscribe::<Vec<String>>(
            ctx.bus(),
            "favoriteProjectIdsUpdated",
            Scope::Key(&teammate_id),
            request_id,
        )
        .map(ids))
    }

    async fn favorite_workspace_ids_updated(
        &self,
        ctx: &Context<'_>,
        teammate_id: ID,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = Vec<ID>> + use<>> {
        let viewer = ctx.viewer_id()?;
        ensure_self(&viewer, &teammate_id).gql()?;
        Ok(subscribe::<Vec<String>>(
            ctx.bus(),
            "favoriteWorkspaceIdsUpdated",
            Scope::Key(&teammate_id),
            request_id,
        )
        .map(ids))
    }
}
