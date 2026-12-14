//! Security over HTTP (`planio_core::repo::security`):
//!
//! - the second log-in step: after the password (or SSO) succeeds,
//!   [`after_first_factor`] either starts a session or hands out a signed,
//!   10-minute "2FA pending" state (`planio_2fa` cookie; JSON clients also
//!   get it as `challenge`). Then:
//!   - `POST /api/auth/login/2fa` (`code`, `remember`, JSON `challenge`):
//!     a TOTP or recovery code, or, when a workspace requires 2FA and it is
//!     off, the first code of the setup; "remember this device" sets the
//!     `planio_trusted_device` cookie (30 days);
//!   - `GET /api/auth/login/2fa/setup`: the authenticator secret and QR code
//!     for that required setup; `POST /api/auth/login/2fa/skip` skips it
//!     during the grace period;
//! - SSO: `GET|POST /auth/sso/{provider}/start[?next=]` (POST with
//!   `link=1` from Settings links the provider to the signed-in account) and
//!   `GET /auth/sso/{provider}/callback`; the `state` is bound to the browser
//!   with the `planio_sso` cookie (no login CSRF);
//! - `GET /api/exports/{id}/download`: a finished data export (requester);
//! - background jobs: exports, export expiry, audit retention, guest expiry.

use std::{net::SocketAddr, sync::Arc, time::Duration};

use axum::{
    Json, Router,
    body::{Body, Bytes},
    extract::{ConnectInfo, Path, Query, State},
    http::{Extensions, HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use planio_api::domains::security::RequestMeta;
use planio_core::{
    Error, auth,
    repo::{
        media::Media,
        security::{
            audit::{self, AuditContext, NewEvent, action},
            exports, guests, policy, sso,
            two_factor::{self, Method, Outcome},
        },
    },
};
use serde::Deserialize;
use serde_json::json;

use crate::{
    AppState,
    auth_routes::{self, ApiError, cookie},
};

pub const PENDING_COOKIE: &str = "planio_2fa";
pub const TRUSTED_DEVICE_COOKIE: &str = "planio_trusted_device";
pub const SSO_STATE_COOKIE: &str = "planio_sso";

pub fn auth_router() -> Router<AppState> {
    Router::new()
        .route("/login/2fa", post(second_factor))
        .route("/login/2fa/setup", get(setup_info))
        .route("/login/2fa/skip", post(skip_setup))
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/auth/sso/{provider}/start",
            get(sso_start).post(sso_start_post),
        )
        .route("/auth/sso/{provider}/callback", get(sso_callback))
        .route("/api/exports/{id}/download", get(download_export))
}

// ---------------------------------------------------------------------------
// Request metadata
// ---------------------------------------------------------------------------

/// Trust `X-Forwarded-For` only behind a proxy (`TRUST_PROXY_HEADERS=1`).
fn trust_proxy() -> bool {
    std::env::var("TRUST_PROXY_HEADERS").is_ok_and(|v| v == "1" || v == "true")
}

pub fn request_meta(ext: &Extensions, headers: &HeaderMap) -> RequestMeta {
    let forwarded = trust_proxy()
        .then(|| {
            headers
                .get("x-forwarded-for")
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.split(',').next())
                .map(|v| v.trim().to_owned())
        })
        .flatten();
    RequestMeta {
        ip: forwarded.or_else(|| {
            ext.get::<ConnectInfo<SocketAddr>>()
                .map(|c| c.0.ip().to_string())
        }),
        user_agent: headers
            .get(header::USER_AGENT)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned),
    }
}

pub fn audit_context(ext: &Extensions, headers: &HeaderMap, actor: Option<&str>) -> AuditContext {
    let meta = request_meta(ext, headers);
    AuditContext {
        actor_id: actor.map(str::to_owned),
        ip: meta.ip,
        user_agent: meta.user_agent,
    }
}

fn secure(state: &AppState) -> &'static str {
    if state.secure_cookies { "; Secure" } else { "" }
}

fn append_cookie(res: &mut Response, value: &str) {
    if let Ok(v) = HeaderValue::from_str(value) {
        res.headers_mut().append(header::SET_COOKIE, v);
    }
}

fn pending_cookie(state: &AppState, token: &str) -> String {
    format!(
        "{PENDING_COOKIE}={token}; HttpOnly; SameSite=Strict; Path=/; Max-Age={}{}",
        auth::PENDING_LOGIN_TTL_MINUTES * 60,
        secure(state)
    )
}

fn clear_pending_cookie() -> String {
    format!("{PENDING_COOKIE}=; HttpOnly; SameSite=Strict; Path=/; Max-Age=0")
}

fn trusted_cookie(state: &AppState, token: &str) -> String {
    format!(
        "{TRUSTED_DEVICE_COOKIE}={token}; HttpOnly; SameSite=Lax; Path=/; Max-Age={}{}",
        two_factor::TRUSTED_DEVICE_DAYS * 86_400,
        secure(state)
    )
}

// ---------------------------------------------------------------------------
// After the first factor
// ---------------------------------------------------------------------------

/// What happens after the password (or SSO) succeeded.
pub enum FirstFactor {
    /// Signed in.
    Session(auth::Tokens),
    /// A second step is needed (`purpose`: `two_factor` or `two_factor_setup`).
    Pending {
        token: String,
        purpose: &'static str,
        can_skip: bool,
    },
}

/// Decide the next step for a teammate whose first factor succeeded
/// (`method`: `password` or `sso:<provider>`), and audit a completed log-in.
pub async fn after_first_factor(
    state: &AppState,
    ext: &Extensions,
    headers: &HeaderMap,
    teammate_id: &str,
    method: &str,
) -> Result<FirstFactor, Error> {
    let db = &state.db;
    if two_factor::is_enabled(db, teammate_id).await? {
        let trusted = match cookie(headers, TRUSTED_DEVICE_COOKIE) {
            Some(t) => two_factor::device_trusted(db, teammate_id, t).await?,
            None => false,
        };
        if !trusted {
            return Ok(FirstFactor::Pending {
                token: state
                    .keys
                    .issue_pending_login(teammate_id, "two_factor", method)?,
                purpose: "two_factor",
                can_skip: false,
            });
        }
        return start_session(
            state,
            ext,
            headers,
            teammate_id,
            method,
            Some("trusted_device"),
        )
        .await
        .map(FirstFactor::Session);
    }
    if let Some(req) = policy::two_factor_requirement(db, teammate_id).await? {
        return Ok(FirstFactor::Pending {
            token: state
                .keys
                .issue_pending_login(teammate_id, "two_factor_setup", method)?,
            purpose: "two_factor_setup",
            can_skip: req.can_skip(),
        });
    }
    start_session(state, ext, headers, teammate_id, method, None)
        .await
        .map(FirstFactor::Session)
}

async fn start_session(
    state: &AppState,
    ext: &Extensions,
    headers: &HeaderMap,
    teammate_id: &str,
    method: &str,
    second: Option<&str>,
) -> Result<auth::Tokens, Error> {
    let meta = request_meta(ext, headers);
    // A browser this teammate hasn't signed in from before: "new sign-in" email.
    let (seen, any): (bool, bool) = sqlx::query_as(
        r#"SELECT EXISTS (SELECT 1 FROM sessions WHERE teammate_id = $1 AND user_agent IS NOT DISTINCT FROM $2),
                  EXISTS (SELECT 1 FROM sessions WHERE teammate_id = $1)"#,
    )
    .bind(teammate_id)
    .bind(meta.user_agent.as_deref())
    .fetch_one(&state.db)
    .await?;
    let tokens = auth::create_session(
        &state.db,
        &state.keys,
        teammate_id,
        meta.user_agent.as_deref(),
    )
    .await?;
    if any && !seen {
        let device = planio_core::models::device_label(meta.user_agent.as_deref());
        planio_api::domains::security::mail::send(
            &state.db,
            teammate_id,
            None,
            "new sign-in",
            format!(
                "Your account was just signed in from {device}{}.",
                meta.ip
                    .as_deref()
                    .map(|ip| format!(" ({ip})"))
                    .unwrap_or_default()
            ),
        );
    }
    audit::record_quietly(
        &state.db,
        &audit_context(ext, headers, Some(teammate_id)),
        NewEvent::new(action::LOGIN)
            .target("teammate", teammate_id)
            .meta(json!({ "method": method, "secondFactor": second })),
    )
    .await;
    Ok(tokens)
}

/// Audit a failed password log-in (unknown emails too, without a target).
pub async fn audit_login_failure(
    state: &AppState,
    ext: &Extensions,
    headers: &HeaderMap,
    email: &str,
    reason: &str,
) {
    let target: Option<String> =
        sqlx::query_scalar("SELECT id FROM teammates WHERE lower(email) = lower($1)")
            .bind(email)
            .fetch_optional(&state.db)
            .await
            .ok()
            .flatten();
    let mut ev =
        NewEvent::new(action::LOGIN_FAILED).meta(json!({ "email": email, "reason": reason }));
    if let Some(t) = target {
        ev = ev.target("teammate", t);
    }
    audit::record_quietly(&state.db, &audit_context(ext, headers, None), ev).await;
}

/// The JSON body / cookie for a pending second step.
pub fn pending_json(state: &AppState, token: &str, purpose: &str, can_skip: bool) -> Response {
    let mut res = Json(json!({
        "twoFactorRequired": true,
        "purpose": purpose,
        "challenge": token,
        "canSkip": can_skip,
    }))
    .into_response();
    append_cookie(&mut res, &pending_cookie(state, token));
    res
}

/// Form posts: continue at `/login/2fa`.
pub fn pending_redirect(
    state: &AppState,
    token: &str,
    purpose: &str,
    next: Option<&str>,
) -> Response {
    let mut location = "/login/2fa?".to_owned();
    if let Some(n) = next.filter(|n| auth_routes::safe_next(Some(n)) == *n) {
        location.push_str(&format!("next={}", auth_routes::percent_encode(n)));
    }
    if purpose == "two_factor_setup" {
        location.push_str("&setup=1");
    }
    let location = location.replace("?&", "?").trim_end_matches('?').to_owned();
    let mut res = see_other(&location);
    append_cookie(&mut res, &pending_cookie(state, token));
    res
}

fn see_other(location: &str) -> Response {
    let mut res = StatusCode::SEE_OTHER.into_response();
    if let Ok(v) = HeaderValue::from_str(location) {
        res.headers_mut().insert(header::LOCATION, v);
    }
    res
}

/// Is the password log-in of this teammate refused by an SSO-only policy?
pub async fn sso_policy_error(
    state: &AppState,
    teammate_id: &str,
) -> Result<Option<String>, Error> {
    let ws = policy::sso_required(&state.db, teammate_id).await?;
    Ok((!ws.is_empty()).then(|| {
        format!(
            "{} requires signing in with single sign-on; use the SSO button",
            ws.join(", ")
        )
    }))
}

// ---------------------------------------------------------------------------
// /api/auth/login/2fa
// ---------------------------------------------------------------------------

#[derive(Deserialize, Default)]
struct SecondFactorBody {
    code: String,
    #[serde(default)]
    remember: Option<String>,
    #[serde(default)]
    challenge: Option<String>,
}

fn remember_checked(v: &Option<String>) -> bool {
    matches!(v.as_deref(), Some("on" | "true" | "1" | "yes"))
}

#[derive(Deserialize)]
#[serde(untagged)]
enum RememberJson {
    Bool(bool),
    Str(String),
}

fn pending_from(
    state: &AppState,
    headers: &HeaderMap,
    challenge: Option<&str>,
) -> Result<auth::PendingLogin, Error> {
    let token = challenge
        .filter(|c| !c.is_empty())
        .or_else(|| cookie(headers, PENDING_COOKIE))
        .ok_or(Error::Unauthorized)?;
    state.keys.verify_pending_login(token)
}

const EXPIRED: &str = "your sign-in expired; log in again";

async fn second_factor(
    State(state): State<AppState>,
    Query(q): Query<auth_routes::NextQuery>,
    ext: Extensions,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let form = auth_routes::is_form(&headers);
    let parsed: Result<SecondFactorBody, Error> = if form {
        serde_urlencoded::from_bytes(&body).map_err(|_| Error::Invalid("enter the code".into()))
    } else {
        serde_json::from_slice::<serde_json::Value>(&body)
            .ok()
            .map(|v| SecondFactorBody {
                code: v["code"].as_str().unwrap_or_default().to_owned(),
                remember: serde_json::from_value::<RememberJson>(v["remember"].clone())
                    .ok()
                    .map(|r| match r {
                        RememberJson::Bool(b) => b.to_string(),
                        RememberJson::Str(s) => s,
                    }),
                challenge: v["challenge"].as_str().map(str::to_owned),
            })
            .ok_or_else(|| Error::Invalid("enter the code".into()))
    };
    let next = q.next.as_deref();
    let fail = |status: StatusCode, msg: &str| -> Response {
        if form {
            let mut loc = format!("/login/2fa?error={}", auth_routes::percent_encode(msg));
            if let Some(n) = next.filter(|n| auth_routes::safe_next(Some(n)) == *n) {
                loc.push_str(&format!("&next={}", auth_routes::percent_encode(n)));
            }
            see_other(&loc)
        } else {
            (status, Json(json!({ "error": msg }))).into_response()
        }
    };
    let body = match parsed {
        Ok(b) => b,
        Err(e) => return fail(StatusCode::BAD_REQUEST, &auth_routes::public_message(&e)),
    };
    let pending = match pending_from(&state, &headers, body.challenge.as_deref()) {
        Ok(p) => p,
        Err(_) => {
            return if form {
                see_other(&format!(
                    "/login?error={}",
                    auth_routes::percent_encode(EXPIRED)
                ))
            } else {
                (StatusCode::UNAUTHORIZED, Json(json!({ "error": EXPIRED }))).into_response()
            };
        }
    };
    let teammate = pending.sub.clone();
    let actx = audit_context(&ext, &headers, Some(&teammate));
    let mut recovery_codes: Option<Vec<String>> = None;
    let second = match pending.purpose.as_str() {
        "two_factor" => match two_factor::verify(&state.db, &teammate, &body.code).await {
            Ok(Outcome::Ok(m)) => m,
            Ok(Outcome::TooManyAttempts) => {
                return fail(StatusCode::TOO_MANY_REQUESTS, two_factor::TOO_MANY);
            }
            Ok(Outcome::Wrong) => {
                audit::record_quietly(
                    &state.db,
                    &actx,
                    NewEvent::new(action::TWO_FACTOR_CHALLENGE_FAILED)
                        .target("teammate", &teammate),
                )
                .await;
                return fail(StatusCode::BAD_REQUEST, "that code didn't work; try again");
            }
            Ok(Outcome::NotEnabled) => Method::Totp,
            Err(e) => {
                return fail(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    &auth_routes::public_message(&e),
                );
            }
        },
        "two_factor_setup" => {
            match two_factor::confirm_enrollment(&state.db, &teammate, &body.code).await {
                Ok(codes) => {
                    audit::record_quietly(
                        &state.db,
                        &actx,
                        NewEvent::new(action::TWO_FACTOR_ENABLED)
                            .target("teammate", &teammate)
                            .meta(json!({ "during": "login" })),
                    )
                    .await;
                    recovery_codes = Some(codes);
                    Method::Totp
                }
                Err(e) => return fail(StatusCode::BAD_REQUEST, &auth_routes::public_message(&e)),
            }
        }
        _ => return fail(StatusCode::UNAUTHORIZED, EXPIRED),
    };
    if second == Method::RecoveryCode {
        audit::record_quietly(
            &state.db,
            &actx,
            NewEvent::new(action::RECOVERY_CODE_USED).target("teammate", &teammate),
        )
        .await;
    }
    let second_label = match second {
        Method::Totp => "totp",
        Method::RecoveryCode => "recovery_code",
    };
    let tokens = match start_session(
        &state,
        &ext,
        &headers,
        &teammate,
        &pending.method,
        Some(second_label),
    )
    .await
    {
        Ok(t) => t,
        Err(e) => {
            return fail(
                StatusCode::INTERNAL_SERVER_ERROR,
                &auth_routes::public_message(&e),
            );
        }
    };
    let device = if remember_checked(&body.remember) && pending.purpose == "two_factor" {
        two_factor::trust_device(
            &state.db,
            &teammate,
            request_meta(&ext, &headers).user_agent.as_deref(),
        )
        .await
        .ok()
    } else {
        None
    };
    let mut res = if form {
        see_other(auth_routes::safe_next(next))
    } else {
        Json(json!({
            "teammateId": tokens.teammate_id,
            "accessToken": tokens.access_token,
            "recoveryCodes": recovery_codes,
        }))
        .into_response()
    };
    for c in auth_routes::cookie_values(&state, &tokens) {
        append_cookie(&mut res, &c);
    }
    append_cookie(&mut res, &clear_pending_cookie());
    if let Some(d) = device {
        append_cookie(&mut res, &trusted_cookie(&state, &d));
    }
    res
}

#[derive(Deserialize, Default)]
struct ChallengeQuery {
    challenge: Option<String>,
}

/// The required setup's secret and QR code (resumes a started enrollment).
async fn setup_info(
    State(state): State<AppState>,
    Query(q): Query<ChallengeQuery>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let pending = pending_from(&state, &headers, q.challenge.as_deref())?;
    if pending.purpose != "two_factor_setup" {
        return Ok(Json(json!({ "purpose": pending.purpose })).into_response());
    }
    let req = policy::two_factor_requirement(&state.db, &pending.sub).await?;
    let e = two_factor::resume_enrollment(&state.db, &pending.sub).await?;
    let mut res = Json(json!({
        "purpose": pending.purpose,
        "secret": e.secret,
        "otpauthUrl": e.otpauth_url,
        "qrSvg": e.qr_svg,
        "canSkip": req.as_ref().is_some_and(|r| r.can_skip()),
        "graceUntil": req.as_ref().map(|r| r.grace_until.to_rfc3339()),
        "workspaces": req.map(|r| r.workspaces).unwrap_or_default(),
    }))
    .into_response();
    res.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok(res)
}

/// Skip a required setup during the grace period.
async fn skip_setup(
    State(state): State<AppState>,
    Query(q): Query<auth_routes::NextQuery>,
    ext: Extensions,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, ApiError> {
    let form = auth_routes::is_form(&headers);
    let challenge = if form {
        None
    } else {
        serde_json::from_slice::<serde_json::Value>(&body)
            .ok()
            .and_then(|v| v["challenge"].as_str().map(str::to_owned))
    };
    let pending = pending_from(&state, &headers, challenge.as_deref())?;
    let req = policy::two_factor_requirement(&state.db, &pending.sub).await?;
    if pending.purpose != "two_factor_setup" || !req.is_some_and(|r| r.can_skip()) {
        return Err(Error::Forbidden.into());
    }
    let tokens = start_session(
        &state,
        &ext,
        &headers,
        &pending.sub,
        &pending.method,
        Some("skipped_setup"),
    )
    .await?;
    let mut res = if form {
        see_other(auth_routes::safe_next(q.next.as_deref()))
    } else {
        Json(json!({ "teammateId": tokens.teammate_id, "accessToken": tokens.access_token }))
            .into_response()
    };
    for c in auth_routes::cookie_values(&state, &tokens) {
        append_cookie(&mut res, &c);
    }
    append_cookie(&mut res, &clear_pending_cookie());
    Ok(res)
}

// ---------------------------------------------------------------------------
// SSO
// ---------------------------------------------------------------------------

/// `PUBLIC_URL`, else the request's origin.
fn base_url(headers: &HeaderMap) -> String {
    if let Ok(url) = std::env::var("PUBLIC_URL")
        && !url.trim().is_empty()
    {
        return url.trim_end_matches('/').to_owned();
    }
    let host = headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("127.0.0.1:3000");
    let proto = trust_proxy()
        .then(|| {
            headers
                .get("x-forwarded-proto")
                .and_then(|v| v.to_str().ok())
        })
        .flatten()
        .unwrap_or("http");
    format!("{proto}://{host}")
}

fn redirect_uri(headers: &HeaderMap, provider: &str) -> String {
    format!("{}/auth/sso/{provider}/callback", base_url(headers))
}

#[derive(Deserialize, Default)]
struct StartQuery {
    next: Option<String>,
}

fn login_error(msg: &str) -> Response {
    see_other(&format!(
        "/login?error={}",
        auth_routes::percent_encode(msg)
    ))
}

async fn begin_sso(
    state: &AppState,
    headers: &HeaderMap,
    provider: &str,
    next: Option<String>,
    link: Option<String>,
) -> Response {
    let cfg = sso::SsoConfig::global();
    let Ok(p) = cfg.provider(provider) else {
        return login_error("that sign-in provider isn't available");
    };
    let next = next.filter(|n| auth_routes::safe_next(Some(n)) == *n);
    let url = match sso::start(
        &state.db,
        p,
        &redirect_uri(headers, provider),
        next.as_deref(),
        link.as_deref(),
    )
    .await
    {
        Ok(u) => u,
        Err(e) => {
            tracing::warn!(error = %e, provider, "SSO start failed");
            return login_error("the sign-in provider can't be reached right now");
        }
    };
    // Bind the state to this browser (see `sso_callback`).
    let state_param = url::Url::parse(&url)
        .ok()
        .and_then(|u| {
            u.query_pairs()
                .find(|(k, _)| k == "state")
                .map(|(_, v)| v.into_owned())
        })
        .unwrap_or_default();
    let mut res = see_other(&url);
    append_cookie(
        &mut res,
        &format!(
            "{SSO_STATE_COOKIE}={}; HttpOnly; SameSite=Lax; Path=/auth/sso; Max-Age={}{}",
            planio_core::repo::security::crypto::sha256_hex(&state_param),
            sso::STATE_TTL_MINUTES * 60,
            secure(state)
        ),
    );
    res
}

async fn sso_start(
    State(state): State<AppState>,
    Path(provider): Path<String>,
    Query(q): Query<StartQuery>,
    headers: HeaderMap,
) -> Response {
    begin_sso(&state, &headers, &provider, q.next, None).await
}

#[derive(Deserialize, Default)]
struct StartForm {
    link: Option<String>,
    next: Option<String>,
}

/// `POST` (a form from Settings with `link=1`): link the provider to the
/// signed-in account. A cross-site POST carries no session cookie.
async fn sso_start_post(
    State(state): State<AppState>,
    Path(provider): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let form: StartForm = serde_urlencoded::from_bytes(&body).unwrap_or_default();
    let link = if form.link.as_deref() == Some("1") {
        match crate::viewer_from_headers(&state, &headers).teammate_id {
            Some(v) => Some(v),
            None => return login_error("log in first to link a sign-in provider"),
        }
    } else {
        None
    };
    begin_sso(&state, &headers, &provider, form.next, link).await
}

#[derive(Deserialize, Default)]
struct CallbackQuery {
    state: Option<String>,
    code: Option<String>,
    error: Option<String>,
}

async fn sso_fail(state: &AppState, actx: &AuditContext, provider: &str, msg: String) -> Response {
    audit::record_quietly(
        &state.db,
        actx,
        NewEvent::new(action::SSO_LOGIN_FAILED)
            .meta(json!({ "provider": provider, "reason": msg })),
    )
    .await;
    let mut res = login_error(&msg);
    append_cookie(
        &mut res,
        &format!("{SSO_STATE_COOKIE}=; HttpOnly; Path=/auth/sso; Max-Age=0"),
    );
    res
}

async fn sso_callback(
    State(state): State<AppState>,
    Path(provider): Path<String>,
    Query(q): Query<CallbackQuery>,
    ext: Extensions,
    headers: HeaderMap,
) -> Response {
    let actx = audit_context(&ext, &headers, None);
    let Ok(p) = sso::SsoConfig::global().provider(&provider) else {
        return sso_fail(
            &state,
            &actx,
            &provider,
            "that sign-in provider isn't available".into(),
        )
        .await;
    };
    if q.error.is_some() {
        return sso_fail(&state, &actx, &provider, "sign-in was cancelled".into()).await;
    }
    let (Some(st), Some(code)) = (q.state.as_deref(), q.code.as_deref()) else {
        return sso_fail(
            &state,
            &actx,
            &provider,
            "the sign-in response was incomplete".into(),
        )
        .await;
    };
    let bound = cookie(&headers, SSO_STATE_COOKIE).is_some_and(|c| {
        planio_core::repo::security::crypto::constant_time_eq(
            c.as_bytes(),
            planio_core::repo::security::crypto::sha256_hex(st).as_bytes(),
        )
    });
    if !bound {
        return sso_fail(
            &state,
            &actx,
            &provider,
            "this sign-in was started in another browser; try again".into(),
        )
        .await;
    }
    let outcome = match sso::callback(&state.db, p, &redirect_uri(&headers, &provider), st, code)
        .await
    {
        Ok(o) => o,
        Err(e) => return sso_fail(&state, &actx, &provider, auth_routes::public_message(&e)).await,
    };
    let actx = audit_context(&ext, &headers, Some(&outcome.teammate_id));
    if outcome.created {
        audit::record_quietly(
            &state.db,
            &actx,
            NewEvent::new(action::SIGNUP)
                .target("teammate", &outcome.teammate_id)
                .meta(json!({ "method": format!("sso:{provider}") })),
        )
        .await;
    }
    if outcome.linked {
        audit::record_quietly(
            &state.db,
            &actx,
            NewEvent::new(action::SSO_LINKED)
                .target("teammate", &outcome.teammate_id)
                .meta(json!({ "provider": provider, "email": outcome.email })),
        )
        .await;
    }
    let clear_state = format!("{SSO_STATE_COOKIE}=; HttpOnly; Path=/auth/sso; Max-Age=0");
    if outcome.link_only {
        let mut res = see_other(&format!("/settings/account?linked={provider}"));
        append_cookie(&mut res, &clear_state);
        return res;
    }
    let method = format!("sso:{provider}");
    let next = outcome.next.clone();
    let mut res = match after_first_factor(&state, &ext, &headers, &outcome.teammate_id, &method)
        .await
    {
        Ok(FirstFactor::Session(tokens)) => {
            audit::record_quietly(
                &state.db,
                &actx,
                NewEvent::new(action::SSO_LOGIN)
                    .target("teammate", &outcome.teammate_id)
                    .meta(json!({ "provider": provider })),
            )
            .await;
            let mut res = see_other(auth_routes::safe_next(next.as_deref()));
            for c in auth_routes::cookie_values(&state, &tokens) {
                append_cookie(&mut res, &c);
            }
            res
        }
        Ok(FirstFactor::Pending { token, purpose, .. }) => {
            pending_redirect(&state, &token, purpose, next.as_deref())
        }
        Err(e) => return sso_fail(&state, &actx, &provider, auth_routes::public_message(&e)).await,
    };
    append_cookie(&mut res, &clear_state);
    res
}

// ---------------------------------------------------------------------------
// Export downloads
// ---------------------------------------------------------------------------

async fn download_export(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ext: Extensions,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let auth = crate::access::authenticate(&state, &headers).await;
    let viewer = auth.viewer.teammate_id.ok_or(Error::Unauthorized)?;
    let e = exports::downloadable(&state.db, &viewer, &id).await?;
    let key = e.storage_key.clone().unwrap_or_default();
    let Some(obj) = state.media.storage.get(&key).await? else {
        return Err(Error::NotFound(format!("export {id}")).into());
    };
    let name = exports::file_name(&state.db, &e).await?;
    let mut ev = NewEvent::new(action::EXPORT_DOWNLOADED)
        .target("export", e.id.clone())
        .meta(json!({ "kind": e.kind }));
    if let Some(ws) = &e.workspace_id {
        ev = ev.workspace(ws.clone());
    }
    audit::record_quietly(&state.db, &audit_context(&ext, &headers, Some(&viewer)), ev).await;
    let mut res = Body::from_stream(obj.stream).into_response();
    let h = res.headers_mut();
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/zip"),
    );
    h.insert(header::CONTENT_LENGTH, HeaderValue::from(obj.size));
    h.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-store"),
    );
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    if let Ok(v) = HeaderValue::from_str(&format!("attachment; filename=\"{name}\"")) {
        h.insert(header::CONTENT_DISPOSITION, v);
    }
    Ok(res)
}

// ---------------------------------------------------------------------------
// Jobs
// ---------------------------------------------------------------------------

/// Exports (polled every few seconds), plus an hourly pass: expired exports,
/// audit retention (advisory-locked), expired guests.
pub fn spawn_jobs(db: planio_core::db::Db, media: Arc<Media>) {
    let (d, m) = (db.clone(), media.clone());
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(3));
        loop {
            tick.tick().await;
            if let Err(e) = exports::run_pending(&d, &m).await {
                tracing::warn!(error = %e, "data export job failed");
            }
        }
    });
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(60 * 60));
        loop {
            tick.tick().await;
            match exports::purge_expired(&db, &media).await {
                Ok(0) => {}
                Ok(n) => tracing::info!("removed {n} expired data exports"),
                Err(e) => tracing::warn!(error = %e, "purging exports failed"),
            }
            match audit::purge(&db, audit::retention_days()).await {
                Ok(0) => {}
                Ok(n) => tracing::info!("purged {n} audit events past retention"),
                Err(e) => tracing::warn!(error = %e, "audit purge failed"),
            }
            match guests::remove_expired(&db).await {
                Ok(removed) => {
                    for (ws, teammate) in removed {
                        audit::record_quietly(
                            &db,
                            &AuditContext::default(),
                            NewEvent::new(action::GUEST_EXPIRED)
                                .workspace(ws)
                                .target("teammate", teammate),
                        )
                        .await;
                    }
                }
                Err(e) => tracing::warn!(error = %e, "removing expired guests failed"),
            }
        }
    });
}
