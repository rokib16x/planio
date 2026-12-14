//! Security and administration (`planio_core::repo::security`): two-factor
//! authentication, SSO identities, workspace security policies, the audit log
//! (and the [`audit::AuditLog`] schema extension that records security-relevant
//! mutations of every domain), data exports and guest access expiry.
//!
//! Account-security mutations only work from a signed-in browser session
//! (not with an API token), like token management.

pub mod audit;
pub mod exports;
pub mod guests;
pub mod identity;
pub mod mail;
pub mod policy;
pub mod two_factor;

use async_graphql::{Context, ErrorExtensions, MergedObject, MergedSubscription, Subscription};
use futures::Stream;
use planio_core::{
    Error,
    repo::{access::TokenIdentity, security::audit::AuditContext},
};

use crate::context::{CtxExt, gql_error};

#[derive(MergedObject, Default)]
pub struct SecurityQuery(
    two_factor::TwoFactorQuery,
    identity::IdentityQuery,
    audit::AuditQuery,
    policy::PolicyQuery,
    exports::ExportsQuery,
    guests::GuestsQuery,
);

#[derive(MergedObject, Default)]
pub struct SecurityMutation(
    two_factor::TwoFactorMutation,
    identity::IdentityMutation,
    policy::PolicyMutation,
    exports::ExportsMutation,
    guests::GuestsMutation,
);

#[derive(MergedSubscription, Default)]
pub struct SecuritySubscription(PlaceholderSecuritySubscription);

// No live topics yet; keeps the merged subscription valid.
#[derive(Default)]
pub struct PlaceholderSecuritySubscription;
#[Subscription]
impl PlaceholderSecuritySubscription {
    #[graphql(visible = false)]
    async fn _security_placeholder(&self) -> impl Stream<Item = bool> {
        futures::stream::empty()
    }
}

/// Where a request came from (the server attaches it to every GraphQL
/// request; used for audit events).
#[derive(Clone, Debug, Default)]
pub struct RequestMeta {
    pub ip: Option<String>,
    pub user_agent: Option<String>,
}

/// The audit context of a request (viewer, IP, user agent).
pub fn audit_ctx(ctx: &Context<'_>) -> AuditContext {
    let meta = ctx.data_opt::<RequestMeta>().cloned().unwrap_or_default();
    AuditContext {
        actor_id: ctx.viewer_id().ok(),
        ip: meta.ip,
        user_agent: meta.user_agent,
    }
}

/// The viewer, only for a browser session (not an API token).
pub fn session_viewer(ctx: &Context<'_>) -> async_graphql::Result<String> {
    let viewer = ctx.viewer_id()?;
    if ctx.data_opt::<TokenIdentity>().is_some() {
        return Err(gql_error(Error::Invalid(
            "account security can only be managed from a signed-in browser session".into(),
        ))
        .extend_with(|_, ext| ext.set("code", "FORBIDDEN")));
    }
    Ok(viewer)
}
