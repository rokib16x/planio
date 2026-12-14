//! Workspace security policies (require 2FA, require SSO for domains).

use async_graphql::{Context, ID, InputObject, Object, SimpleObject};
use planio_core::repo::security::{
    audit::{self, NewEvent, action},
    policy as repo,
};
use serde_json::json;

use super::audit_ctx;
use crate::{
    context::{CtxExt, GqlResult},
    scalars::Time,
};

#[derive(SimpleObject)]
pub struct WorkspaceSecurityPolicy {
    pub workspace_id: ID,
    pub require_two_factor: bool,
    pub two_factor_required_since: Option<Time>,
    pub two_factor_grace_days: i32,
    /// Email domains whose members must sign in with SSO.
    pub sso_domains: Vec<String>,
    pub updated_at: Time,
}

impl From<repo::Policy> for WorkspaceSecurityPolicy {
    fn from(p: repo::Policy) -> Self {
        Self {
            workspace_id: ID(p.workspace_id),
            require_two_factor: p.require_two_factor,
            two_factor_required_since: p.two_factor_required_since.map(Time),
            two_factor_grace_days: p.two_factor_grace_days,
            sso_domains: p.sso_domains,
            updated_at: Time(p.updated_at),
        }
    }
}

#[derive(InputObject)]
pub struct UpdateWorkspaceSecurityPolicyInput {
    pub workspace_id: ID,
    pub require_two_factor: Option<bool>,
    pub two_factor_grace_days: Option<i32>,
    pub sso_domains: Option<Vec<String>>,
}

#[derive(Default)]
pub struct PolicyQuery;

#[Object]
impl PolicyQuery {
    async fn workspace_security_policy(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
    ) -> async_graphql::Result<WorkspaceSecurityPolicy> {
        let viewer = ctx.viewer_id()?;
        Ok(repo::get(ctx.db(), &viewer, &workspace_id)
            .await
            .gql()?
            .into())
    }
}

#[derive(Default)]
pub struct PolicyMutation;

#[Object]
impl PolicyMutation {
    /// Admins.
    async fn update_workspace_security_policy(
        &self,
        ctx: &Context<'_>,
        input: UpdateWorkspaceSecurityPolicyInput,
    ) -> async_graphql::Result<WorkspaceSecurityPolicy> {
        let viewer = ctx.viewer_id()?;
        let (before, after) = repo::update(
            ctx.db(),
            &viewer,
            &input.workspace_id,
            repo::PolicyInput {
                require_two_factor: input.require_two_factor,
                two_factor_grace_days: input.two_factor_grace_days,
                sso_domains: input.sso_domains,
            },
        )
        .await
        .gql()?;
        audit::record_quietly(
            ctx.db(),
            &audit_ctx(ctx),
            NewEvent::new(action::POLICY_CHANGED)
                .workspace(input.workspace_id.0.clone())
                .target("workspace", input.workspace_id.0.clone())
                .meta(json!({
                    "before": { "requireTwoFactor": before.require_two_factor, "twoFactorGraceDays": before.two_factor_grace_days, "ssoDomains": before.sso_domains },
                    "after": { "requireTwoFactor": after.require_two_factor, "twoFactorGraceDays": after.two_factor_grace_days, "ssoDomains": after.sso_domains },
                })),
        )
        .await;
        Ok(after.into())
    }
}
