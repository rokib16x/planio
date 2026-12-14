//! Request authentication shared by `/api/graphql`, `/api/subscription`,
//! and `/api/files`: a session JWT (cookie or `Authorization: Bearer`),
//! or an API token (`plnio_pat_…` personal access token, `plnio_oat_…` OAuth
//! access token) in `Authorization: Bearer`.

use axum::http::{HeaderMap, header};
use planio_api::Viewer;
use planio_core::repo::access::{self, TokenIdentity};

use crate::AppState;

/// Who a request acts as. `token` is set for API-token requests, so the
/// GraphQL layer can enforce scopes.
#[derive(Clone, Debug, Default)]
pub struct Auth {
    pub viewer: Viewer,
    pub token: Option<TokenIdentity>,
}

impl Auth {
    /// Attach the viewer (and token identity) to a GraphQL request.
    pub fn apply(&self, req: async_graphql::Request) -> async_graphql::Request {
        let req = req.data(self.viewer.clone());
        match &self.token {
            Some(t) => req.data(t.clone()),
            None => req,
        }
    }

    /// May this request change data (a session, or a token with `write`)?
    pub fn can_write(&self) -> bool {
        self.viewer.teammate_id.is_some() && self.token.as_ref().is_none_or(|t| t.can_write())
    }
}

/// The bearer credential, if any.
pub fn bearer(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| {
            v.strip_prefix("Bearer ")
                .or_else(|| v.strip_prefix("bearer "))
        })
        .map(str::trim)
}

/// Resolve an API token. Database errors count as "not authenticated" (and
/// are logged without the token).
pub async fn token_auth(state: &AppState, token: &str) -> Auth {
    match access::authenticate_token(&state.db, token).await {
        Ok(Some(identity)) => Auth {
            viewer: Viewer {
                teammate_id: Some(identity.teammate_id.clone()),
            },
            token: Some(identity),
        },
        Ok(None) => Auth::default(),
        Err(e) => {
            tracing::warn!(error = %e, "API token lookup failed");
            Auth::default()
        }
    }
}

/// Authenticate a request: an API token in `Authorization: Bearer` wins (an
/// invalid one leaves the request unauthenticated); otherwise the session JWT
/// from the header or the access cookie.
pub async fn authenticate(state: &AppState, headers: &HeaderMap) -> Auth {
    match bearer(headers) {
        Some(t) if access::is_api_token(t) => token_auth(state, t).await,
        _ => Auth {
            viewer: crate::viewer_from_headers(state, headers),
            token: None,
        },
    }
}
