//! GraphQL documents and response types for API access.

use serde::{Deserialize, Serialize};

pub const API_ACCESS: &str = "query ApiAccess {
  apiTokens { id name hint scopes createdAt lastUsedAt expiresAt expired }
  authorizedApps { id clientId clientName clientUri scopes createdAt lastUsedAt }
}";

pub const CREATE_API_TOKEN: &str = "mutation CreateApiToken($input: CreateApiTokenInput!) {
  createApiToken(input: $input) {
    apiToken { id name hint scopes createdAt lastUsedAt expiresAt expired }
    plaintext
  }
}";

pub const REVOKE_API_TOKEN: &str = "mutation RevokeApiToken($input: RevokeApiTokenInput!) {
  revokeApiToken(input: $input) { id }
}";

pub const REVOKE_AUTHORIZED_APP: &str =
    "mutation RevokeAuthorizedApp($input: RevokeAuthorizedAppInput!) {
  revokeAuthorizedApp(input: $input) { id }
}";

pub const OAUTH_AUTHORIZATION_REQUEST: &str = "query OAuthAuthorizationRequest($input: OAuthAuthorizationRequestInput!) {
  oauthAuthorizationRequest(input: $input) { clientId clientName clientUri redirectHost scopes error }
  me { id name email }
}";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiToken {
    pub id: String,
    pub name: String,
    pub hint: String,
    pub scopes: Vec<String>,
    pub created_at: String,
    pub last_used_at: Option<String>,
    pub expires_at: Option<String>,
    pub expired: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthorizedApp {
    pub id: String,
    pub client_id: String,
    pub client_name: String,
    pub client_uri: Option<String>,
    pub scopes: Vec<String>,
    pub created_at: String,
    pub last_used_at: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiAccessData {
    pub api_tokens: Vec<ApiToken>,
    pub authorized_apps: Vec<AuthorizedApp>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CreatedToken {
    #[serde(rename = "apiToken")]
    pub api_token: ApiToken,
    pub plaintext: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateApiTokenData {
    pub create_api_token: CreatedToken,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthorizationRequest {
    pub client_id: String,
    pub client_name: String,
    pub client_uri: Option<String>,
    pub redirect_host: String,
    pub scopes: Vec<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Me {
    pub id: String,
    pub name: String,
    pub email: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConsentData {
    pub oauth_authorization_request: AuthorizationRequest,
    pub me: Option<Me>,
}
