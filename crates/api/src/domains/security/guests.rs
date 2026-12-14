//! Guest access expiry (admins).

use async_graphql::{Context, ID, Object, SimpleObject};
use planio_core::repo::security::{
    audit::{self, NewEvent, action},
    guests as repo,
};
use serde_json::json;

use super::audit_ctx;
use crate::{
    context::{CtxExt, GqlResult},
    scalars::Time,
};

#[derive(SimpleObject)]
pub struct WorkspaceGuest {
    pub teammate_id: ID,
    pub name: String,
    pub email: String,
    pub joined_at: Time,
    /// When their access ends (null: no end date).
    pub expires_at: Option<Time>,
    /// Projects they were added to (the only ones they can see).
    pub project_count: i32,
}

#[derive(Default)]
pub struct GuestsQuery;

#[Object]
impl GuestsQuery {
    async fn workspace_guests(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
    ) -> async_graphql::Result<Vec<WorkspaceGuest>> {
        let viewer = ctx.viewer_id()?;
        Ok(repo::list(ctx.db(), &viewer, &workspace_id)
            .await
            .gql()?
            .into_iter()
            .map(|g| WorkspaceGuest {
                teammate_id: ID(g.teammate_id),
                name: g.name,
                email: g.email,
                joined_at: Time(g.joined_at),
                expires_at: g.expires_at.map(Time),
                project_count: g.project_count as i32,
            })
            .collect())
    }
}

#[derive(Default)]
pub struct GuestsMutation;

#[Object]
impl GuestsMutation {
    /// Set or clear (null) when a guest's access ends.
    async fn set_guest_access_expiry(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
        teammate_id: ID,
        expires_at: Option<Time>,
    ) -> async_graphql::Result<bool> {
        let viewer = ctx.viewer_id()?;
        repo::set_expiry(
            ctx.db(),
            &viewer,
            &workspace_id,
            &teammate_id,
            expires_at.map(|t| t.0),
        )
        .await
        .gql()?;
        audit::record_quietly(
            ctx.db(),
            &audit_ctx(ctx),
            NewEvent::new(action::GUEST_EXPIRY_SET)
                .workspace(workspace_id.0.clone())
                .target("teammate", teammate_id.0.clone())
                .meta(json!({ "expiresAt": expires_at.map(|t| t.0.to_rfc3339()) })),
        )
        .await;
        Ok(true)
    }

    /// Set or clear the access end date of a pending guest invite.
    async fn set_invite_guest_expiry(
        &self,
        ctx: &Context<'_>,
        invite_id: ID,
        expires_at: Option<Time>,
    ) -> async_graphql::Result<bool> {
        let viewer = ctx.viewer_id()?;
        let ws = repo::set_invite_expiry(ctx.db(), &viewer, &invite_id, expires_at.map(|t| t.0))
            .await
            .gql()?;
        audit::record_quietly(
            ctx.db(),
            &audit_ctx(ctx),
            NewEvent::new(action::GUEST_EXPIRY_SET)
                .workspace(ws)
                .target("invite", invite_id.0.clone())
                .meta(json!({ "expiresAt": expires_at.map(|t| t.0.to_rfc3339()) })),
        )
        .await;
        Ok(true)
    }
}
