//! OAuth 2.1 authorization server storage: dynamically registered clients,
//! grants (a teammate's consent to a client), single-use PKCE authorization
//! codes, and rotating refresh tokens.
//!
//! The HTTP endpoints live in `planio-server` (`oauth.rs`); this module holds
//! every check that touches stored secrets.

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{
    OAUTH_ACCESS_PREFIX, OAUTH_CLIENT_SECRET_PREFIX, OAUTH_CODE_PREFIX, OAUTH_REFRESH_PREFIX,
    TokenIdentity, TokenKind, constant_time_eq, hash_secret, normalize_scopes, random_secret,
    split_token, touch, verify_secret,
};
use crate::{Error, db::Db, id::new_id};

pub const CLIENT_ID_PREFIX: &str = "0XC";
pub const GRANT_ID_PREFIX: &str = "0XG";
pub const CODE_ID_PREFIX: &str = "0XD";
pub const TOKEN_ID_PREFIX: &str = "0XT";

/// Access tokens live for an hour; clients refresh them.
pub const ACCESS_TOKEN_TTL_SECS: i64 = 3600;
/// Refresh tokens live 30 days (each rotation starts a new period).
pub const REFRESH_TOKEN_TTL_DAYS: i64 = 30;
/// Authorization codes must be redeemed within two minutes.
pub const CODE_TTL_SECS: i64 = 120;

pub const AUTH_METHOD_NONE: &str = "none";
pub const AUTH_METHOD_POST: &str = "client_secret_post";
pub const AUTH_METHOD_BASIC: &str = "client_secret_basic";

/// OAuth error responses (RFC 6749 §5.2 codes).
#[derive(Debug, Clone, PartialEq)]
pub enum OAuthError {
    InvalidRequest(String),
    InvalidClient,
    InvalidGrant(String),
    InvalidScope(String),
    UnsupportedGrantType,
    InvalidRedirectUri(String),
    InvalidClientMetadata(String),
    Server(Error),
}

impl OAuthError {
    /// The `error` code.
    pub fn code(&self) -> &'static str {
        match self {
            Self::InvalidRequest(_) => "invalid_request",
            Self::InvalidClient => "invalid_client",
            Self::InvalidGrant(_) => "invalid_grant",
            Self::InvalidScope(_) => "invalid_scope",
            Self::UnsupportedGrantType => "unsupported_grant_type",
            Self::InvalidRedirectUri(_) => "invalid_redirect_uri",
            Self::InvalidClientMetadata(_) => "invalid_client_metadata",
            Self::Server(_) => "server_error",
        }
    }

    /// The `error_description` (never includes secrets or internals).
    pub fn description(&self) -> String {
        match self {
            Self::InvalidRequest(d)
            | Self::InvalidGrant(d)
            | Self::InvalidScope(d)
            | Self::InvalidRedirectUri(d)
            | Self::InvalidClientMetadata(d) => d.clone(),
            Self::InvalidClient => "client authentication failed".into(),
            Self::UnsupportedGrantType => {
                "grant_type must be authorization_code or refresh_token".into()
            }
            Self::Server(_) => "the server could not complete the request".into(),
        }
    }
}

impl From<Error> for OAuthError {
    fn from(e: Error) -> Self {
        match e {
            Error::Invalid(d) => Self::InvalidRequest(d),
            other => Self::Server(other),
        }
    }
}

impl From<sqlx::Error> for OAuthError {
    fn from(e: sqlx::Error) -> Self {
        Self::Server(e.into())
    }
}

pub type OAuthResult<T> = std::result::Result<T, OAuthError>;

/// Row of `oauth_clients` (without the secret hash).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct OAuthClient {
    pub id: String,
    pub client_name: String,
    pub client_uri: Option<String>,
    pub logo_uri: Option<String>,
    pub redirect_uris: Vec<String>,
    pub token_endpoint_auth_method: String,
    pub scope: String,
    pub created_at: DateTime<Utc>,
}

const CLIENT_COLUMNS: &str = "id, client_name, client_uri, logo_uri, redirect_uris, \
                              token_endpoint_auth_method, scope, created_at";

/// RFC 7591 client metadata accepted by `/oauth/register`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct ClientRegistration {
    #[serde(default)]
    pub redirect_uris: Vec<String>,
    pub client_name: Option<String>,
    pub client_uri: Option<String>,
    pub logo_uri: Option<String>,
    pub token_endpoint_auth_method: Option<String>,
    pub grant_types: Option<Vec<String>>,
    pub response_types: Option<Vec<String>>,
    pub scope: Option<String>,
}

/// A registered client and, for confidential clients, its secret (shown once).
#[derive(Debug, Clone)]
pub struct RegisteredClient {
    pub client: OAuthClient,
    pub client_secret: Option<String>,
}

/// `true` for `localhost`, `127.0.0.0/8` and `[::1]`.
fn is_loopback_host(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost")
        || host == "[::1]"
        || host
            .strip_prefix("127.")
            .is_some_and(|rest| rest.split('.').count() == 3)
}

/// Redirect URIs must be absolute, without a fragment, and either `https`,
/// `http` on a loopback host (native apps), or a private-use scheme such as
/// `com.example.app:/cb`. Dangerous schemes are refused.
pub fn validate_redirect_uri(uri: &str) -> OAuthResult<()> {
    let bad = |why: &str| Err(OAuthError::InvalidRedirectUri(format!("{uri}: {why}")));
    if uri.len() > 2000 || uri.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return bad("not a valid URI");
    }
    if uri.contains('#') {
        return bad("must not contain a fragment");
    }
    let Some((scheme, rest)) = uri.split_once(':') else {
        return bad("must be an absolute URI");
    };
    let scheme_ok = scheme
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic())
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
    if !scheme_ok {
        return bad("must be an absolute URI");
    }
    let scheme = scheme.to_ascii_lowercase();
    match scheme.as_str() {
        "https" | "http" => {
            let Some(after) = rest.strip_prefix("//") else {
                return bad("must be an absolute URI");
            };
            let authority = after.split(['/', '?']).next().unwrap_or_default();
            if authority.is_empty() || authority.contains('@') {
                return bad("must have a host and no user info");
            }
            let host = if authority.starts_with('[') {
                authority
                    .split_once(']')
                    .map(|(h, _)| format!("{h}]"))
                    .unwrap_or_default()
            } else {
                authority.split(':').next().unwrap_or_default().to_owned()
            };
            if host.is_empty() {
                return bad("must have a host");
            }
            if scheme == "http" && !is_loopback_host(&host) {
                return bad("http is only allowed for loopback addresses");
            }
            Ok(())
        }
        "javascript" | "data" | "file" | "vbscript" | "about" | "blob" | "ftp" | "ws" | "wss" => {
            bad("scheme not allowed")
        }
        _ if rest.is_empty() => bad("must be an absolute URI"),
        _ => Ok(()),
    }
}

fn clean_optional_uri(uri: Option<String>) -> OAuthResult<Option<String>> {
    match uri.map(|u| u.trim().to_owned()).filter(|u| !u.is_empty()) {
        None => Ok(None),
        Some(u) if u.starts_with("https://") && u.len() <= 2000 => Ok(Some(u)),
        Some(_) => Err(OAuthError::InvalidClientMetadata(
            "client_uri and logo_uri must be https URLs".into(),
        )),
    }
}

/// Register a client (RFC 7591). Public clients (`none`, the default) rely on
/// PKCE alone; `client_secret_post`/`client_secret_basic` clients get a secret.
pub async fn register_client(db: &Db, reg: ClientRegistration) -> OAuthResult<RegisteredClient> {
    let meta = |d: &str| Err(OAuthError::InvalidClientMetadata(d.into()));
    if reg.redirect_uris.is_empty() || reg.redirect_uris.len() > 10 {
        return Err(OAuthError::InvalidRedirectUri(
            "register between 1 and 10 redirect_uris".into(),
        ));
    }
    for uri in &reg.redirect_uris {
        validate_redirect_uri(uri)?;
    }
    let method = reg
        .token_endpoint_auth_method
        .as_deref()
        .unwrap_or(AUTH_METHOD_NONE);
    if ![AUTH_METHOD_NONE, AUTH_METHOD_POST, AUTH_METHOD_BASIC].contains(&method) {
        return meta(
            "token_endpoint_auth_method must be none, client_secret_post or client_secret_basic",
        );
    }
    if let Some(grants) = &reg.grant_types
        && grants
            .iter()
            .any(|g| g != "authorization_code" && g != "refresh_token")
    {
        return meta("grant_types may only contain authorization_code and refresh_token");
    }
    if let Some(types) = &reg.response_types
        && types.iter().any(|t| t != "code")
    {
        return meta("response_types may only contain code");
    }
    let scope = super::parse_scope_param(reg.scope.as_deref())
        .map_err(|e| OAuthError::InvalidClientMetadata(e.to_string()))?
        .join(" ");
    let name = reg
        .client_name
        .as_deref()
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .unwrap_or("MCP client");
    let name: String = name.chars().filter(|c| !c.is_control()).take(100).collect();
    let client_uri = clean_optional_uri(reg.client_uri)?;
    let logo_uri = clean_optional_uri(reg.logo_uri)?;

    // Forget abandoned registrations (never authorized) after a week.
    sqlx::query(
        r#"DELETE FROM oauth_clients c WHERE c.created_at < now() - interval '7 days'
           AND NOT EXISTS (SELECT 1 FROM oauth_grants g WHERE g.client_id = c.id)"#,
    )
    .execute(db)
    .await?;

    let id = new_id(CLIENT_ID_PREFIX);
    let secret = if method == AUTH_METHOD_NONE {
        None
    } else {
        Some(format!("{OAUTH_CLIENT_SECRET_PREFIX}{}", random_secret()?))
    };
    let client: OAuthClient = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        r#"INSERT INTO oauth_clients (id, client_name, client_uri, logo_uri, redirect_uris,
             token_endpoint_auth_method, secret_hash, scope)
           VALUES ($1, $2, $3, $4, $5, $6, $7, $8) RETURNING {CLIENT_COLUMNS}"#
    )))
    .bind(&id)
    .bind(&name)
    .bind(client_uri)
    .bind(logo_uri)
    .bind(&reg.redirect_uris)
    .bind(method)
    .bind(secret.as_deref().map(hash_secret))
    .bind(&scope)
    .fetch_one(db)
    .await?;
    Ok(RegisteredClient {
        client,
        client_secret: secret,
    })
}

pub async fn get_client(db: &Db, client_id: &str) -> OAuthResult<Option<OAuthClient>> {
    if client_id.len() > 64 {
        return Ok(None);
    }
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {CLIENT_COLUMNS} FROM oauth_clients WHERE id = $1"
    )))
    .bind(client_id)
    .fetch_optional(db)
    .await?)
}

/// Authenticate a client at the token/revocation endpoints. Public clients
/// must not send a secret; confidential ones must send the right one.
pub async fn authenticate_client(
    db: &Db,
    client_id: &str,
    client_secret: Option<&str>,
) -> OAuthResult<OAuthClient> {
    let client = get_client(db, client_id)
        .await?
        .ok_or(OAuthError::InvalidClient)?;
    let hash: Option<String> =
        sqlx::query_scalar("SELECT secret_hash FROM oauth_clients WHERE id = $1")
            .bind(client_id)
            .fetch_one(db)
            .await?;
    match (hash, client_secret) {
        (None, None) => Ok(client),
        (Some(hash), Some(secret)) => {
            let secret = secret
                .strip_prefix(OAUTH_CLIENT_SECRET_PREFIX)
                .ok_or(OAuthError::InvalidClient)?;
            if verify_secret(secret, &hash) {
                Ok(client)
            } else {
                Err(OAuthError::InvalidClient)
            }
        }
        _ => Err(OAuthError::InvalidClient),
    }
}

/// Is `redirect_uri` one of the client's registered URIs (exact match)?
pub fn redirect_uri_registered(client: &OAuthClient, redirect_uri: &str) -> bool {
    client.redirect_uris.iter().any(|u| u == redirect_uri)
}

/// RFC 7636 `code_challenge` / `code_verifier` syntax: 43–128 unreserved chars.
fn pkce_syntax_ok(s: &str) -> bool {
    (43..=128).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~'))
}

/// Base64url without padding.
fn base64url(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = (u32::from(chunk[0]) << 16)
            | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8)
            | u32::from(*chunk.get(2).unwrap_or(&0));
        let chars = chunk.len() + 1;
        for i in 0..chars {
            out.push(ALPHABET[((n >> (18 - 6 * i)) & 63) as usize] as char);
        }
    }
    out
}

/// `BASE64URL(SHA256(verifier))`, the S256 challenge for a verifier.
pub fn pkce_s256(verifier: &str) -> String {
    base64url(&Sha256::digest(verifier.as_bytes()))
}

/// A validated authorization request, ready for the consent decision.
#[derive(Debug, Clone)]
pub struct AuthorizationRequest {
    pub client_id: String,
    pub redirect_uri: String,
    pub scopes: Vec<String>,
    pub code_challenge: String,
    pub resource: Option<String>,
}

/// Check an authorization request's client, redirect URI, PKCE parameters and
/// scopes. Errors about the client or redirect URI must be shown to the user
/// (never redirected); the rest may be redirected back to the client.
pub async fn validate_authorization_request(
    db: &Db,
    client_id: &str,
    redirect_uri: &str,
    response_type: &str,
    code_challenge: &str,
    code_challenge_method: &str,
    scope: Option<&str>,
) -> OAuthResult<(OAuthClient, Vec<String>)> {
    let client = get_client(db, client_id)
        .await?
        .ok_or(OAuthError::InvalidClient)?;
    if !redirect_uri_registered(&client, redirect_uri) {
        return Err(OAuthError::InvalidRedirectUri(
            "redirect_uri is not registered for this client".into(),
        ));
    }
    if response_type != "code" {
        return Err(OAuthError::InvalidRequest(
            "response_type must be code".into(),
        ));
    }
    if code_challenge_method != "S256" {
        return Err(OAuthError::InvalidRequest(
            "code_challenge_method must be S256".into(),
        ));
    }
    if !pkce_syntax_ok(code_challenge) {
        return Err(OAuthError::InvalidRequest(
            "a PKCE code_challenge is required".into(),
        ));
    }
    let scopes =
        super::parse_scope_param(scope).map_err(|e| OAuthError::InvalidScope(e.to_string()))?;
    Ok((client, scopes))
}

/// Record the teammate's consent and issue a single-use authorization code.
pub async fn create_authorization_code(
    db: &Db,
    teammate_id: &str,
    req: &AuthorizationRequest,
) -> OAuthResult<String> {
    let scopes = normalize_scopes(&req.scopes)?;
    let mut tx = db.begin().await?;
    // One live grant per client, teammate and resource: re-authorizing updates it.
    let existing: Option<String> = sqlx::query_scalar(
        r#"SELECT id FROM oauth_grants WHERE client_id = $1 AND teammate_id = $2
           AND resource IS NOT DISTINCT FROM $3 AND revoked_at IS NULL
           ORDER BY created_at DESC LIMIT 1"#,
    )
    .bind(&req.client_id)
    .bind(teammate_id)
    .bind(&req.resource)
    .fetch_optional(&mut *tx)
    .await?;
    let grant_id = match existing {
        Some(id) => {
            sqlx::query("UPDATE oauth_grants SET scopes = $2 WHERE id = $1")
                .bind(&id)
                .bind(&scopes)
                .execute(&mut *tx)
                .await?;
            id
        }
        None => {
            let id = new_id(GRANT_ID_PREFIX);
            sqlx::query(
                r#"INSERT INTO oauth_grants (id, client_id, teammate_id, scopes, resource)
                   VALUES ($1, $2, $3, $4, $5)"#,
            )
            .bind(&id)
            .bind(&req.client_id)
            .bind(teammate_id)
            .bind(&scopes)
            .bind(&req.resource)
            .execute(&mut *tx)
            .await?;
            id
        }
    };
    let code_id = new_id(CODE_ID_PREFIX);
    let secret = random_secret()?;
    sqlx::query(
        r#"INSERT INTO oauth_codes (id, grant_id, secret_hash, redirect_uri, code_challenge, expires_at)
           VALUES ($1, $2, $3, $4, $5, $6)"#,
    )
    .bind(&code_id)
    .bind(&grant_id)
    .bind(hash_secret(&secret))
    .bind(&req.redirect_uri)
    .bind(&req.code_challenge)
    .bind(Utc::now() + Duration::seconds(CODE_TTL_SECS))
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(format!("{OAUTH_CODE_PREFIX}{code_id}_{secret}"))
}

/// Tokens returned by the token endpoint.
#[derive(Debug, Clone, Serialize)]
pub struct TokenResponse {
    pub access_token: String,
    pub token_type: &'static str,
    pub expires_in: i64,
    pub refresh_token: String,
    pub scope: String,
}

async fn issue_tokens(
    conn: &mut sqlx::PgConnection,
    grant_id: &str,
    scopes: &[String],
) -> OAuthResult<(TokenResponse, String)> {
    let access_id = new_id(TOKEN_ID_PREFIX);
    let refresh_id = new_id(TOKEN_ID_PREFIX);
    let access_secret = random_secret()?;
    let refresh_secret = random_secret()?;
    let now = Utc::now();
    for (id, kind, secret, expires) in [
        (
            &access_id,
            "access",
            &access_secret,
            now + Duration::seconds(ACCESS_TOKEN_TTL_SECS),
        ),
        (
            &refresh_id,
            "refresh",
            &refresh_secret,
            now + Duration::days(REFRESH_TOKEN_TTL_DAYS),
        ),
    ] {
        sqlx::query(
            r#"INSERT INTO oauth_tokens (id, grant_id, kind, secret_hash, expires_at)
               VALUES ($1, $2, $3, $4, $5)"#,
        )
        .bind(id)
        .bind(grant_id)
        .bind(kind)
        .bind(hash_secret(secret))
        .bind(expires)
        .execute(&mut *conn)
        .await?;
    }
    Ok((
        TokenResponse {
            access_token: format!("{OAUTH_ACCESS_PREFIX}{access_id}_{access_secret}"),
            token_type: "Bearer",
            expires_in: ACCESS_TOKEN_TTL_SECS,
            refresh_token: format!("{OAUTH_REFRESH_PREFIX}{refresh_id}_{refresh_secret}"),
            scope: scopes.join(" "),
        },
        refresh_id,
    ))
}

/// Revoke a grant and every token issued under it.
async fn revoke_grant_tokens(db: &Db, grant_id: &str) -> OAuthResult<()> {
    let mut tx = db.begin().await?;
    sqlx::query("UPDATE oauth_grants SET revoked_at = COALESCE(revoked_at, now()) WHERE id = $1")
        .bind(grant_id)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "UPDATE oauth_tokens SET revoked_at = COALESCE(revoked_at, now()) WHERE grant_id = $1",
    )
    .bind(grant_id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// `grant_type=authorization_code`: redeem a code (once) with its PKCE verifier.
pub async fn exchange_code(
    db: &Db,
    client: &OAuthClient,
    code: &str,
    redirect_uri: &str,
    code_verifier: &str,
    resource: Option<&str>,
) -> OAuthResult<TokenResponse> {
    let invalid =
        || OAuthError::InvalidGrant("the authorization code is invalid or expired".into());
    let (code_id, secret) = split_token(code, OAUTH_CODE_PREFIX).ok_or_else(invalid)?;
    type Row = (
        String,
        String,
        String,
        String,
        DateTime<Utc>,
        Option<DateTime<Utc>>,
        String,
        Option<DateTime<Utc>>,
        Vec<String>,
        Option<String>,
    );
    let row: Option<Row> = sqlx::query_as(
        r#"SELECT c.grant_id, c.secret_hash, c.redirect_uri, c.code_challenge, c.expires_at,
                  c.used_at, g.client_id, g.revoked_at, g.scopes, g.resource
           FROM oauth_codes c JOIN oauth_grants g ON g.id = c.grant_id WHERE c.id = $1"#,
    )
    .bind(code_id)
    .fetch_optional(db)
    .await?;
    let Some((
        grant_id,
        hash,
        code_redirect,
        challenge,
        expires,
        used,
        client_id,
        revoked,
        scopes,
        grant_resource,
    )) = row
    else {
        return Err(invalid());
    };
    if !verify_secret(secret, &hash) || client_id != client.id {
        return Err(invalid());
    }
    if used.is_some() {
        // A replayed code: revoke everything issued from it (RFC 6749 §4.1.2).
        revoke_grant_tokens(db, &grant_id).await?;
        return Err(invalid());
    }
    if revoked.is_some() || expires <= Utc::now() {
        return Err(invalid());
    }
    if code_redirect != redirect_uri {
        return Err(OAuthError::InvalidGrant(
            "redirect_uri does not match the authorization request".into(),
        ));
    }
    if !pkce_syntax_ok(code_verifier)
        || !constant_time_eq(pkce_s256(code_verifier).as_bytes(), challenge.as_bytes())
    {
        return Err(OAuthError::InvalidGrant("PKCE verification failed".into()));
    }
    if let (Some(asked), Some(granted)) = (resource, grant_resource.as_deref())
        && asked != granted
    {
        return Err(OAuthError::InvalidGrant(
            "resource does not match the authorization request".into(),
        ));
    }
    let mut tx = db.begin().await?;
    let claimed: Option<String> = sqlx::query_scalar(
        "UPDATE oauth_codes SET used_at = now() WHERE id = $1 AND used_at IS NULL RETURNING id",
    )
    .bind(code_id)
    .fetch_optional(&mut *tx)
    .await?;
    if claimed.is_none() {
        return Err(invalid());
    }
    let (tokens, _) = issue_tokens(&mut tx, &grant_id, &scopes).await?;
    tx.commit().await?;
    Ok(tokens)
}

/// `grant_type=refresh_token`: rotate a refresh token. Presenting a refresh
/// token that was already rotated revokes the whole grant (token theft).
pub async fn refresh_tokens(
    db: &Db,
    client: &OAuthClient,
    refresh_token: &str,
    scope: Option<&str>,
) -> OAuthResult<TokenResponse> {
    let invalid = || OAuthError::InvalidGrant("the refresh token is invalid or expired".into());
    let (token_id, secret) =
        split_token(refresh_token, OAUTH_REFRESH_PREFIX).ok_or_else(invalid)?;
    type Row = (
        String,
        String,
        DateTime<Utc>,
        Option<String>,
        Option<DateTime<Utc>>,
        String,
        Option<DateTime<Utc>>,
        Vec<String>,
    );
    let row: Option<Row> = sqlx::query_as(
        r#"SELECT t.grant_id, t.secret_hash, t.expires_at, t.replaced_by, t.revoked_at,
                  g.client_id, g.revoked_at, g.scopes
           FROM oauth_tokens t JOIN oauth_grants g ON g.id = t.grant_id
           WHERE t.id = $1 AND t.kind = 'refresh'"#,
    )
    .bind(token_id)
    .fetch_optional(db)
    .await?;
    let Some((grant_id, hash, expires, replaced_by, revoked, client_id, grant_revoked, scopes)) =
        row
    else {
        return Err(invalid());
    };
    if !verify_secret(secret, &hash) || client_id != client.id {
        return Err(invalid());
    }
    if replaced_by.is_some() {
        revoke_grant_tokens(db, &grant_id).await?;
        return Err(invalid());
    }
    if revoked.is_some() || grant_revoked.is_some() || expires <= Utc::now() {
        return Err(invalid());
    }
    // A narrower scope may be asked for, never a wider one.
    let scopes = match scope.map(str::trim).filter(|s| !s.is_empty()) {
        None => scopes,
        Some(s) => {
            let asked = super::parse_scope_param(Some(s))
                .map_err(|e| OAuthError::InvalidScope(e.to_string()))?;
            if asked.iter().any(|a| !scopes.contains(a)) {
                return Err(OAuthError::InvalidScope(
                    "scope exceeds what was granted".into(),
                ));
            }
            sqlx::query("UPDATE oauth_grants SET scopes = $2 WHERE id = $1")
                .bind(&grant_id)
                .bind(&asked)
                .execute(db)
                .await?;
            asked
        }
    };
    let mut tx = db.begin().await?;
    let (tokens, new_refresh_id) = issue_tokens(&mut tx, &grant_id, &scopes).await?;
    let rotated: Option<String> = sqlx::query_scalar(
        r#"UPDATE oauth_tokens SET revoked_at = now(), replaced_by = $2
           WHERE id = $1 AND replaced_by IS NULL AND revoked_at IS NULL RETURNING id"#,
    )
    .bind(token_id)
    .bind(&new_refresh_id)
    .fetch_optional(&mut *tx)
    .await?;
    if rotated.is_none() {
        // Lost a race with a concurrent refresh of the same token.
        return Err(invalid());
    }
    tx.commit().await?;
    Ok(tokens)
}

/// RFC 7009 revocation. Unknown or foreign tokens are ignored (the endpoint
/// answers 200 either way). Revoking a refresh token revokes the grant.
pub async fn revoke_token(db: &Db, client: &OAuthClient, token: &str) -> OAuthResult<()> {
    let parsed = split_token(token, OAUTH_ACCESS_PREFIX)
        .map(|p| (p, "access"))
        .or_else(|| split_token(token, OAUTH_REFRESH_PREFIX).map(|p| (p, "refresh")));
    let Some(((id, secret), kind)) = parsed else {
        return Ok(());
    };
    let row: Option<(String, String, String)> = sqlx::query_as(
        r#"SELECT t.grant_id, t.secret_hash, g.client_id FROM oauth_tokens t
           JOIN oauth_grants g ON g.id = t.grant_id WHERE t.id = $1 AND t.kind = $2"#,
    )
    .bind(id)
    .bind(kind)
    .fetch_optional(db)
    .await?;
    let Some((grant_id, hash, client_id)) = row else {
        return Ok(());
    };
    if client_id != client.id || !verify_secret(secret, &hash) {
        return Ok(());
    }
    if kind == "refresh" {
        revoke_grant_tokens(db, &grant_id).await
    } else {
        sqlx::query(
            "UPDATE oauth_tokens SET revoked_at = COALESCE(revoked_at, now()) WHERE id = $1",
        )
        .bind(id)
        .execute(db)
        .await?;
        Ok(())
    }
}

pub(super) async fn authenticate_access_token(
    db: &Db,
    id: &str,
    secret: &str,
) -> crate::Result<Option<TokenIdentity>> {
    type Row = (
        String,
        String,
        String,
        Vec<String>,
        String,
        Option<DateTime<Utc>>,
    );
    let row: Option<Row> = sqlx::query_as(
        r#"SELECT t.secret_hash, g.id, g.teammate_id, g.scopes, g.client_id, g.last_used_at
           FROM oauth_tokens t JOIN oauth_grants g ON g.id = t.grant_id
           WHERE t.id = $1 AND t.kind = 'access' AND t.revoked_at IS NULL
             AND t.expires_at > now() AND g.revoked_at IS NULL"#,
    )
    .bind(id)
    .fetch_optional(db)
    .await?;
    let Some((hash, grant_id, teammate_id, scopes, client_id, last_used)) = row else {
        return Ok(None);
    };
    if !verify_secret(secret, &hash) {
        return Ok(None);
    }
    touch(db, "oauth_grants", &grant_id, last_used).await?;
    Ok(Some(TokenIdentity {
        teammate_id,
        token_id: id.to_owned(),
        kind: TokenKind::OAuth,
        scopes,
        client_id: Some(client_id),
    }))
}

/// An OAuth app the teammate has authorized (a live grant).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct AuthorizedApp {
    /// The grant id.
    pub id: String,
    pub client_id: String,
    pub client_name: String,
    pub client_uri: Option<String>,
    pub scopes: Vec<String>,
    pub created_at: DateTime<Utc>,
    pub last_used_at: Option<DateTime<Utc>>,
}

pub async fn list_authorized_apps(db: &Db, teammate_id: &str) -> crate::Result<Vec<AuthorizedApp>> {
    Ok(sqlx::query_as(
        r#"SELECT g.id, g.client_id, c.client_name, c.client_uri, g.scopes, g.created_at, g.last_used_at
           FROM oauth_grants g JOIN oauth_clients c ON c.id = g.client_id
           WHERE g.teammate_id = $1 AND g.revoked_at IS NULL
           ORDER BY g.created_at DESC, g.id DESC"#,
    )
    .bind(teammate_id)
    .fetch_all(db)
    .await?)
}

/// Revoke an authorized app (its grant and all of its tokens).
pub async fn revoke_authorized_app(
    db: &Db,
    teammate_id: &str,
    grant_id: &str,
) -> crate::Result<AuthorizedApp> {
    let app: AuthorizedApp = sqlx::query_as(
        r#"SELECT g.id, g.client_id, c.client_name, c.client_uri, g.scopes, g.created_at, g.last_used_at
           FROM oauth_grants g JOIN oauth_clients c ON c.id = g.client_id
           WHERE g.id = $1 AND g.teammate_id = $2"#,
    )
    .bind(grant_id)
    .bind(teammate_id)
    .fetch_optional(db)
    .await?
    .ok_or_else(|| Error::NotFound(format!("authorized app {grant_id}")))?;
    revoke_grant_tokens(db, grant_id)
        .await
        .map_err(|e| match e {
            OAuthError::Server(e) => e,
            other => Error::Internal(other.description()),
        })?;
    Ok(app)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pkce_matches_rfc_7636_example() {
        assert_eq!(
            pkce_s256("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
        assert_eq!(base64url(b"f"), "Zg");
        assert_eq!(base64url(b"fo"), "Zm8");
        assert_eq!(base64url(b"foo"), "Zm9v");
    }

    #[test]
    fn redirect_uris() {
        for ok in [
            "https://claude.ai/api/mcp/auth_callback",
            "http://localhost:33418/callback",
            "http://127.0.0.1/cb",
            "http://[::1]:8080/cb",
            "com.example.app:/oauth",
            "cursor://anysphere.cursor-retrieval/oauth/callback",
        ] {
            assert!(validate_redirect_uri(ok).is_ok(), "{ok}");
        }
        for bad in [
            "http://example.com/cb",
            "https://x.test/cb#frag",
            "javascript:alert(1)",
            "/relative",
            "https://user@evil.test/",
            "data:text/html,hi",
            "http://localhost.evil.test/cb",
        ] {
            assert!(validate_redirect_uri(bad).is_err(), "{bad}");
        }
    }
}
