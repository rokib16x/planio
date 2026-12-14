//! Integrations routes and jobs:
//! - `POST /api/forms/{id}/submit`: intake form submissions (multipart:
//!   `f_<fieldId>` values, `file_<fieldId>` files, the `website` honeypot and
//!   the captcha response). Browsers without JavaScript get a 303 to
//!   `/forms/{id}/thanks` (or back to the form with `?error=`); clients that
//!   send `Accept: application/json` get JSON. No sign-in needed, except for
//!   members-only forms. Rate limits are per client address (the socket's,
//!   or the first `X-Forwarded-For` entry with `TRUST_PROXY=1`).
//! - the webhook worker (capture from the bus + deliveries) and the import
//!   job sweeper.

use std::{net::SocketAddr, time::Duration};

use axum::{
    Json, Router,
    extract::{ConnectInfo, DefaultBodyLimit, FromRequest, Multipart, Path, Request, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Redirect, Response},
    routing::post,
};
use planio_core::{
    Error,
    db::Db,
    events::EventBus,
    repo::integrations::{
        forms::{self, SubmitInput, SubmitOutcome, UploadedFile},
        importers,
        webhooks::{self, WebhookConfig},
    },
};
use serde_json::json;

use crate::AppState;

pub fn router(max_file_bytes: usize) -> Router<AppState> {
    Router::new().route(
        "/api/forms/{id}/submit",
        post(submit).layer(DefaultBodyLimit::max(
            forms::MAX_FILES * max_file_bytes + 1024 * 1024,
        )),
    )
}

fn client_ip(req: &Request) -> String {
    if std::env::var("TRUST_PROXY").is_ok_and(|v| v == "1" || v == "true")
        && let Some(ip) = req
            .headers()
            .get("x-forwarded-for")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.split(',').next())
            .map(str::trim)
            .filter(|v| !v.is_empty())
    {
        return ip.to_owned();
    }
    req.extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|c| c.0.ip().to_string())
        .unwrap_or_default()
}

fn wants_json(headers: &HeaderMap) -> bool {
    headers
        .get(header::ACCEPT)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.contains("application/json"))
}

fn message(e: &Error) -> String {
    match e {
        Error::Invalid(m) | Error::Conflict(m) => m.clone(),
        Error::NotFound(_) => "this form is not available".into(),
        Error::Unauthorized => "sign in to fill in this form".into(),
        Error::Forbidden => "only members of the workspace can fill in this form".into(),
        Error::Internal(_) => "something went wrong; please try again".into(),
    }
}

fn status(e: &Error) -> StatusCode {
    match e {
        Error::Invalid(_) => StatusCode::BAD_REQUEST,
        Error::Conflict(_) => StatusCode::TOO_MANY_REQUESTS,
        Error::NotFound(_) => StatusCode::NOT_FOUND,
        Error::Unauthorized => StatusCode::UNAUTHORIZED,
        Error::Forbidden => StatusCode::FORBIDDEN,
        Error::Internal(_) => StatusCode::INTERNAL_SERVER_ERROR,
    }
}

async fn read_form(mut form: Multipart, captcha_field: &str) -> Result<SubmitInput, Error> {
    let bad = |m: String| Error::Invalid(m);
    let mut input = SubmitInput::default();
    while let Some(field) = form.next_field().await.map_err(|e| bad(e.body_text()))? {
        let name = field.name().unwrap_or_default().to_owned();
        if let Some(id) = name.strip_prefix("file_") {
            let file_name = field.file_name().unwrap_or("file").to_owned();
            let bytes = field.bytes().await.map_err(|e| bad(e.body_text()))?;
            // Browsers send an empty part for an empty file input.
            if !bytes.is_empty() {
                input.files.push(UploadedFile {
                    field_id: id.to_owned(),
                    name: file_name,
                    bytes: bytes.to_vec(),
                });
            }
            continue;
        }
        let text = field.text().await.map_err(|e| bad(e.body_text()))?;
        if let Some(id) = name.strip_prefix("f_") {
            input.values.push((id.to_owned(), text));
        } else if name == forms::HONEYPOT {
            input.honeypot = text;
        } else if name == captcha_field {
            input.captcha_token = text;
        }
    }
    Ok(input)
}

async fn submit(State(state): State<AppState>, Path(id): Path<String>, req: Request) -> Response {
    let json_reply = wants_json(req.headers());
    let ip = client_ip(&req);
    let viewer = crate::viewer_from_headers(&state, req.headers()).teammate_id;
    let captcha = planio_api::domains::integrations::forms::captcha();
    let result = async {
        let form = Multipart::from_request(req, &state)
            .await
            .map_err(|e| Error::Invalid(e.body_text()))?;
        let mut input = read_form(form, captcha.response_field()).await?;
        input.client_ip = ip;
        input.viewer = viewer;
        forms::submit(&state.db, &state.media, captcha, &id, input).await
    }
    .await;
    // Form ids are prefixed ULIDs; anything else can't be a form.
    let id: String = id.chars().filter(char::is_ascii_alphanumeric).collect();
    match result {
        Ok(outcome) => {
            let task_id = match &outcome {
                SubmitOutcome::Created(s) => {
                    forms::emit_submitted(&state.db, &state.bus, s).await;
                    Some(s.event.task_id.clone())
                }
                SubmitOutcome::Dropped => None,
            };
            if json_reply {
                (
                    StatusCode::OK,
                    Json(json!({ "ok": true, "taskId": task_id })),
                )
                    .into_response()
            } else {
                Redirect::to(&format!("/forms/{id}/thanks")).into_response()
            }
        }
        Err(e) => {
            if !matches!(
                e,
                Error::Invalid(_) | Error::Conflict(_) | Error::NotFound(_)
            ) {
                tracing::warn!(error = %e, form = %id, "form submission failed");
            }
            if json_reply {
                (status(&e), Json(json!({ "error": message(&e) }))).into_response()
            } else {
                let query =
                    serde_urlencoded::to_string([("error", message(&e))]).unwrap_or_default();
                Redirect::to(&format!("/forms/{id}?{query}")).into_response()
            }
        }
    }
}

/// Start the webhook worker and the import sweeper (once per instance).
pub fn spawn_jobs(db: Db, bus: EventBus) {
    webhooks::spawn_worker(db.clone(), bus.clone(), WebhookConfig::from_env());
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(60));
        loop {
            tick.tick().await;
            if let Err(e) = importers::sweep(&db, &bus).await {
                tracing::warn!(error = %e, "import sweep failed");
            }
        }
    });
}
