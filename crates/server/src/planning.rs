//! Planning routes and jobs: the secret project calendar feeds
//! (`GET /ical/<token>.ics`). The purge of projects that have been in the
//! trash for 30 days runs as a job (`ops::jobs`).

use axum::{
    Router,
    extract::{Path, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::get,
};
use planio_core::repo::planning;

use crate::AppState;

pub fn router() -> Router<AppState> {
    Router::new().route("/ical/{file}", get(calendar_feed))
}

/// The site origin for absolute task links: `APP_URL`, else the request's
/// host (with `X-Forwarded-Proto` when present).
fn base_url(state: &AppState, headers: &HeaderMap) -> String {
    if let Ok(url) = std::env::var("APP_URL") {
        return url;
    }
    let host = headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("localhost");
    let proto = headers
        .get("x-forwarded-proto")
        .and_then(|v| v.to_str().ok())
        .unwrap_or(if state.secure_cookies {
            "https"
        } else {
            "http"
        });
    format!("{proto}://{host}")
}

async fn calendar_feed(
    State(state): State<AppState>,
    Path(file): Path<String>,
    headers: HeaderMap,
) -> Response {
    let Some(token) = file.strip_suffix(".ics") else {
        return StatusCode::NOT_FOUND.into_response();
    };
    match planning::ical::feed(
        &state.db,
        token,
        &base_url(&state, &headers),
        chrono::Utc::now(),
    )
    .await
    {
        Ok(Some(body)) => (
            [
                (header::CONTENT_TYPE, "text/calendar; charset=utf-8"),
                (header::CACHE_CONTROL, "private, max-age=300"),
                (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
                (
                    header::CONTENT_DISPOSITION,
                    "inline; filename=\"planio.ics\"",
                ),
            ],
            body,
        )
            .into_response(),
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(e) => {
            tracing::error!(error = %e, "calendar feed failed");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}
