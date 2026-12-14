//! Notifications on the server: live delivery (`pg_notify` → event bus), the
//! scheduler (due alerts, reminders, emails) and the signed one-click
//! unsubscribe endpoint of notification emails:
//!
//! - `GET /api/notify/unsubscribe?t=…`: a confirmation page (GET never changes
//!   anything, so link scanners can't unsubscribe anyone);
//! - `POST /api/notify/unsubscribe?t=…`: unsubscribe (the page's button, and
//!   mail clients' RFC 8058 one-click `List-Unsubscribe-Post`).

use std::sync::Arc;

use axum::{
    Router,
    extract::{Query, State},
    http::{StatusCode, header},
    response::{Html, IntoResponse, Response},
    routing::get,
};
use planio_api::domains::notify::{jobs, live, mail};
use planio_core::repo::notify::email::{SCOPE_ALL, unsubscribe, verify_unsubscribe_token};
use serde::Deserialize;

use crate::AppState;

/// The secret that signs unsubscribe links (`AUTH_SECRET`).
#[derive(Clone)]
pub struct UnsubscribeSecret(pub Arc<Vec<u8>>);

/// Start the listener and the scheduler.
pub fn spawn(state: &AppState, secret: &[u8]) {
    live::spawn_listener(state.db.clone(), state.bus.clone());
    jobs::spawn(
        state.db.clone(),
        mail::from_env(),
        jobs::JobsConfig::from_env(secret),
    );
}

pub fn router(secret: &[u8]) -> Router<AppState> {
    Router::new()
        .route(
            "/api/notify/unsubscribe",
            get(confirm_page).post(do_unsubscribe),
        )
        .layer(axum::Extension(UnsubscribeSecret(Arc::new(
            secret.to_vec(),
        ))))
}

#[derive(Deserialize)]
struct TokenQuery {
    #[serde(default)]
    t: String,
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn page(status: StatusCode, title: &str, body: &str) -> Response {
    let html = format!(
        r#"<!doctype html><html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><meta name="robots" content="noindex"><title>{t} | Planio</title>
<style>:root{{color-scheme:light dark}}body{{margin:0;font-family:-apple-system,Segoe UI,Roboto,Helvetica,Arial,sans-serif;background:light-dark(#f4f5f7,#1b1c1f);color:light-dark(#1f2937,#e5e7eb)}}main{{max-width:420px;margin:12vh auto;padding:24px;background:light-dark(#fff,#26272b);border-radius:8px;border:1px solid light-dark(#e5e7eb,#3a3b40)}}h1{{font-size:18px;margin:0 0 12px}}p{{line-height:1.5}}button{{background:#0f766e;color:#fff;border:0;border-radius:6px;padding:8px 16px;font-size:14px;cursor:pointer}}a{{color:inherit}}</style></head>
<body><main><h1>{t}</h1>{body}</main></body></html>"#,
        t = esc(title),
    );
    (
        status,
        [
            (header::CACHE_CONTROL, "no-store"),
            (header::X_FRAME_OPTIONS, "DENY"),
        ],
        Html(html),
    )
        .into_response()
}

fn scope_label(scope: &str) -> &'static str {
    match scope {
        SCOPE_ALL => "all notification emails",
        "assigned" => "assignment emails",
        "comments" => "comment emails",
        "mentions" => "mention emails",
        "likes" => "like emails",
        "dueSoon" => "due date emails",
        "projectUpdates" => "project update emails",
        "taskUpdates" => "task update emails",
        "membership" => "membership emails",
        "reminders" => "reminder emails",
        _ => "these emails",
    }
}

fn invalid() -> Response {
    page(
        StatusCode::BAD_REQUEST,
        "Invalid link",
        "<p>This unsubscribe link is not valid. You can change which emails you get in Settings → Notifications.</p>",
    )
}

async fn confirm_page(
    axum::Extension(secret): axum::Extension<UnsubscribeSecret>,
    Query(q): Query<TokenQuery>,
) -> Response {
    let Some((_, scope)) = verify_unsubscribe_token(&secret.0, &q.t) else {
        return invalid();
    };
    page(
        StatusCode::OK,
        "Unsubscribe",
        &format!(
            r#"<p>Stop getting {} from Planio?</p><form method="post" action="/api/notify/unsubscribe?t={}"><button type="submit">Unsubscribe</button></form><p><a href="/settings/notifications">Notification settings</a></p>"#,
            scope_label(&scope),
            esc(&q.t)
        ),
    )
}

async fn do_unsubscribe(
    State(state): State<AppState>,
    axum::Extension(secret): axum::Extension<UnsubscribeSecret>,
    Query(q): Query<TokenQuery>,
) -> Response {
    let Some((teammate, scope)) = verify_unsubscribe_token(&secret.0, &q.t) else {
        return invalid();
    };
    match unsubscribe(&state.db, &teammate, &scope).await {
        Ok(what) => page(
            StatusCode::OK,
            "Unsubscribed",
            &format!(
                r#"<p>You won't get {} anymore.</p><p><a href="/settings/notifications">Notification settings</a></p>"#,
                esc(&what)
            ),
        ),
        Err(e) => {
            tracing::warn!(error = %e, "unsubscribe failed");
            invalid()
        }
    }
}
