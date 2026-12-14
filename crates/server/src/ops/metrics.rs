//! A small Prometheus registry (text exposition format 0.0.4): HTTP request
//! latency by route class / method / status, GraphQL operation timings,
//! WebSocket connections and background-job runs. Gauges that can be read
//! at scrape time (DB pool, event bus, revocations) are rendered by
//! [`super::render_metrics`].
//!
//! Label values are bounded: HTTP routes are classified into a fixed set,
//! GraphQL operation names are sanitized and capped at
//! [`MAX_OPERATIONS`] distinct names (the rest count as `other`).

use std::{
    collections::BTreeMap,
    fmt::Write,
    sync::{
        Mutex,
        atomic::{AtomicI64, AtomicU64, Ordering},
    },
    time::Duration,
};

/// Latency buckets in seconds.
const BUCKETS: &[f64] = &[
    0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0, 2.5, 5.0, 10.0,
];
/// Distinct GraphQL operation names tracked before falling back to `other`.
pub const MAX_OPERATIONS: usize = 300;

#[derive(Debug, Default, Clone)]
struct Histogram {
    counts: [u64; 11],
    count: u64,
    sum: f64,
}

impl Histogram {
    fn observe(&mut self, secs: f64) {
        for (i, b) in BUCKETS.iter().enumerate() {
            if secs <= *b {
                self.counts[i] += 1;
            }
        }
        self.count += 1;
        self.sum += secs;
    }

    fn render(&self, out: &mut String, name: &str, labels: &str) {
        for (i, b) in BUCKETS.iter().enumerate() {
            let _ = writeln!(
                out,
                "{name}_bucket{{{labels},le=\"{b}\"}} {}",
                self.counts[i]
            );
        }
        let _ = writeln!(out, "{name}_bucket{{{labels},le=\"+Inf\"}} {}", self.count);
        let _ = writeln!(out, "{name}_sum{{{labels}}} {}", self.sum);
        let _ = writeln!(out, "{name}_count{{{labels}}} {}", self.count);
    }
}

#[derive(Default)]
pub struct Metrics {
    http: Mutex<BTreeMap<(&'static str, String, u16), Histogram>>,
    graphql: Mutex<BTreeMap<(String, &'static str), Histogram>>,
    jobs: Mutex<BTreeMap<(String, &'static str), Histogram>>,
    ws_open: AtomicI64,
    ws_total: AtomicU64,
    csrf_rejected: AtomicU64,
    started: std::sync::OnceLock<std::time::Instant>,
}

/// Escape a label value.
fn esc(v: &str) -> String {
    v.replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
}

/// The route class of a request path (bounded label set).
pub fn route_class(path: &str) -> &'static str {
    match path {
        "/api/graphql" => "/api/graphql",
        "/api/subscription" => "/api/subscription",
        "/api/files" => "/api/files",
        "/mcp" => "/mcp",
        "/healthz" | "/readyz" | "/readiness_check" => "health",
        "/metrics" => "/metrics",
        "/playground" => "/playground",
        _ if path.starts_with("/api/auth/") => "/api/auth",
        _ if path.starts_with("/api/media/") => "/api/media",
        _ if path.starts_with("/api/") => "/api/other",
        _ if path.starts_with("/pkg/") => "static",
        _ if path.starts_with("/uploads/") => "/uploads",
        _ if path.starts_with("/oauth/") || path.starts_with("/.well-known/") => "/oauth",
        _ if path.starts_with("/ical/") => "/ical",
        _ if path.starts_with("/vendor/")
            || path.starts_with("/images/")
            || path.starts_with("/seed/")
            || path.starts_with("/favicon") =>
        {
            "static"
        }
        _ => "page",
    }
}

/// A safe, bounded GraphQL operation label.
fn operation_label(name: Option<&str>) -> String {
    match name {
        None | Some("") => "anonymous".to_owned(),
        Some(n) if n.len() <= 64 && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') => {
            n.to_owned()
        }
        Some(_) => "other".to_owned(),
    }
}

impl Metrics {
    pub fn new() -> Self {
        let m = Self::default();
        let _ = m.started.set(std::time::Instant::now());
        m
    }

    pub fn http(&self, method: &axum::http::Method, path: &str, status: u16, took: Duration) {
        let method: &'static str = match *method {
            axum::http::Method::GET => "GET",
            axum::http::Method::POST => "POST",
            axum::http::Method::PUT => "PUT",
            axum::http::Method::PATCH => "PATCH",
            axum::http::Method::DELETE => "DELETE",
            axum::http::Method::HEAD => "HEAD",
            axum::http::Method::OPTIONS => "OPTIONS",
            _ => "OTHER",
        };
        let key = (method, route_class(path).to_owned(), status);
        self.http
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry(key)
            .or_default()
            .observe(took.as_secs_f64());
    }

    pub fn graphql(&self, operation: Option<&str>, ok: bool, took: Duration) {
        let mut map = self.graphql.lock().unwrap_or_else(|e| e.into_inner());
        let mut label = operation_label(operation);
        let status = if ok { "ok" } else { "error" };
        let distinct = map.keys().filter(|(_, s)| *s == "ok").count();
        if distinct >= MAX_OPERATIONS && !map.contains_key(&(label.clone(), "ok")) {
            label = "other".to_owned();
        }
        map.entry((label, status))
            .or_default()
            .observe(took.as_secs_f64());
    }

    pub fn job(&self, name: &str, outcome: &'static str, took: Duration) {
        self.jobs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry((name.to_owned(), outcome))
            .or_default()
            .observe(took.as_secs_f64());
    }

    pub fn ws_opened(&self) {
        self.ws_open.fetch_add(1, Ordering::Relaxed);
        self.ws_total.fetch_add(1, Ordering::Relaxed);
    }

    pub fn ws_closed(&self) {
        self.ws_open.fetch_sub(1, Ordering::Relaxed);
    }

    pub fn ws_open(&self) -> i64 {
        self.ws_open.load(Ordering::Relaxed)
    }

    pub fn csrf_rejected(&self) {
        self.csrf_rejected.fetch_add(1, Ordering::Relaxed);
    }

    /// The registry's own series.
    pub fn render(&self, out: &mut String) {
        let uptime = self
            .started
            .get()
            .map_or(0.0, |s| s.elapsed().as_secs_f64());
        let _ = writeln!(
            out,
            "# HELP planio_build_info Build information.\n# TYPE planio_build_info gauge\nplanio_build_info{{version=\"{}\"}} 1",
            env!("CARGO_PKG_VERSION")
        );
        let _ = writeln!(
            out,
            "# HELP planio_uptime_seconds Seconds since the server started.\n# TYPE planio_uptime_seconds gauge\nplanio_uptime_seconds {uptime}"
        );

        let _ = writeln!(
            out,
            "# HELP planio_http_request_duration_seconds HTTP request latency by route class, method and status.\n# TYPE planio_http_request_duration_seconds histogram"
        );
        for ((method, route, status), h) in
            self.http.lock().unwrap_or_else(|e| e.into_inner()).iter()
        {
            let labels = format!(
                "method=\"{method}\",route=\"{}\",status=\"{status}\"",
                esc(route)
            );
            h.render(out, "planio_http_request_duration_seconds", &labels);
        }

        let _ = writeln!(
            out,
            "# HELP planio_graphql_operation_duration_seconds GraphQL operation latency (HTTP) by operation name and result.\n# TYPE planio_graphql_operation_duration_seconds histogram"
        );
        for ((op, status), h) in self
            .graphql
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
        {
            let labels = format!("operation=\"{}\",status=\"{status}\"", esc(op));
            h.render(out, "planio_graphql_operation_duration_seconds", &labels);
        }

        let _ = writeln!(
            out,
            "# HELP planio_job_run_duration_seconds Background job runs on this instance by outcome (ok, error, busy, not_due).\n# TYPE planio_job_run_duration_seconds histogram"
        );
        for ((job, outcome), h) in self.jobs.lock().unwrap_or_else(|e| e.into_inner()).iter() {
            let labels = format!("job=\"{}\",outcome=\"{outcome}\"", esc(job));
            h.render(out, "planio_job_run_duration_seconds", &labels);
        }

        let _ = writeln!(
            out,
            "# HELP planio_websocket_connections Open GraphQL WebSocket connections.\n# TYPE planio_websocket_connections gauge\nplanio_websocket_connections {}",
            self.ws_open.load(Ordering::Relaxed)
        );
        let _ = writeln!(
            out,
            "# HELP planio_websocket_connections_total GraphQL WebSocket connections accepted.\n# TYPE planio_websocket_connections_total counter\nplanio_websocket_connections_total {}",
            self.ws_total.load(Ordering::Relaxed)
        );
        let _ = writeln!(
            out,
            "# HELP planio_csrf_rejected_total State-changing cookie requests refused by the Origin check.\n# TYPE planio_csrf_rejected_total counter\nplanio_csrf_rejected_total {}",
            self.csrf_rejected.load(Ordering::Relaxed)
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_bounded_series() {
        let m = Metrics::new();
        m.http(
            &axum::http::Method::GET,
            "/projects/0AG1/list",
            200,
            Duration::from_millis(30),
        );
        m.http(
            &axum::http::Method::GET,
            "/projects/0AG2/board",
            200,
            Duration::from_millis(3),
        );
        m.graphql(Some("MyTasks"), true, Duration::from_millis(12));
        m.graphql(Some("bad name\"}"), false, Duration::from_millis(12));
        m.job("cleanup", "ok", Duration::from_secs(1));
        m.ws_opened();
        let mut out = String::new();
        m.render(&mut out);
        // Both page paths share one series.
        assert!(out.contains(
            "planio_http_request_duration_seconds_count{method=\"GET\",route=\"page\",status=\"200\"} 2"
        ));
        assert!(out.contains(
            "planio_http_request_duration_seconds_bucket{method=\"GET\",route=\"page\",status=\"200\",le=\"0.005\"} 1"
        ));
        assert!(out.contains("operation=\"MyTasks\",status=\"ok\""));
        assert!(out.contains("operation=\"other\",status=\"error\""));
        assert!(
            out.contains("planio_job_run_duration_seconds_count{job=\"cleanup\",outcome=\"ok\"} 1")
        );
        assert!(out.contains("planio_websocket_connections 1"));
    }

    #[test]
    fn caps_operation_names() {
        let m = Metrics::new();
        for i in 0..(MAX_OPERATIONS + 20) {
            m.graphql(Some(&format!("Op{i}")), true, Duration::from_millis(1));
        }
        let map = m.graphql.lock().unwrap();
        assert!(map.len() <= MAX_OPERATIONS + 1);
        assert!(map.contains_key(&("other".to_owned(), "ok")));
    }
}
