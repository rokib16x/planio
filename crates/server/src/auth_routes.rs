//! REST endpoints for sign-up, log-in, refresh and log-out.
//!
//! Tokens are set as HttpOnly cookies (`planio_access`, `planio_refresh`) and the
//! access token is also returned in the body for non-browser clients.

use axum::{
    Json, Router,
    body::Bytes,
    extract::{Query, State},
    http::{Extensions, HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
    routing::post,
};
use planio_core::{Error, auth, id::Prefixed, models, onboarding, repo::ops::rate_limit};
use serde::{Deserialize, Serialize};

use crate::{AppState, security_routes};

pub const ACCESS_COOKIE: &str = "planio_access";
pub const REFRESH_COOKIE: &str = "planio_refresh";

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/signup", post(signup))
        .route("/login", post(login))
        .route("/refresh", post(refresh))
        .route("/logout", post(logout))
        .route("/revoke_refresh_tokens", post(revoke_all))
}

#[derive(Deserialize)]
struct SignupBody {
    name: String,
    email: String,
    password: String,
}

#[derive(Deserialize)]
struct LoginBody {
    email: String,
    password: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AuthResponse {
    teammate_id: String,
    access_token: String,
}

pub struct ApiError(Error);

impl From<Error> for ApiError {
    fn from(e: Error) -> Self {
        Self(e)
    }
}

/// User-facing message for an auth error (never leaks internals).
pub(crate) fn public_message(e: &Error) -> String {
    match e {
        Error::Conflict(_) => "an account with this email already exists".to_owned(),
        Error::Internal(_) => "something went wrong".to_owned(),
        // The bare reason, without the internal "invalid input:" prefix.
        Error::Invalid(reason) => reason.clone(),
        other => other.to_string(),
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let status = match self.0 {
            Error::Unauthorized => StatusCode::UNAUTHORIZED,
            Error::Forbidden => StatusCode::FORBIDDEN,
            Error::NotFound(_) => StatusCode::NOT_FOUND,
            Error::Invalid(_) => StatusCode::BAD_REQUEST,
            Error::Conflict(_) => StatusCode::CONFLICT,
            Error::Internal(_) => StatusCode::INTERNAL_SERVER_ERROR,
        };
        let message = public_message(&self.0);
        (status, Json(serde_json::json!({ "error": message }))).into_response()
    }
}

fn user_agent(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
}

/// `Set-Cookie` values for a fresh pair of tokens. The refresh cookie is sent
/// on every same-site request (`Path=/`) so server rendering can refresh an
/// expired access token without bouncing through the login page.
pub fn cookie_values(state: &AppState, tokens: &auth::Tokens) -> [String; 2] {
    let secure = if state.secure_cookies { "; Secure" } else { "" };
    [
        format!(
            "{ACCESS_COOKIE}={}; HttpOnly; SameSite=Lax; Path=/; Max-Age={}{secure}",
            tokens.access_token,
            auth::ACCESS_TOKEN_TTL_MINUTES * 60
        ),
        format!(
            "{REFRESH_COOKIE}={}; HttpOnly; SameSite=Strict; Path=/; Max-Age={}{secure}",
            tokens.refresh_token,
            auth::REFRESH_TOKEN_TTL_DAYS * 86_400
        ),
    ]
}

fn with_cookies(state: &AppState, tokens: auth::Tokens) -> Response {
    let cookies = cookie_values(state, &tokens);
    let mut res = Json(AuthResponse {
        teammate_id: tokens.teammate_id,
        access_token: tokens.access_token,
    })
    .into_response();
    for c in cookies {
        if let Ok(v) = HeaderValue::from_str(&c) {
            res.headers_mut().append(header::SET_COOKIE, v);
        }
    }
    res
}

fn clear_cookies() -> Response {
    let mut res = StatusCode::NO_CONTENT.into_response();
    for c in [
        format!("{ACCESS_COOKIE}=; HttpOnly; Path=/; Max-Age=0"),
        format!("{REFRESH_COOKIE}=; HttpOnly; Path=/; Max-Age=0"),
        // Clears cookies set before the refresh cookie moved to `Path=/`.
        format!("{REFRESH_COOKIE}=; HttpOnly; Path=/api/auth; Max-Age=0"),
    ] {
        res.headers_mut()
            .append(header::SET_COOKIE, HeaderValue::from_str(&c).unwrap());
    }
    res
}

pub fn cookie<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|kv| kv.trim().split_once('='))
        .find(|(k, _)| *k == name)
        .map(|(_, v)| v)
}

async fn signup_tokens(
    state: &AppState,
    headers: &HeaderMap,
    body: SignupBody,
) -> Result<auth::Tokens, Error> {
    let name = body.name.trim();
    if name.is_empty() || name.chars().count() > 255 {
        return Err(Error::Invalid("enter your name".into()));
    }
    let email = auth::normalize_email(&body.email)?;
    let hash = auth::hash_password(&body.password)?;
    let teammate_id = models::Teammate::new_id();
    let inserted = sqlx::query(
        r#"INSERT INTO teammates (id, name, email, image, password_hash) VALUES ($1, $2, $3, '', $4)"#,
    )
    .bind(&teammate_id)
    .bind(name)
    .bind(&email)
    .bind(&hash)
    .execute(&state.db)
    .await
    .map_err(Error::from);
    let teammate_id = match inserted {
        Ok(_) => teammate_id,
        // A placeholder teammate (created by `createTeammate`, never signed
        // in, no password or SSO identity) is claimed by signing up, so
        // nobody can block an email address by creating one first.
        Err(Error::Conflict(_)) => sqlx::query_scalar::<_, String>(
            r#"UPDATE teammates t SET name = $2, password_hash = $3, updated_at = now()
               WHERE lower(t.email) = $1 AND t.password_hash IS NULL
                 AND NOT EXISTS (SELECT 1 FROM sso_identities s WHERE s.teammate_id = t.id)
                 AND NOT EXISTS (SELECT 1 FROM sessions s WHERE s.teammate_id = t.id)
               RETURNING id"#,
        )
        .bind(&email)
        .bind(name)
        .bind(&hash)
        .fetch_optional(&state.db)
        .await
        .map_err(Error::from)?
        .ok_or_else(|| Error::Conflict("email taken".into()))?,
        Err(e) => return Err(e),
    };
    onboarding::provision_teammate(&state.db, &teammate_id, name).await?;
    planio_core::repo::security::audit::record_quietly(
        &state.db,
        &planio_core::repo::security::audit::AuditContext::actor(&teammate_id),
        planio_core::repo::security::audit::NewEvent::new(
            planio_core::repo::security::audit::action::SIGNUP,
        )
        .target("teammate", &teammate_id)
        .meta(serde_json::json!({ "method": "password" })),
    )
    .await;
    auth::create_session(&state.db, &state.keys, &teammate_id, user_agent(headers)).await
}

async fn signup(
    State(state): State<AppState>,
    Query(q): Query<NextQuery>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let form = is_form(&headers);
    let result = match parse_body::<SignupBody>(form, &body) {
        Ok(body) => signup_tokens(&state, &headers, body).await,
        Err(e) => Err(e),
    };
    respond(&state, form, "/signup", &q, result)
}

/// Failed log-ins allowed per email: 10 within 15 minutes before `429`.
/// Counted in Postgres (`repo::ops::rate_limit`), so the limit holds across
/// every instance.
const LOGIN_LIMIT: rate_limit::Limit =
    rate_limit::Limit::new("login", std::time::Duration::from_secs(15 * 60), 10);

/// Recent failures for `key`; a database error counts as none (logged), the
/// log-in itself needs the database anyway.
async fn too_many_failures(state: &AppState, key: &str) -> bool {
    rate_limit::exceeded(&state.db, &LOGIN_LIMIT, key)
        .await
        .unwrap_or_else(|e| {
            tracing::warn!(error = %e, "login rate limit check failed");
            false
        })
}

async fn record_failure(state: &AppState, key: &str) {
    if let Err(e) = rate_limit::hit(&state.db, &LOGIN_LIMIT, key).await {
        tracing::warn!(error = %e, "could not record a failed log-in");
    }
}

async fn clear_failures(state: &AppState, key: &str) {
    if let Err(e) = rate_limit::clear(&state.db, &LOGIN_LIMIT, key).await {
        tracing::warn!(error = %e, "could not clear failed log-ins");
    }
}

/// Why a log-in failed.
enum LoginFailure {
    TooManyAttempts,
    Error(Error),
}

/// The password step. A second step (2FA, or a 2FA setup a workspace
/// requires) is decided by `security_routes::after_first_factor`.
async fn login_tokens(
    state: &AppState,
    ext: &Extensions,
    headers: &HeaderMap,
    body: LoginBody,
) -> Result<security_routes::FirstFactor, LoginFailure> {
    let key = auth::normalize_email(&body.email).map_err(LoginFailure::Error)?;
    if too_many_failures(state, &key).await {
        security_routes::audit_login_failure(state, ext, headers, &key, "rate_limited").await;
        return Err(LoginFailure::TooManyAttempts);
    }
    let teammate_id = match auth::authenticate(&state.db, &key, &body.password).await {
        Ok(id) => id,
        Err(e) => {
            if matches!(e, Error::Invalid(_)) {
                record_failure(state, &key).await;
                security_routes::audit_login_failure(state, ext, headers, &key, "bad_password")
                    .await;
            }
            return Err(LoginFailure::Error(e));
        }
    };
    clear_failures(state, &key).await;
    // Members of a workspace that requires SSO for their domain.
    if let Some(msg) = security_routes::sso_policy_error(state, &teammate_id)
        .await
        .map_err(LoginFailure::Error)?
    {
        security_routes::audit_login_failure(state, ext, headers, &key, "sso_required").await;
        return Err(LoginFailure::Error(Error::Invalid(msg)));
    }
    security_routes::after_first_factor(state, ext, headers, &teammate_id, "password")
        .await
        .map_err(LoginFailure::Error)
}

const TOO_MANY_ATTEMPTS: &str = "too many failed log-in attempts; try again in a few minutes";

async fn login(
    State(state): State<AppState>,
    Query(q): Query<NextQuery>,
    ext: Extensions,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let form = is_form(&headers);
    let result = match parse_body::<LoginBody>(form, &body) {
        Ok(body) => login_tokens(&state, &ext, &headers, body).await,
        Err(e) => Err(LoginFailure::Error(e)),
    };
    let result = match result {
        Ok(security_routes::FirstFactor::Session(tokens)) => Ok(tokens),
        Ok(security_routes::FirstFactor::Pending {
            token,
            purpose,
            can_skip,
        }) => {
            return if form {
                security_routes::pending_redirect(&state, &token, purpose, q.next.as_deref())
            } else {
                security_routes::pending_json(&state, &token, purpose, can_skip)
            };
        }
        Err(e) => Err(e),
    };
    match result {
        Err(LoginFailure::TooManyAttempts) if form => {
            form_error_redirect("/login", &q, TOO_MANY_ATTEMPTS)
        }
        Err(LoginFailure::TooManyAttempts) => (
            StatusCode::TOO_MANY_REQUESTS,
            Json(serde_json::json!({ "error": TOO_MANY_ATTEMPTS })),
        )
            .into_response(),
        Err(LoginFailure::Error(e)) => respond(&state, form, "/login", &q, Err(e)),
        Ok(tokens) => respond(&state, form, "/login", &q, Ok(tokens)),
    }
}

#[derive(Deserialize, Default)]
pub struct NextQuery {
    pub(crate) next: Option<String>,
}

/// A same-site path to continue to (mirrors the app's `auth::safe_next`).
pub(crate) fn safe_next(next: Option<&str>) -> &str {
    match next {
        Some(n)
            if n.starts_with('/')
                && !n.starts_with("//")
                && !n.contains('\\')
                // Browsers drop tabs and newlines: `/\t/evil.com` → `//evil.com`.
                && !n.chars().any(char::is_control)
                && !n.starts_with("/login")
                && !n.starts_with("/signup") =>
        {
            n
        }
        _ => "/my_tasks/list",
    }
}

/// Native `<form method="post">` submissions (before hydration or without JS)
/// send `application/x-www-form-urlencoded`; the app and API clients send JSON.
pub(crate) fn is_form(headers: &HeaderMap) -> bool {
    headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.starts_with("application/x-www-form-urlencoded"))
}

fn parse_body<T: serde::de::DeserializeOwned>(form: bool, body: &[u8]) -> Result<T, Error> {
    let parsed = if form {
        serde_urlencoded::from_bytes(body).map_err(|e| e.to_string())
    } else {
        serde_json::from_slice(body).map_err(|e| e.to_string())
    };
    parsed.map_err(|_| Error::Invalid("enter all required fields".into()))
}

pub(crate) fn percent_encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

fn see_other(location: &str) -> Response {
    let mut res = StatusCode::SEE_OTHER.into_response();
    if let Ok(v) = HeaderValue::from_str(location) {
        res.headers_mut().insert(header::LOCATION, v);
    }
    res
}

/// Back to the form with the error shown (and the `next` target kept).
fn form_error_redirect(page: &str, q: &NextQuery, message: &str) -> Response {
    let mut location = format!("{page}?error={}", percent_encode(message));
    if let Some(next) = q.next.as_deref().filter(|n| safe_next(Some(n)) == *n) {
        location.push_str(&format!("&next={}", percent_encode(next)));
    }
    see_other(&location)
}

/// JSON clients get JSON; form posts get a 303 to `next` (or back to the form).
fn respond(
    state: &AppState,
    form: bool,
    page: &str,
    q: &NextQuery,
    result: Result<auth::Tokens, Error>,
) -> Response {
    match (form, result) {
        (false, Ok(tokens)) => with_cookies(state, tokens),
        (false, Err(e)) => ApiError(e).into_response(),
        (true, Err(e)) => form_error_redirect(page, q, &public_message(&e)),
        (true, Ok(tokens)) => {
            let mut res = see_other(safe_next(q.next.as_deref()));
            for c in cookie_values(state, &tokens) {
                if let Ok(v) = HeaderValue::from_str(&c) {
                    res.headers_mut().append(header::SET_COOKIE, v);
                }
            }
            res
        }
    }
}

async fn refresh(State(state): State<AppState>, headers: HeaderMap) -> Result<Response, ApiError> {
    let token = cookie(&headers, REFRESH_COOKIE).ok_or(Error::Unauthorized)?;
    let tokens = auth::refresh_session(&state.db, &state.keys, token).await?;
    Ok(with_cookies(&state, tokens))
}

async fn logout(State(state): State<AppState>, headers: HeaderMap) -> Result<Response, ApiError> {
    if let Some((session_id, _)) = cookie(&headers, REFRESH_COOKIE).and_then(|t| t.split_once('.'))
    {
        auth::revoke_session(&state.db, session_id).await?;
    }
    Ok(clear_cookies())
}

async fn revoke_all(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let viewer = crate::viewer_from_headers(&state, &headers);
    let id = viewer.teammate_id.ok_or(Error::Unauthorized)?;
    auth::revoke_all_sessions(&state.db, &id).await?;
    Ok(clear_cookies())
}
