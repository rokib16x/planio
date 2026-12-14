//! OAuth 2.1 authorization server for MCP clients (claude.ai custom
//! connectors, Claude Code, Claude Desktop via `mcp-remote`, …), following
//! the MCP authorization spec:
//!
//! - `GET /.well-known/oauth-protected-resource[/mcp]` (RFC 9728) for `/mcp`;
//! - `GET /.well-known/oauth-authorization-server` (RFC 8414);
//! - `POST /oauth/register`: dynamic client registration (RFC 7591);
//! - `GET /oauth/authorize`: the Leptos consent page (signed-in teammates);
//!   its form posts to `POST /oauth/authorize/decision`;
//! - `POST /oauth/token`: `authorization_code` (PKCE S256 only) and
//!   `refresh_token` (rotating) grants;
//! - `POST /oauth/revoke` (RFC 7009).
//!
//! Storage and every secret check live in `planio_core::repo::access::oauth`.

use std::{sync::OnceLock, time::Duration};

use axum::{
    Json, Router,
    body::Bytes,
    extract::{Request, State},
    http::{HeaderMap, HeaderValue, Method, StatusCode, header},
    middleware::Next,
    response::{Html, IntoResponse, Response},
    routing::{get, post},
};
use planio_core::repo::{
    access::{self as repo, OAuthError},
    ops::rate_limit::{self, Limit},
};
use serde::Deserialize;
use serde_json::json;
use tower_http::cors::{Any, CorsLayer};

use crate::{McpState, Principal};

/// The public origin of this server (`PUBLIC_URL`, e.g. `https://planio.example.com`),
/// or one derived from the request's `Host` (and `X-Forwarded-Proto`) in development.
pub fn base_url(headers: &HeaderMap) -> String {
    static PUBLIC_URL: OnceLock<Option<String>> = OnceLock::new();
    let configured = PUBLIC_URL.get_or_init(|| {
        std::env::var("PUBLIC_URL")
            .ok()
            .map(|u| u.trim().trim_end_matches('/').to_owned())
            .filter(|u| !u.is_empty())
    });
    if let Some(u) = configured {
        return u.clone();
    }
    let host = headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .filter(|h| {
            !h.is_empty()
                && h.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b".-:[]".contains(&b))
        })
        .unwrap_or("localhost");
    let proto = match headers
        .get("x-forwarded-proto")
        .and_then(|v| v.to_str().ok())
    {
        Some("https") => "https",
        _ => "http",
    };
    format!("{proto}://{host}")
}

/// The `WWW-Authenticate` challenge for unauthenticated `/mcp` requests.
pub fn www_authenticate(headers: &HeaderMap) -> String {
    format!(
        r#"Bearer resource_metadata="{}/.well-known/oauth-protected-resource", scope="read write""#,
        base_url(headers)
    )
}

pub fn router() -> Router<McpState> {
    // Metadata, registration, token and revocation are called by clients from
    // anywhere (including browser-based MCP inspectors): CORS without credentials.
    let cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods([Method::GET, Method::POST, Method::OPTIONS])
        .allow_headers([header::CONTENT_TYPE, header::AUTHORIZATION])
        .max_age(Duration::from_secs(3600));
    let public = Router::new()
        .route(
            "/.well-known/oauth-protected-resource",
            get(protected_resource_metadata),
        )
        .route(
            "/.well-known/oauth-protected-resource/mcp",
            get(protected_resource_metadata),
        )
        .route(
            "/.well-known/oauth-authorization-server",
            get(authorization_server_metadata),
        )
        .route(
            "/.well-known/oauth-authorization-server/mcp",
            get(authorization_server_metadata),
        )
        .route("/oauth/register", post(register))
        .route("/oauth/token", post(token))
        .route("/oauth/revoke", post(revoke))
        .layer(cors);
    Router::new()
        .merge(public)
        .route("/oauth/authorize/decision", post(decision))
}

fn no_store(mut res: Response) -> Response {
    let h = res.headers_mut();
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    h.insert(header::PRAGMA, HeaderValue::from_static("no-cache"));
    res
}

fn oauth_error(status: StatusCode, e: &OAuthError) -> Response {
    if let OAuthError::Server(inner) = e {
        tracing::error!(error = %inner, "oauth request failed");
    }
    let mut res = (
        status,
        Json(json!({ "error": e.code(), "error_description": e.description() })),
    )
        .into_response();
    if status == StatusCode::UNAUTHORIZED {
        res.headers_mut().insert(
            header::WWW_AUTHENTICATE,
            HeaderValue::from_static(r#"Basic realm="planio""#),
        );
    }
    no_store(res)
}

fn status_for(e: &OAuthError) -> StatusCode {
    match e {
        OAuthError::InvalidClient => StatusCode::UNAUTHORIZED,
        OAuthError::Server(_) => StatusCode::INTERNAL_SERVER_ERROR,
        _ => StatusCode::BAD_REQUEST,
    }
}

async fn protected_resource_metadata(headers: HeaderMap) -> Response {
    let base = base_url(&headers);
    Json(json!({
        "resource": format!("{base}/mcp"),
        "authorization_servers": [base],
        "scopes_supported": repo::ALL_SCOPES,
        "bearer_methods_supported": ["header"],
        "resource_name": "Planio",
    }))
    .into_response()
}

async fn authorization_server_metadata(headers: HeaderMap) -> Response {
    let base = base_url(&headers);
    Json(json!({
        "issuer": base,
        "authorization_endpoint": format!("{base}/oauth/authorize"),
        "token_endpoint": format!("{base}/oauth/token"),
        "registration_endpoint": format!("{base}/oauth/register"),
        "revocation_endpoint": format!("{base}/oauth/revoke"),
        "scopes_supported": repo::ALL_SCOPES,
        "response_types_supported": ["code"],
        "response_modes_supported": ["query"],
        "grant_types_supported": ["authorization_code", "refresh_token"],
        "code_challenge_methods_supported": ["S256"],
        "token_endpoint_auth_methods_supported": [
            repo::AUTH_METHOD_NONE, repo::AUTH_METHOD_POST, repo::AUTH_METHOD_BASIC
        ],
        "revocation_endpoint_auth_methods_supported": [
            repo::AUTH_METHOD_NONE, repo::AUTH_METHOD_POST, repo::AUTH_METHOD_BASIC
        ],
        "authorization_response_iss_parameter_supported": true,
    }))
    .into_response()
}

// ---------------------------------------------------------------- rate limits

/// Failed token/revocation requests per client id: 20 per 10 minutes.
const TOKEN_FAILURES: Limit = Limit::new("oauth_token", Duration::from_secs(600), 20);
/// Client registrations (all clients): 60 per 10 minutes.
const REGISTRATIONS: Limit = Limit::new("oauth_register", Duration::from_secs(600), 60);

/// Sliding-window limits shared by every instance (counted in Postgres,
/// `planio_core::repo::ops::rate_limit`). A database error lets the request
/// through (logged); the endpoint needs the database anyway.
async fn exceeded(state: &McpState, limit: &Limit, key: &str) -> bool {
    rate_limit::exceeded(&state.db, limit, key)
        .await
        .unwrap_or_else(|e| {
            tracing::warn!(error = %e, bucket = limit.bucket, "rate limit check failed");
            false
        })
}

async fn hit(state: &McpState, limit: &Limit, key: &str) {
    if let Err(e) = rate_limit::hit(&state.db, limit, key).await {
        tracing::warn!(error = %e, bucket = limit.bucket, "could not count a rate-limited request");
    }
}

fn too_many() -> Response {
    let mut res = (
        StatusCode::TOO_MANY_REQUESTS,
        Json(json!({
            "error": "invalid_request",
            "error_description": "too many failed attempts; try again later"
        })),
    )
        .into_response();
    res.headers_mut()
        .insert(header::RETRY_AFTER, HeaderValue::from_static("600"));
    no_store(res)
}

// ---------------------------------------------------------------- registration

async fn register(State(state): State<McpState>, body: Bytes) -> Response {
    if exceeded(&state, &REGISTRATIONS, "all").await {
        return too_many();
    }
    let reg: repo::ClientRegistration = match serde_json::from_slice(&body) {
        Ok(r) => r,
        Err(_) => {
            return oauth_error(
                StatusCode::BAD_REQUEST,
                &OAuthError::InvalidClientMetadata(
                    "expected a JSON client metadata document".into(),
                ),
            );
        }
    };
    match repo::register_client(&state.db, reg).await {
        Ok(registered) => {
            hit(&state, &REGISTRATIONS, "all").await;
            let c = registered.client;
            let mut body = json!({
                "client_id": c.id,
                "client_id_issued_at": c.created_at.timestamp(),
                "client_name": c.client_name,
                "redirect_uris": c.redirect_uris,
                "grant_types": ["authorization_code", "refresh_token"],
                "response_types": ["code"],
                "token_endpoint_auth_method": c.token_endpoint_auth_method,
                "scope": c.scope,
            });
            if let Some(uri) = c.client_uri {
                body["client_uri"] = json!(uri);
            }
            if let Some(uri) = c.logo_uri {
                body["logo_uri"] = json!(uri);
            }
            if let Some(secret) = registered.client_secret {
                body["client_secret"] = json!(secret);
                body["client_secret_expires_at"] = json!(0);
            }
            no_store((StatusCode::CREATED, Json(body)).into_response())
        }
        Err(e) => oauth_error(status_for(&e), &e),
    }
}

// ---------------------------------------------------------------- consent

#[derive(Deserialize, Default)]
struct DecisionForm {
    #[serde(default)]
    client_id: String,
    #[serde(default)]
    redirect_uri: String,
    #[serde(default)]
    response_type: String,
    scope: Option<String>,
    state: Option<String>,
    #[serde(default)]
    code_challenge: String,
    #[serde(default)]
    code_challenge_method: String,
    resource: Option<String>,
    #[serde(default)]
    decision: String,
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// A plain error page (for requests that must not be redirected back).
fn error_page(status: StatusCode, message: &str) -> Response {
    let body = format!(
        "<!DOCTYPE html><html lang=\"en\"><head><meta charset=\"utf-8\"><title>Authorization failed | Planio</title></head>\
         <body style=\"font-family:system-ui,sans-serif;max-width:32rem;margin:4rem auto;padding:0 1rem\">\
         <h1>Authorization failed</h1><p>{}</p><p><a href=\"/\">Back to Planio</a></p></body></html>",
        html_escape(message)
    );
    let mut res = (status, Html(body)).into_response();
    res.headers_mut().insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("frame-ancestors 'none'"),
    );
    no_store(res)
}

/// `application/x-www-form-urlencoded` value encoding.
fn form_encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// Redirect back to the client with `params` added to its redirect URI.
fn redirect_to_client(redirect_uri: &str, params: &[(&str, &str)]) -> Response {
    let mut location = redirect_uri.to_owned();
    for (k, v) in params {
        location.push(if location.contains('?') { '&' } else { '?' });
        location.push_str(k);
        location.push('=');
        location.push_str(&form_encode(v));
    }
    let mut res = StatusCode::SEE_OTHER.into_response();
    match HeaderValue::from_str(&location) {
        Ok(v) => {
            res.headers_mut().insert(header::LOCATION, v);
            no_store(res)
        }
        Err(_) => error_page(StatusCode::BAD_REQUEST, "invalid redirect URI"),
    }
}

/// Cross-site form posts can't carry the `SameSite=Lax` session cookie, and
/// browsers send `Origin` on POST: refuse any other origin as well.
fn same_origin(headers: &HeaderMap) -> bool {
    if let Some(site) = headers.get("sec-fetch-site").and_then(|v| v.to_str().ok())
        && site != "same-origin"
        && site != "none"
    {
        return false;
    }
    match headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()) {
        None => true,
        Some(origin) => {
            let base = base_url(headers);
            origin == base
                || headers
                    .get(header::HOST)
                    .and_then(|h| h.to_str().ok())
                    .is_some_and(|host| {
                        origin == format!("http://{host}") || origin == format!("https://{host}")
                    })
        }
    }
}

/// The consent page's Allow / Deny.
async fn decision(State(state): State<McpState>, headers: HeaderMap, body: Bytes) -> Response {
    if !same_origin(&headers) {
        return error_page(
            StatusCode::FORBIDDEN,
            "This request did not come from Planio.",
        );
    }
    let Some(teammate_id) = (state.session_viewer)(&headers) else {
        return error_page(
            StatusCode::UNAUTHORIZED,
            "Your session has expired. Go back to the app and start connecting again.",
        );
    };
    let form: DecisionForm = serde_urlencoded::from_bytes(&body).unwrap_or_default();
    let validated = repo::validate_authorization_request(
        &state.db,
        &form.client_id,
        &form.redirect_uri,
        &form.response_type,
        &form.code_challenge,
        &form.code_challenge_method,
        form.scope.as_deref(),
    )
    .await;
    let iss = base_url(&headers);
    let state_param = form.state.clone().unwrap_or_default();
    let mut extra: Vec<(&str, &str)> = Vec::new();
    if !state_param.is_empty() {
        extra.push(("state", &state_param));
    }
    extra.push(("iss", &iss));
    let scopes = match validated {
        Ok((_, scopes)) => scopes,
        Err(e @ (OAuthError::InvalidClient | OAuthError::InvalidRedirectUri(_))) => {
            return error_page(StatusCode::BAD_REQUEST, &e.description());
        }
        Err(OAuthError::Server(e)) => {
            tracing::error!(error = %e, "oauth authorize failed");
            return error_page(StatusCode::INTERNAL_SERVER_ERROR, "Something went wrong.");
        }
        Err(e) => {
            let desc = e.description();
            let mut params = vec![("error", e.code()), ("error_description", desc.as_str())];
            params.extend(extra.iter().copied());
            return redirect_to_client(&form.redirect_uri, &params);
        }
    };
    if form.decision != "allow" {
        let mut params = vec![
            ("error", "access_denied"),
            ("error_description", "the user denied access"),
        ];
        params.extend(extra.iter().copied());
        return redirect_to_client(&form.redirect_uri, &params);
    }
    let resource = form
        .resource
        .as_deref()
        .map(str::trim)
        .filter(|r| !r.is_empty() && r.len() <= 2000)
        .map(str::to_owned);
    let request = repo::AuthorizationRequest {
        client_id: form.client_id.clone(),
        redirect_uri: form.redirect_uri.clone(),
        scopes,
        code_challenge: form.code_challenge.clone(),
        resource,
    };
    match repo::create_authorization_code(&state.db, &teammate_id, &request).await {
        Ok(code) => {
            let mut params = vec![("code", code.as_str())];
            params.extend(extra.iter().copied());
            redirect_to_client(&form.redirect_uri, &params)
        }
        Err(e) => {
            tracing::error!(error = ?e.code(), "issuing an authorization code failed");
            error_page(StatusCode::INTERNAL_SERVER_ERROR, "Something went wrong.")
        }
    }
}

// ---------------------------------------------------------------- token + revoke

#[derive(Deserialize, Default)]
struct TokenForm {
    #[serde(default)]
    grant_type: String,
    code: Option<String>,
    redirect_uri: Option<String>,
    code_verifier: Option<String>,
    refresh_token: Option<String>,
    client_id: Option<String>,
    client_secret: Option<String>,
    resource: Option<String>,
    scope: Option<String>,
    // Revocation.
    token: Option<String>,
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < bytes.len() => {
                let hex = |b: u8| (b as char).to_digit(16);
                match (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                    (Some(h), Some(l)) => {
                        out.push((h * 16 + l) as u8);
                        i += 2;
                    }
                    _ => out.push(b'%'),
                }
            }
            b => out.push(b),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn base64_decode(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut buf = 0u32;
    let mut bits = 0;
    for c in s.bytes().filter(|c| *c != b'=') {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        buf = (buf << 6) | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
        }
    }
    Some(out)
}

/// Client credentials from `Authorization: Basic` (client_secret_basic) or
/// the form (client_secret_post / public clients).
fn client_credentials(headers: &HeaderMap, form: &TokenForm) -> Option<(String, Option<String>)> {
    if let Some(basic) = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Basic "))
    {
        let decoded = String::from_utf8(base64_decode(basic.trim())?).ok()?;
        let (id, secret) = decoded.split_once(':')?;
        return Some((percent_decode(id), Some(percent_decode(secret))));
    }
    let id = form.client_id.clone().filter(|c| !c.is_empty())?;
    Some((id, form.client_secret.clone().filter(|s| !s.is_empty())))
}

async fn token(State(state): State<McpState>, headers: HeaderMap, body: Bytes) -> Response {
    let form: TokenForm = match serde_urlencoded::from_bytes(&body) {
        Ok(f) => f,
        Err(_) => {
            return oauth_error(
                StatusCode::BAD_REQUEST,
                &OAuthError::InvalidRequest("expected a form-encoded body".into()),
            );
        }
    };
    let Some((client_id, secret)) = client_credentials(&headers, &form) else {
        return oauth_error(StatusCode::UNAUTHORIZED, &OAuthError::InvalidClient);
    };
    if exceeded(&state, &TOKEN_FAILURES, &client_id).await {
        return too_many();
    }
    let result = async {
        let client = repo::authenticate_client(&state.db, &client_id, secret.as_deref()).await?;
        match form.grant_type.as_str() {
            "authorization_code" => {
                let missing = |p: &str| OAuthError::InvalidRequest(format!("{p} is required"));
                repo::exchange_code(
                    &state.db,
                    &client,
                    form.code.as_deref().ok_or_else(|| missing("code"))?,
                    form.redirect_uri
                        .as_deref()
                        .ok_or_else(|| missing("redirect_uri"))?,
                    form.code_verifier
                        .as_deref()
                        .ok_or_else(|| missing("code_verifier"))?,
                    form.resource.as_deref(),
                )
                .await
            }
            "refresh_token" => {
                let refresh = form.refresh_token.as_deref().ok_or_else(|| {
                    OAuthError::InvalidRequest("refresh_token is required".into())
                })?;
                repo::refresh_tokens(&state.db, &client, refresh, form.scope.as_deref()).await
            }
            _ => Err(OAuthError::UnsupportedGrantType),
        }
    }
    .await;
    match result {
        Ok(tokens) => no_store(Json(tokens).into_response()),
        Err(e) => {
            if !matches!(e, OAuthError::Server(_)) {
                hit(&state, &TOKEN_FAILURES, &client_id).await;
            }
            oauth_error(status_for(&e), &e)
        }
    }
}

async fn revoke(State(state): State<McpState>, headers: HeaderMap, body: Bytes) -> Response {
    let form: TokenForm = serde_urlencoded::from_bytes(&body).unwrap_or_default();
    let Some((client_id, secret)) = client_credentials(&headers, &form) else {
        return oauth_error(StatusCode::UNAUTHORIZED, &OAuthError::InvalidClient);
    };
    if exceeded(&state, &TOKEN_FAILURES, &client_id).await {
        return too_many();
    }
    let client = match repo::authenticate_client(&state.db, &client_id, secret.as_deref()).await {
        Ok(c) => c,
        Err(e) => {
            hit(&state, &TOKEN_FAILURES, &client_id).await;
            return oauth_error(status_for(&e), &e);
        }
    };
    let Some(token) = form.token.filter(|t| !t.is_empty()) else {
        return oauth_error(
            StatusCode::BAD_REQUEST,
            &OAuthError::InvalidRequest("token is required".into()),
        );
    };
    match repo::revoke_token(&state.db, &client, &token).await {
        Ok(()) => no_store(StatusCode::OK.into_response()),
        Err(e) => oauth_error(status_for(&e), &e),
    }
}

// ---------------------------------------------------------------- /mcp gate

/// `/mcp` needs `Authorization: Bearer` with a Planio API token (or session
/// JWT); otherwise 401 pointing at the protected-resource metadata.
pub async fn mcp_auth(State(state): State<McpState>, mut req: Request, next: Next) -> Response {
    let Some(principal) = crate::authenticate_bearer(&state, req.headers()).await else {
        let mut res = (
            StatusCode::UNAUTHORIZED,
            Json(json!({
                "error": "invalid_token",
                "error_description": "sign in: send Authorization: Bearer <Planio token>"
            })),
        )
            .into_response();
        if let Ok(v) = HeaderValue::from_str(&www_authenticate(req.headers())) {
            res.headers_mut().insert(header::WWW_AUTHENTICATE, v);
        }
        return res;
    };
    req.extensions_mut().insert::<Principal>(principal);
    next.run(req).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decoders() {
        assert_eq!(base64_decode("YTpi").unwrap(), b"a:b");
        assert_eq!(base64_decode("YWJjZA==").unwrap(), b"abcd");
        assert_eq!(percent_decode("a%3Ab+c"), "a:b c");
        assert_eq!(percent_decode("100%"), "100%");
        assert_eq!(form_encode("a b&c"), "a%20b%26c");
    }
}
