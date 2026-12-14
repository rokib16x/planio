//! Inbox additions: read state and "Archive all"
//! (`planio_core::repo::collab::inbox`). Not broadcast, like `archiveActivity`.

use async_graphql::{Context, ID, InputObject, Object};
use planio_core::repo::collab::inbox as repo;

use crate::context::{CtxExt, GqlResult};

#[derive(InputObject)]
pub struct MarkActivitiesReadInput {
    pub workspace_id: ID,
    pub ids: Vec<ID>,
    /// `false` marks them unread.
    #[graphql(default = true)]
    pub read: bool,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct ArchiveAllActivitiesInput {
    pub workspace_id: ID,
    pub request_id: String,
}

#[derive(Default)]
pub struct InboxQuery;

#[Object]
impl InboxQuery {
    /// Inbox entries of the workspace the viewer has read.
    async fn read_activity_ids(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
    ) -> async_graphql::Result<Vec<ID>> {
        let viewer = ctx.viewer_id()?;
        let ids = repo::read_activity_ids(ctx.db(), &viewer, &workspace_id)
            .await
            .gql()?;
        Ok(ids.into_iter().map(ID).collect())
    }
}

#[derive(Default)]
pub struct InboxMutation;

#[Object]
impl InboxMutation {
    /// Mark Inbox entries read (or unread) for the viewer. Returns the ids changed.
    async fn mark_activities_read(
        &self,
        ctx: &Context<'_>,
        input: MarkActivitiesReadInput,
    ) -> async_graphql::Result<Vec<ID>> {
        let viewer = ctx.viewer_id()?;
        let ids: Vec<String> = input.ids.into_iter().map(|i| i.0).collect();
        let done = repo::set_read(ctx.db(), &viewer, &input.workspace_id, &ids, input.read)
            .await
            .gql()?;
        Ok(done.into_iter().map(ID).collect())
    }

    /// Archive every Inbox entry of the workspace. Returns the archived ids.
    async fn archive_all_activities(
        &self,
        ctx: &Context<'_>,
        input: ArchiveAllActivitiesInput,
    ) -> async_graphql::Result<Vec<ID>> {
        let viewer = ctx.viewer_id()?;
        let done = repo::archive_all(ctx.db(), &viewer, &input.workspace_id)
            .await
            .gql()?;
        Ok(done.into_iter().map(|e| ID(e.id)).collect())
    }
}
