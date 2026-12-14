//! Operations endpoints and middleware:
//!
//! - `GET /healthz`: liveness (the process answers);
//! - `GET /readyz`: readiness (database reachable within 2 s and every
//!   embedded migration applied), 503 otherwise; `/readiness_check` stays as
//!   the old plain liveness probe;
//! - `GET /metrics`: Prometheus metrics, behind `Authorization: Bearer
//!   $METRICS_TOKEN` when that is set;
//! - [`request_context`]: request ids, request metrics, security headers and
//!   the CSRF Origin check (see [`security`]);
//! - [`jobs`]: the periodic jobs; [`telemetry`]: logs and error tracking.

pub mod jobs;
pub mod metrics;
pub mod security;
pub mod telemetry;

use std::{fmt::Write, sync::Arc, time::Duration};

use axum::{
    Json, Router,
    extract::{Request, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Response},
    routing::get,
};
use planio_core::{db::Db, events::EventBus};
use serde_json::json;
use tracing::Instrument;

use crate::AppState;

/// Operations state shared by the handlers and middleware.
pub struct Ops {
    pub metrics: Arc<metrics::Metrics>,
    pub security: security::Security,
    /// `METRICS_TOKEN`: required as a bearer token on `/metrics` when set.
    pub metrics_token: Option<String>,
}

impl Ops {
    pub fn from_env(production: bool) -> Self {
        Self {
            metrics: Arc::new(metrics::Metrics::new()),
            security: security::Security::from_env(production),
            metrics_token: std::env::var("METRICS_TOKEN")
                .ok()
                .filter(|t| !t.trim().is_empty()),
        }
    }
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/healthz", get(healthz))
        .route("/readyz", get(readyz))
        .route("/metrics", get(metrics_endpoint))
}

async fn healthz() -> impl IntoResponse {
    (
        [(header::CACHE_CONTROL, "no-store")],
        Json(json!({ "status": "ok" })),
    )
}

/// Database and migration status.
pub async fn readiness(db: &Db) -> (bool, serde_json::Value) {
    let ping = tokio::time::timeout(
        Duration::from_secs(2),
        sqlx::query_scalar::<_, i32>("SELECT 1").fetch_one(db),
    )
    .await;
    let database = match ping {
        Ok(Ok(_)) => Ok(()),
        Ok(Err(e)) => Err(e.to_string()),
        Err(_) => Err("timed out".to_owned()),
    };
    let migrations = match &database {
        Ok(()) => match planio_core::db::pending_migrations(db).await {
            Ok(p) if p.is_empty() => Ok(()),
            Ok(p) => Err(format!("{} pending: {p:?}", p.len())),
            Err(e) => Err(e.to_string()),
        },
        Err(_) => Err("unknown".to_owned()),
    };
    let ready = database.is_ok() && migrations.is_ok();
    let show = |r: &Result<(), String>| match r {
        Ok(()) => json!("ok"),
        Err(e) => json!(e),
    };
    (
        ready,
        json!({
            "status": if ready { "ready" } else { "unavailable" },
            "database": show(&database),
            "migrations": show(&migrations),
        }),
    )
}

async fn readyz(State(state): State<AppState>) -> Response {
    let (ready, body) = readiness(&state.db).await;
    let status = if ready {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    };
    (status, [(header::CACHE_CONTROL, "no-store")], Json(body)).into_response()
}

/// Constant-time comparison of the metrics token.
fn token_matches(expected: &str, headers: &HeaderMap) -> bool {
    let Some(given) = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
    else {
        return false;
    };
    let (a, b) = (expected.as_bytes(), given.trim().as_bytes());
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// The full exposition: registry series plus gauges read now.
pub async fn render_metrics(ops: &Ops, db: &Db, bus: &EventBus) -> String {
    let mut out = String::with_capacity(16 * 1024);
    ops.metrics.render(&mut out);
    let opts = db.options();
    let _ = writeln!(
        out,
        "# HELP planio_db_pool_connections Database pool connections by state.\n# TYPE planio_db_pool_connections gauge\n\
         planio_db_pool_connections{{state=\"open\"}} {}\nplanio_db_pool_connections{{state=\"idle\"}} {}\nplanio_db_pool_connections{{state=\"max\"}} {}",
        db.size(),
        db.num_idle(),
        opts.get_max_connections()
    );
    let s = bus.stats();
    let load = |a: &std::sync::atomic::AtomicU64| a.load(std::sync::atomic::Ordering::Relaxed);
    let _ = writeln!(
        out,
        "# HELP planio_events_total Real-time events by direction.\n# TYPE planio_events_total counter\n\
         planio_events_total{{direction=\"published\"}} {}\nplanio_events_total{{direction=\"relayed\"}} {}\n\
         planio_events_total{{direction=\"received\"}} {}\nplanio_events_total{{direction=\"relay_error\"}} {}\n\
         # HELP planio_event_listener_connects_total Event bus listener (re)connections.\n# TYPE planio_event_listener_connects_total counter\n\
         planio_event_listener_connects_total {}",
        load(&s.published),
        load(&s.relayed),
        load(&s.received),
        load(&s.relay_errors),
        load(&s.listener_connects),
    );
    let _ = writeln!(
        out,
        "# HELP planio_revoked_sessions Revoked sessions in this instance's deny-list.\n# TYPE planio_revoked_sessions gauge\nplanio_revoked_sessions {}",
        planio_core::auth::Revocations::global().len()
    );
    if let Ok(jobs) = planio_core::repo::ops::jobs::statuses(db).await {
        let _ = writeln!(
            out,
            "# HELP planio_job_last_success_timestamp_seconds When each job last finished successfully (any instance).\n# TYPE planio_job_last_success_timestamp_seconds gauge"
        );
        for j in jobs.iter().filter(|j| j.last_ok == Some(true)) {
            if let Some(at) = j.last_finished_at {
                let _ = writeln!(
                    out,
                    "planio_job_last_success_timestamp_seconds{{job=\"{}\"}} {}",
                    j.name.replace(['"', '\\', '\n'], "_"),
                    at.timestamp()
                );
            }
        }
    }
    out
}

async fn metrics_endpoint(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Some(token) = &state.ops.metrics_token
        && !token_matches(token, &headers)
    {
        return (
            StatusCode::UNAUTHORIZED,
            [(header::WWW_AUTHENTICATE, "Bearer")],
            "metrics require a bearer token",
        )
            .into_response();
    }
    let body = render_metrics(&state.ops, &state.db, &state.bus).await;
    (
        [
            (
                header::CONTENT_TYPE,
                "text/plain; version=0.0.4; charset=utf-8",
            ),
            (header::CACHE_CONTROL, "no-store"),
        ],
        body,
    )
        .into_response()
}

/// `planio-server healthcheck`: GET `/healthz` on this container's own port
/// (`LEPTOS_SITE_ADDR`, else 127.0.0.1:3000); exit code 0 when it answers 200.
/// Used by the Docker `HEALTHCHECK` (the image has no shell or curl).
pub fn healthcheck() -> i32 {
    use std::io::{Read, Write as _};
    let addr = std::env::var("LEPTOS_SITE_ADDR").unwrap_or_else(|_| "127.0.0.1:3000".into());
    // A server bound to 0.0.0.0 / [::] is probed on loopback.
    let port = addr.rsplit(':').next().unwrap_or("3000");
    let target = format!("127.0.0.1:{port}");
    let Ok(sock) = target.parse() else {
        return 1;
    };
    let Ok(mut stream) = std::net::TcpStream::connect_timeout(&sock, Duration::from_secs(3)) else {
        return 1;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
    if stream
        .write_all(b"GET /healthz HTTP/1.0\r\nHost: localhost\r\n\r\n")
        .is_err()
    {
        return 1;
    }
    let mut buf = [0u8; 32];
    let n = stream.read(&mut buf).unwrap_or(0);
    let head = String::from_utf8_lossy(&buf[..n]);
    if head.starts_with("HTTP/1.1 200") || head.starts_with("HTTP/1.0 200") {
        0
    } else {
        1
    }
}

/// A request id: the incoming `x-request-id` when it looks sane, else a new ULID.
fn request_id(headers: &HeaderMap) -> String {
    headers
        .get("x-request-id")
        .and_then(|v| v.to_str().ok())
        .filter(|v| {
            !v.is_empty()
                && v.len() <= 64
                && v.chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        })
        .map(str::to_owned)
        .unwrap_or_else(|| ulid::Ulid::new().to_string())
}

/// Outermost middleware: request id (span + `x-request-id` header), CSRF
/// Origin check, security headers and request metrics.
pub async fn request_context(State(state): State<AppState>, req: Request, next: Next) -> Response {
    let started = std::time::Instant::now();
    let id = request_id(req.headers());
    let method = req.method().clone();
    let path = req.uri().path().to_owned();
    let host = req
        .headers()
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let span = tracing::info_span!("request", request_id = %id, method = %method, path = %path);

    let mut res = if state
        .ops
        .security
        .csrf_violation(&method, &path, req.headers())
    {
        state.ops.metrics.csrf_rejected();
        span.in_scope(|| tracing::warn!("refused a cross-site request"));
        (
            StatusCode::FORBIDDEN,
            Json(json!({ "error": "cross-site request refused" })),
        )
            .into_response()
    } else {
        next.run(req).instrument(span.clone()).await
    };

    let status = res.status();
    state
        .ops
        .security
        .apply(&path, host.as_deref(), res.headers_mut());
    if let Ok(v) = HeaderValue::from_str(&id) {
        res.headers_mut().insert("x-request-id", v);
    }
    let took = started.elapsed();
    state
        .ops
        .metrics
        .http(&method, &path, status.as_u16(), took);
    span.in_scope(|| {
        if status.is_server_error() {
            tracing::error!(
                status = status.as_u16(),
                took_ms = took.as_millis() as u64,
                "request failed"
            );
        } else if took > Duration::from_secs(2) && path != "/api/subscription" {
            tracing::warn!(
                status = status.as_u16(),
                took_ms = took.as_millis() as u64,
                "slow request"
            );
        } else {
            tracing::debug!(
                status = status.as_u16(),
                took_ms = took.as_millis() as u64,
                "request"
            );
        }
    });
    res
}

#[cfg(test)]
mod tests;
