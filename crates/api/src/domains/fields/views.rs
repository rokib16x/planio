//! Saved views.

use async_graphql::{Context, ID, InputObject, Object};
use planio_core::{
    models::fields::ViewConfig,
    repo::fields::views::{self as repo, ViewScope},
};

use super::{
    SAVED_VIEWS_CHANGED,
    types::{SavedView, SavedViewsChange},
};
use crate::{
    context::{CtxExt, GqlResult, gql_error},
    scalars::Map,
};

fn scope(project_id: Option<ID>, workspace_id: &ID) -> ViewScope {
    match project_id {
        Some(p) => ViewScope::Project(p.0),
        None => ViewScope::MyTasks {
            workspace_id: workspace_id.0.clone(),
        },
    }
}

fn config(m: &Map) -> async_graphql::Result<ViewConfig> {
    serde_json::from_value(m.0.clone()).map_err(|e| {
        gql_error(planio_core::Error::Invalid(format!(
            "the view config doesn't match: {e}"
        )))
    })
}

fn emit(ctx: &Context<'_>, v: &repo::SavedView, request_id: &str, everyone: bool) {
    ctx.bus().emit(
        SAVED_VIEWS_CHANGED,
        &v.workspace_id,
        request_id,
        &v.teammate_id,
        &ViewEvent {
            change: SavedViewsChange {
                workspace_id: ID(v.workspace_id.clone()),
                project_id: v.project_id.clone().map(ID),
                view_id: ID(v.id.clone()),
            },
            owner_id: v.teammate_id.clone(),
            // Personal views only reach their owner; a view that was just
            // unshared still tells the others to drop it.
            shared: everyone,
        },
    );
}

/// The bus payload of `savedViewsChanged`.
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ViewEvent {
    pub change: SavedViewsChange,
    pub owner_id: String,
    pub shared: bool,
}

#[derive(Default)]
pub struct SavedViewsQuery;

#[Object]
impl SavedViewsQuery {
    /// Views of a project (`projectId`: shared ones and the viewer's own) or
    /// of the viewer's My Tasks (no `projectId`).
    async fn saved_views(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
        project_id: Option<ID>,
    ) -> async_graphql::Result<Vec<SavedView>> {
        let viewer = ctx.viewer_id()?;
        let rows = repo::list_views(ctx.db(), &viewer, &scope(project_id, &workspace_id))
            .await
            .gql()?;
        Ok(rows.into_iter().map(Into::into).collect())
    }

    /// One view (null when it doesn't exist or the viewer may not see it).
    async fn saved_view(
        &self,
        ctx: &Context<'_>,
        id: ID,
    ) -> async_graphql::Result<Option<SavedView>> {
        let viewer = ctx.viewer_id()?;
        Ok(repo::visible_view(ctx.db(), &viewer, &id)
            .await
            .ok()
            .map(Into::into))
    }

    /// The default view of a project (applied when it opens on that view
    /// type) or of the viewer's My Tasks.
    async fn default_saved_view(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
        project_id: Option<ID>,
    ) -> async_graphql::Result<Option<SavedView>> {
        let viewer = ctx.viewer_id()?;
        Ok(
            repo::default_view(ctx.db(), &viewer, &scope(project_id, &workspace_id))
                .await
                .gql()?
                .map(Into::into),
        )
    }
}

#[derive(InputObject)]
pub struct CreateSavedViewInput {
    pub workspace_id: ID,
    /// Omit for a My Tasks view.
    pub project_id: Option<ID>,
    pub name: String,
    /// `list`, `board`, `calendar` or `timeline`.
    pub view_kind: String,
    /// Share with everyone who can see the project (needs write access).
    #[graphql(default)]
    pub shared: bool,
    /// See `SavedView.config`.
    pub config: Map,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct UpdateSavedViewInput {
    pub id: ID,
    pub name: Option<String>,
    pub view_kind: Option<String>,
    pub shared: Option<bool>,
    pub config: Option<Map>,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct DeleteSavedViewInput {
    pub id: ID,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct SetSavedViewDefaultInput {
    pub id: ID,
    /// `false` clears the default.
    #[graphql(default = true)]
    pub is_default: bool,
    pub request_id: String,
}

#[derive(Default)]
pub struct SavedViewsMutation;

#[Object]
impl SavedViewsMutation {
    async fn create_saved_view(
        &self,
        ctx: &Context<'_>,
        input: CreateSavedViewInput,
    ) -> async_graphql::Result<SavedView> {
        let viewer = ctx.viewer_id()?;
        let cfg = config(&input.config)?;
        let v = repo::create_view(
            ctx.db(),
            &viewer,
            &scope(input.project_id, &input.workspace_id),
            &input.name,
            &input.view_kind,
            input.shared,
            &cfg,
        )
        .await
        .gql()?;
        emit(ctx, &v, &input.request_id, v.shared);
        Ok(v.into())
    }

    /// Your own views, or shared views of a project you may change. Only the
    /// owner shares or unshares.
    async fn update_saved_view(
        &self,
        ctx: &Context<'_>,
        input: UpdateSavedViewInput,
    ) -> async_graphql::Result<SavedView> {
        let viewer = ctx.viewer_id()?;
        let cfg = match &input.config {
            Some(m) => Some(config(m)?),
            None => None,
        };
        let was_shared = repo::visible_view(ctx.db(), &viewer, &input.id)
            .await
            .gql()?
            .shared;
        let v = repo::update_view(
            ctx.db(),
            &viewer,
            &input.id,
            repo::ViewPatch {
                name: input.name,
                view_kind: input.view_kind,
                shared: input.shared,
                config: cfg,
            },
        )
        .await
        .gql()?;
        emit(ctx, &v, &input.request_id, v.shared || was_shared);
        Ok(v.into())
    }

    async fn delete_saved_view(
        &self,
        ctx: &Context<'_>,
        input: DeleteSavedViewInput,
    ) -> async_graphql::Result<SavedView> {
        let viewer = ctx.viewer_id()?;
        let v = repo::delete_view(ctx.db(), &viewer, &input.id)
            .await
            .gql()?;
        emit(ctx, &v, &input.request_id, v.shared);
        Ok(v.into())
    }

    /// Make a view the default: a shared project view (it also becomes the
    /// tab the project opens on, like "Save layout as default") or one of
    /// your My Tasks views.
    async fn set_saved_view_default(
        &self,
        ctx: &Context<'_>,
        input: SetSavedViewDefaultInput,
    ) -> async_graphql::Result<SavedView> {
        let viewer = ctx.viewer_id()?;
        let v = repo::set_default(ctx.db(), &viewer, &input.id, input.is_default)
            .await
            .gql()?;
        emit(ctx, &v, &input.request_id, v.shared);
        if let Some(p) = &v.project_id
            && input.is_default
            && let Ok(project) =
                planio_core::repo::util::find::<planio_core::models::Project>(ctx.db(), p).await
        {
            crate::domains::planning::emit_project(ctx, &project, &input.request_id);
        }
        Ok(v.into())
    }
}
