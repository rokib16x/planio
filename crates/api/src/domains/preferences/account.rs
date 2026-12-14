//! Account security: password change, active sessions and account deletion.
//!
//! Revoking a session stops its refresh token; an access token already issued
//! to it stays valid until it expires (at most 15 minutes).

use async_graphql::{Context, ID, InputObject, Object, SimpleObject};
use planio_core::{Error, models as m, repo::preferences as repo};

use super::ViewerSession;
use crate::{
    context::{CtxExt, GqlResult, gql_error},
    scalars::Time,
};

fn current_session(ctx: &Context<'_>) -> Option<String> {
    ctx.data_opt::<ViewerSession>().map(|s| s.0.clone())
}

/// One of the viewer's active sign-ins.
#[derive(SimpleObject)]
pub struct AccountSession {
    pub id: ID,
    pub user_agent: Option<String>,
    /// "Chrome on macOS".
    pub device: String,
    pub created_at: Time,
    /// Last access-token refresh.
    pub last_used_at: Time,
    pub expires_at: Time,
    /// The session making this request.
    pub current: bool,
}

/// A workspace the viewer is the only owner of while others are members.
#[derive(SimpleObject)]
pub struct OwnedWorkspace {
    pub workspace_id: ID,
    pub name: String,
    pub other_members: i32,
}

#[derive(InputObject)]
pub struct ChangeMyPasswordInput {
    pub current_password: String,
    pub new_password: String,
}

#[derive(SimpleObject)]
pub struct ChangeMyPasswordPayload {
    /// How many other sessions were signed out.
    pub revoked_sessions: i32,
}

#[derive(InputObject)]
pub struct DeleteMyAccountInput {
    pub password: String,
    /// The viewer's email address, typed to confirm.
    pub confirmation: String,
}

#[derive(Default)]
pub struct AccountQuery;

#[Object]
impl AccountQuery {
    /// The viewer's active sessions, most recently used first.
    async fn my_sessions(&self, ctx: &Context<'_>) -> async_graphql::Result<Vec<AccountSession>> {
        let viewer = ctx.viewer_id()?;
        let current = current_session(ctx);
        let rows = repo::sessions(ctx.db(), &viewer).await.gql()?;
        Ok(rows
            .into_iter()
            .map(|s| AccountSession {
                current: current.as_deref() == Some(s.id.as_str()),
                device: m::device_label(s.user_agent.as_deref()),
                id: ID(s.id),
                user_agent: s.user_agent,
                created_at: Time(s.created_at),
                last_used_at: Time(s.last_used_at),
                expires_at: Time(s.expires_at),
            })
            .collect())
    }

    /// Workspaces that keep the viewer from deleting their account: they are
    /// the only owner and other members remain.
    async fn my_account_deletion_blockers(
        &self,
        ctx: &Context<'_>,
    ) -> async_graphql::Result<Vec<OwnedWorkspace>> {
        let viewer = ctx.viewer_id()?;
        let rows = repo::deletion_blockers(ctx.db(), &viewer).await.gql()?;
        Ok(rows
            .into_iter()
            .map(|w| OwnedWorkspace {
                workspace_id: ID(w.workspace_id),
                name: w.name,
                other_members: w.other_members as i32,
            })
            .collect())
    }
}

#[derive(Default)]
pub struct AccountMutation;

#[Object]
impl AccountMutation {
    /// Change the password (the current one is required) and sign out every
    /// other session.
    async fn change_my_password(
        &self,
        ctx: &Context<'_>,
        input: ChangeMyPasswordInput,
    ) -> async_graphql::Result<ChangeMyPasswordPayload> {
        let viewer = ctx.viewer_id()?;
        let current = current_session(ctx);
        let n = repo::change_password(
            ctx.db(),
            &viewer,
            &input.current_password,
            &input.new_password,
            current.as_deref(),
        )
        .await
        .gql()?;
        Ok(ChangeMyPasswordPayload {
            revoked_sessions: n as i32,
        })
    }

    /// Sign out one of the viewer's sessions.
    async fn revoke_my_session(&self, ctx: &Context<'_>, id: ID) -> async_graphql::Result<bool> {
        let viewer = ctx.viewer_id()?;
        repo::revoke_session(ctx.db(), &viewer, &id).await.gql()?;
        Ok(true)
    }

    /// Sign out every session but the current one. Returns how many.
    async fn revoke_my_other_sessions(&self, ctx: &Context<'_>) -> async_graphql::Result<i32> {
        let viewer = ctx.viewer_id()?;
        let Some(current) = current_session(ctx) else {
            // Without a session (e.g. a bearer token of unknown origin) "the
            // others" is ambiguous; use `/api/auth/revoke_refresh_tokens`.
            return Err(gql_error(Error::Invalid(
                "the current session is unknown; sign out everywhere instead".into(),
            )));
        };
        let n = repo::revoke_sessions(ctx.db(), &viewer, Some(&current))
            .await
            .gql()?;
        Ok(n as i32)
    }

    /// Delete the viewer's account (see `myAccountDeletionBlockers`). The
    /// profile is anonymized; tasks and comments stay as "Deleted user".
    async fn delete_my_account(
        &self,
        ctx: &Context<'_>,
        input: DeleteMyAccountInput,
    ) -> async_graphql::Result<bool> {
        let viewer = ctx.viewer_id()?;
        let row = repo::delete_account(ctx.db(), &viewer, &input.password, &input.confirmation)
            .await
            .gql()?;
        // Teammates see "Deleted user" right away (like `updateMe`).
        ctx.bus().emit("teammateUpdated", "", "", &row.id, &row);
        Ok(true)
    }
}
