//! Data exports: a whole workspace (admins) or "download my data" (anyone),
//! built in the background; poll the list for progress, then download from
//! `downloadPath` (signed-in, the requester only, 7 days).

use async_graphql::{Context, ID, Object, SimpleObject};
use planio_core::repo::security::{
    audit::{self, NewEvent, action},
    exports as repo,
};
use serde_json::json;

use super::{audit_ctx, session_viewer};
use crate::{
    context::{CtxExt, GqlResult},
    scalars::Time,
};

#[derive(SimpleObject)]
pub struct DataExport {
    pub id: ID,
    /// `workspace` or `personal`.
    pub kind: String,
    pub workspace_id: Option<ID>,
    /// `queued`, `running`, `done`, `failed` or `expired`.
    pub status: String,
    /// 0–100.
    pub progress: i32,
    pub size_bytes: Option<f64>,
    pub error: Option<String>,
    pub created_at: Time,
    pub finished_at: Option<Time>,
    pub expires_at: Option<Time>,
    /// `/api/exports/<id>/download` while downloadable.
    pub download_path: Option<String>,
}

impl From<repo::DataExport> for DataExport {
    fn from(e: repo::DataExport) -> Self {
        Self {
            download_path: e
                .downloadable()
                .then(|| format!("/api/exports/{}/download", e.id)),
            id: ID(e.id),
            kind: e.kind,
            workspace_id: e.workspace_id.map(ID),
            status: e.status,
            progress: e.progress,
            size_bytes: e.size_bytes.map(|s| s as f64),
            error: e.error,
            created_at: Time(e.created_at),
            finished_at: e.finished_at.map(Time),
            expires_at: e.expires_at.map(Time),
        }
    }
}

#[derive(Default)]
pub struct ExportsQuery;

#[Object]
impl ExportsQuery {
    /// The viewer's exports of the workspace (admins), newest first.
    async fn workspace_exports(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
    ) -> async_graphql::Result<Vec<DataExport>> {
        let viewer = ctx.viewer_id()?;
        Ok(repo::workspace_exports(ctx.db(), &viewer, &workspace_id)
            .await
            .gql()?
            .into_iter()
            .map(Into::into)
            .collect())
    }

    /// The viewer's personal data exports, newest first.
    async fn my_data_exports(&self, ctx: &Context<'_>) -> async_graphql::Result<Vec<DataExport>> {
        let viewer = ctx.viewer_id()?;
        Ok(repo::personal_exports(ctx.db(), &viewer)
            .await
            .gql()?
            .into_iter()
            .map(Into::into)
            .collect())
    }
}

#[derive(Default)]
pub struct ExportsMutation;

#[Object]
impl ExportsMutation {
    /// Export the whole workspace (admins; one at a time).
    async fn request_workspace_export(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
    ) -> async_graphql::Result<DataExport> {
        let viewer = session_viewer(ctx)?;
        let e = repo::request_workspace_export(ctx.db(), &viewer, &workspace_id)
            .await
            .gql()?;
        audit::record_quietly(
            ctx.db(),
            &audit_ctx(ctx),
            NewEvent::new(action::EXPORT_REQUESTED)
                .workspace(workspace_id.0.clone())
                .target("export", e.id.clone())
                .meta(json!({ "kind": "workspace" })),
        )
        .await;
        Ok(e.into())
    }

    /// "Download my data".
    async fn request_personal_export(
        &self,
        ctx: &Context<'_>,
    ) -> async_graphql::Result<DataExport> {
        let viewer = session_viewer(ctx)?;
        let e = repo::request_personal_export(ctx.db(), &viewer)
            .await
            .gql()?;
        audit::record_quietly(
            ctx.db(),
            &audit_ctx(ctx),
            NewEvent::new(action::EXPORT_REQUESTED)
                .target("export", e.id.clone())
                .meta(json!({ "kind": "personal" })),
        )
        .await;
        Ok(e.into())
    }
}
