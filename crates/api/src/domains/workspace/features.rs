//! `workspaceFeatures` / `setWorkspaceFeatures`: the feature bundles a
//! workspace shows (onboarding and Settings → Features). Logic in
//! `planio_core::repo::workspace::features`.

use async_graphql::{Context, ID, Object, SimpleObject};
use planio_core::{models::features as model, repo::workspace::features as repo};

use crate::context::{CtxExt, GqlResult};

/// The bundles that are on, whether onboarding is done, and whether the
/// viewer may change them (admins and owners).
#[derive(SimpleObject)]
pub struct WorkspaceFeatures {
    pub enabled: Vec<String>,
    pub onboarded: bool,
    pub can_manage: bool,
}

impl From<model::WorkspaceFeatures> for WorkspaceFeatures {
    fn from(f: model::WorkspaceFeatures) -> Self {
        Self {
            enabled: f.enabled,
            onboarded: f.onboarded,
            can_manage: f.can_manage,
        }
    }
}

#[derive(Default)]
pub struct FeaturesQuery;

#[Object]
impl FeaturesQuery {
    async fn workspace_features(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
    ) -> async_graphql::Result<WorkspaceFeatures> {
        let viewer = ctx.viewer_id()?;
        Ok(repo::get(ctx.db(), &viewer, &workspace_id)
            .await
            .gql()?
            .into())
    }
}

#[derive(Default)]
pub struct FeaturesMutation;

#[Object]
impl FeaturesMutation {
    /// Replace the workspace's bundles (unknown keys are dropped) and finish
    /// onboarding. Workspace admins and owners only.
    async fn set_workspace_features(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
        enabled: Vec<String>,
    ) -> async_graphql::Result<WorkspaceFeatures> {
        let viewer = ctx.viewer_id()?;
        Ok(repo::set(ctx.db(), &viewer, &workspace_id, &enabled)
            .await
            .gql()?
            .into())
    }
}
