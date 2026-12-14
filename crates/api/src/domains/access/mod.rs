//! API access: personal access tokens, OAuth apps a teammate has authorized,
//! the consent page's view of an authorization request, and the scope guard
//! that keeps read-only tokens away from mutations.
//!
//! Managing access (creating or revoking tokens, revoking apps) needs a
//! browser session: a request authenticated with an API token can't mint or
//! revoke credentials.

use async_graphql::{
    Context, ID, InputObject, MergedObject, MergedSubscription, Object, ServerError, ServerResult,
    SimpleObject, Subscription, Variables,
    extensions::{Extension, ExtensionContext, ExtensionFactory, NextParseQuery},
    parser::types::{ExecutableDocument, OperationType},
};
use futures::Stream;
use planio_core::{
    Error,
    repo::access::{self as repo, TokenIdentity},
};
use std::sync::Arc;

use crate::{
    context::{CtxExt, GqlResult, gql_error},
    scalars::fmt_time,
};

#[derive(MergedObject, Default)]
pub struct AccessQuery(ApiAccessQuery);

#[derive(MergedObject, Default)]
pub struct AccessMutation(ApiAccessMutation);

#[derive(MergedSubscription, Default)]
pub struct AccessSubscription(PlaceholderAccessSubscription);

// Placeholder keeps the subscription root valid; access has no live topics.
#[derive(Default)]
pub struct PlaceholderAccessSubscription;
#[Subscription]
impl PlaceholderAccessSubscription {
    #[graphql(visible = false)]
    async fn _access_placeholder(&self) -> impl Stream<Item = bool> {
        futures::stream::empty()
    }
}

/// Fails unless the request comes from a signed-in browser session (not an
/// API token).
fn session_viewer(ctx: &Context<'_>) -> async_graphql::Result<String> {
    let viewer = ctx.viewer_id()?;
    if ctx.data_opt::<TokenIdentity>().is_some() {
        return Err(gql_error(Error::Invalid(
            "API access can only be managed from a signed-in browser session".into(),
        ))
        .extend_code("FORBIDDEN"));
    }
    Ok(viewer)
}

trait ExtendCode {
    fn extend_code(self, code: &'static str) -> Self;
}

impl ExtendCode for async_graphql::Error {
    fn extend_code(self, code: &'static str) -> Self {
        use async_graphql::ErrorExtensions;
        self.extend_with(|_, ext| ext.set("code", code))
    }
}

/// A personal access token (the secret itself is never readable).
pub struct ApiToken(pub repo::ApiToken);

#[Object]
impl ApiToken {
    async fn id(&self) -> ID {
        ID(self.0.id.clone())
    }
    async fn name(&self) -> &str {
        &self.0.name
    }
    /// Last four characters of the token, to tell tokens apart.
    async fn hint(&self) -> &str {
        &self.0.hint
    }
    /// `read`, and `write` when the token may run mutations.
    async fn scopes(&self) -> &[String] {
        &self.0.scopes
    }
    async fn created_at(&self) -> String {
        fmt_time(&self.0.created_at)
    }
    /// Null when the token was never used.
    async fn last_used_at(&self) -> Option<String> {
        self.0.last_used_at.as_ref().map(fmt_time)
    }
    /// Null for tokens that never expire.
    async fn expires_at(&self) -> Option<String> {
        self.0.expires_at.as_ref().map(fmt_time)
    }
    async fn expired(&self) -> bool {
        self.0.expires_at.is_some_and(|t| t <= chrono::Utc::now())
    }
}

/// `createApiToken` result: the token and its plaintext, shown only this once.
#[derive(SimpleObject)]
pub struct CreateApiTokenPayload {
    pub api_token: ApiToken,
    /// The secret token (`plnio_pat_…`). It is not stored and can't be shown again.
    pub plaintext: String,
}

/// An OAuth app (e.g. an MCP client) the teammate has authorized.
pub struct AuthorizedApp(pub repo::AuthorizedApp);

#[Object]
impl AuthorizedApp {
    /// The authorization (grant) id; pass it to `revokeAuthorizedApp`.
    async fn id(&self) -> ID {
        ID(self.0.id.clone())
    }
    async fn client_id(&self) -> ID {
        ID(self.0.client_id.clone())
    }
    async fn client_name(&self) -> &str {
        &self.0.client_name
    }
    async fn client_uri(&self) -> Option<&str> {
        self.0.client_uri.as_deref()
    }
    async fn scopes(&self) -> &[String] {
        &self.0.scopes
    }
    async fn created_at(&self) -> String {
        fmt_time(&self.0.created_at)
    }
    async fn last_used_at(&self) -> Option<String> {
        self.0.last_used_at.as_ref().map(fmt_time)
    }
}

/// What the consent page shows for an OAuth authorization request. When
/// `error` is set the request is invalid and must not be approved.
#[derive(SimpleObject, Default)]
#[graphql(name = "OAuthAuthorizationRequest")]
pub struct OAuthAuthorizationRequest {
    pub client_id: String,
    pub client_name: String,
    pub client_uri: Option<String>,
    /// The redirect host the user is sent back to.
    pub redirect_host: String,
    pub scopes: Vec<String>,
    pub error: Option<String>,
}

#[derive(InputObject)]
pub struct CreateApiTokenInput {
    pub name: String,
    /// `read` and/or `write` (`write` implies `read`).
    pub scopes: Vec<String>,
    /// Days until the token expires (1–366); omit for a token that never expires.
    pub expires_in_days: Option<i32>,
}

#[derive(InputObject)]
pub struct RevokeApiTokenInput {
    pub id: ID,
}

#[derive(InputObject)]
pub struct RevokeAuthorizedAppInput {
    pub id: ID,
}

#[derive(InputObject)]
#[graphql(name = "OAuthAuthorizationRequestInput")]
pub struct OAuthAuthorizationRequestInput {
    pub client_id: String,
    pub redirect_uri: String,
    pub response_type: String,
    pub code_challenge: String,
    pub code_challenge_method: String,
    pub scope: Option<String>,
}

/// Host (and port) of an absolute URI, for display.
fn uri_host(uri: &str) -> String {
    match uri.split_once("://") {
        Some((_, rest)) => rest.split(['/', '?']).next().unwrap_or_default().to_owned(),
        None => uri.split(['/', '?']).next().unwrap_or_default().to_owned(),
    }
}

#[derive(Default)]
pub struct ApiAccessQuery;

#[Object]
impl ApiAccessQuery {
    /// The signed-in teammate's personal access tokens (not revoked), newest first.
    async fn api_tokens(&self, ctx: &Context<'_>) -> async_graphql::Result<Vec<ApiToken>> {
        let viewer = session_viewer(ctx)?;
        let rows = repo::list_api_tokens(ctx.db(), &viewer).await.gql()?;
        Ok(rows.into_iter().map(ApiToken).collect())
    }

    /// OAuth apps the signed-in teammate has authorized.
    async fn authorized_apps(
        &self,
        ctx: &Context<'_>,
    ) -> async_graphql::Result<Vec<AuthorizedApp>> {
        let viewer = session_viewer(ctx)?;
        let rows = repo::list_authorized_apps(ctx.db(), &viewer).await.gql()?;
        Ok(rows.into_iter().map(AuthorizedApp).collect())
    }

    /// Validate an OAuth authorization request for the consent page.
    async fn oauth_authorization_request(
        &self,
        ctx: &Context<'_>,
        input: OAuthAuthorizationRequestInput,
    ) -> async_graphql::Result<OAuthAuthorizationRequest> {
        session_viewer(ctx)?;
        let result = repo::validate_authorization_request(
            ctx.db(),
            &input.client_id,
            &input.redirect_uri,
            &input.response_type,
            &input.code_challenge,
            &input.code_challenge_method,
            input.scope.as_deref(),
        )
        .await;
        Ok(match result {
            Ok((client, scopes)) => OAuthAuthorizationRequest {
                client_id: client.id,
                client_name: client.client_name,
                client_uri: client.client_uri,
                redirect_host: uri_host(&input.redirect_uri),
                scopes,
                error: None,
            },
            Err(repo::OAuthError::Server(e)) => return Err(gql_error(e)),
            Err(e) => OAuthAuthorizationRequest {
                client_id: input.client_id,
                error: Some(match e {
                    repo::OAuthError::InvalidClient => {
                        "This app is not registered with Planio.".into()
                    }
                    other => other.description(),
                }),
                ..Default::default()
            },
        })
    }
}

#[derive(Default)]
pub struct ApiAccessMutation;

#[Object]
impl ApiAccessMutation {
    /// Create a personal access token. The plaintext is returned only here.
    async fn create_api_token(
        &self,
        ctx: &Context<'_>,
        input: CreateApiTokenInput,
    ) -> async_graphql::Result<CreateApiTokenPayload> {
        let viewer = session_viewer(ctx)?;
        let created = repo::create_api_token(
            ctx.db(),
            &viewer,
            &input.name,
            &input.scopes,
            input.expires_in_days,
        )
        .await
        .gql()?;
        Ok(CreateApiTokenPayload {
            api_token: ApiToken(created.token),
            plaintext: created.plaintext,
        })
    }

    /// Revoke one of the signed-in teammate's tokens; it stops working at once.
    async fn revoke_api_token(
        &self,
        ctx: &Context<'_>,
        input: RevokeApiTokenInput,
    ) -> async_graphql::Result<ApiToken> {
        let viewer = session_viewer(ctx)?;
        let row = repo::revoke_api_token(ctx.db(), &viewer, &input.id)
            .await
            .gql()?;
        Ok(ApiToken(row))
    }

    /// Revoke an authorized OAuth app and every token issued to it.
    async fn revoke_authorized_app(
        &self,
        ctx: &Context<'_>,
        input: RevokeAuthorizedAppInput,
    ) -> async_graphql::Result<AuthorizedApp> {
        let viewer = session_viewer(ctx)?;
        let row = repo::revoke_authorized_app(ctx.db(), &viewer, &input.id)
            .await
            .gql()?;
        Ok(AuthorizedApp(row))
    }
}

/// Schema extension: a request authenticated with a token that lacks the
/// `write` scope may not contain a mutation.
pub struct ScopeGuard;

impl ExtensionFactory for ScopeGuard {
    fn create(&self) -> Arc<dyn Extension> {
        Arc::new(ScopeGuardExtension)
    }
}

struct ScopeGuardExtension;

#[async_graphql::async_trait::async_trait]
impl Extension for ScopeGuardExtension {
    async fn parse_query(
        &self,
        ctx: &ExtensionContext<'_>,
        query: &str,
        variables: &Variables,
        next: NextParseQuery<'_>,
    ) -> ServerResult<ExecutableDocument> {
        let doc = next.run(ctx, query, variables).await?;
        if let Some(identity) = ctx.data_opt::<TokenIdentity>() {
            let has_mutation = doc
                .operations
                .iter()
                .any(|(_, op)| op.node.ty == OperationType::Mutation);
            if has_mutation && !identity.can_write() {
                let mut err = ServerError::new(
                    "this token is read-only; mutations need the `write` scope",
                    None,
                );
                let mut ext = async_graphql::ErrorExtensionValues::default();
                ext.set("code", "FORBIDDEN");
                err.extensions = Some(ext);
                return Err(err);
            }
            if !identity.can_read() {
                return Err(ServerError::new("this token has no scopes", None));
            }
        }
        Ok(doc)
    }
}
