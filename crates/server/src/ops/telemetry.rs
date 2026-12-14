//! Logging and error tracking.
//!
//! - `RUST_LOG` filters (default `planio=info,tower_http=info`);
//!   `LOG_FORMAT=json` switches to one JSON object per line with the
//!   current span list, so every line inside a request carries its
//!   `request_id` (set by the request middleware, also returned as the
//!   `x-request-id` response header).
//! - With `SENTRY_DSN` set, `ERROR` events and panics are sent to Sentry (or
//!   any service speaking its envelope protocol, e.g. GlitchTip) by a small
//!   built-in client: events go through a bounded queue to a background task,
//!   at most [`MAX_EVENTS_PER_MINUTE`]; nothing is sent when it is unset.
//!   `SENTRY_ENVIRONMENT` (default `APP_ENV`) and `SENTRY_RELEASE` (default the
//!   crate version) tag the events.

use std::{
    collections::BTreeMap,
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use tokio::sync::mpsc;
use tracing::{
    Event, Level, Subscriber,
    field::{Field, Visit},
    span,
};
use tracing_subscriber::{
    EnvFilter, Layer, layer::Context, layer::SubscriberExt, registry::LookupSpan,
    util::SubscriberInitExt,
};

pub const MAX_EVENTS_PER_MINUTE: u64 = 60;

/// Install the global subscriber (and the Sentry reporter when configured).
pub fn init() {
    let filter =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| "planio=info,tower_http=info".into());
    let json = std::env::var("LOG_FORMAT").is_ok_and(|v| v.eq_ignore_ascii_case("json"));
    let sentry = std::env::var("SENTRY_DSN")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .and_then(|dsn| match Dsn::parse(dsn.trim()) {
            Some(d) => Some(d),
            None => {
                eprintln!("SENTRY_DSN is not a valid DSN; error tracking is off");
                None
            }
        })
        .map(SentryLayer::start);
    let registry = tracing_subscriber::registry().with(filter);
    let fmt_json = json.then(|| {
        tracing_subscriber::fmt::layer()
            .json()
            .with_current_span(true)
            .with_span_list(true)
            .flatten_event(true)
    });
    let fmt_text = (!json).then(tracing_subscriber::fmt::layer);
    registry.with(fmt_json).with(fmt_text).with(sentry).init();
}

/// A parsed `https://<public key>@<host>/<project id>` DSN.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dsn {
    pub key: String,
    /// `https://host[:port][/path prefix]`
    pub base: String,
    pub project: String,
}

impl Dsn {
    pub fn parse(dsn: &str) -> Option<Self> {
        let (scheme, rest) = dsn.split_once("://")?;
        if scheme != "https" && scheme != "http" {
            return None;
        }
        let (userinfo, hostpath) = rest.split_once('@')?;
        let key = userinfo.split(':').next()?.to_owned();
        let (host_and_prefix, project) = hostpath.trim_end_matches('/').rsplit_once('/')?;
        if key.is_empty() || project.is_empty() || host_and_prefix.is_empty() {
            return None;
        }
        Some(Self {
            key,
            base: format!("{scheme}://{host_and_prefix}"),
            project: project.to_owned(),
        })
    }

    pub fn envelope_url(&self) -> String {
        format!("{}/api/{}/envelope/", self.base, self.project)
    }
}

/// Span extension: the request id of a `request` span.
struct RequestId(String);

#[derive(Default)]
struct FieldVisitor {
    message: Option<String>,
    fields: BTreeMap<String, Value>,
}

impl Visit for FieldVisitor {
    fn record_str(&mut self, field: &Field, value: &str) {
        if field.name() == "message" {
            self.message = Some(value.to_owned());
        } else {
            self.fields.insert(field.name().to_owned(), json!(value));
        }
    }

    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        let v = format!("{value:?}");
        if field.name() == "message" {
            self.message = Some(v);
        } else {
            self.fields.insert(field.name().to_owned(), json!(v));
        }
    }
}

pub struct SentryLayer {
    tx: mpsc::Sender<Value>,
    environment: String,
    release: String,
    window: Mutex<(Instant, u64)>,
    dropped: AtomicU64,
}

impl SentryLayer {
    fn start(dsn: Dsn) -> Self {
        let (tx, mut rx) = mpsc::channel::<Value>(256);
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .build()
            .unwrap_or_default();
        let auth = format!(
            "Sentry sentry_version=7, sentry_client=planio/{}, sentry_key={}",
            env!("CARGO_PKG_VERSION"),
            dsn.key
        );
        let url = dsn.envelope_url();
        // The subscriber is installed before the runtime starts serving; the
        // sender task needs a runtime, so it runs on its own thread.
        std::thread::Builder::new()
            .name("sentry".into())
            .spawn(move || {
                let Ok(rt) = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                else {
                    return;
                };
                rt.block_on(async move {
                    while let Some(event) = rx.recv().await {
                        let id = event["event_id"].as_str().unwrap_or_default().to_owned();
                        let body = format!(
                            "{}\n{}\n{}\n",
                            json!({ "event_id": id, "sent_at": chrono::Utc::now().to_rfc3339() }),
                            json!({ "type": "event", "content_type": "application/json" }),
                            event
                        );
                        let sent = client
                            .post(&url)
                            .header("X-Sentry-Auth", &auth)
                            .header("Content-Type", "application/x-sentry-envelope")
                            .body(body)
                            .send()
                            .await;
                        if let Err(e) = sent {
                            eprintln!("could not send an error report: {e}");
                        }
                    }
                });
            })
            .ok();
        let layer = Self {
            tx,
            environment: std::env::var("SENTRY_ENVIRONMENT")
                .or_else(|_| std::env::var("APP_ENV"))
                .unwrap_or_else(|_| "development".into()),
            release: std::env::var("SENTRY_RELEASE")
                .unwrap_or_else(|_| format!("planio@{}", env!("CARGO_PKG_VERSION"))),
            window: Mutex::new((Instant::now(), 0)),
            dropped: AtomicU64::new(0),
        };
        install_panic_hook(
            layer.tx.clone(),
            layer.environment.clone(),
            layer.release.clone(),
        );
        layer
    }

    fn allow(&self) -> bool {
        let mut w = self.window.lock().unwrap_or_else(|e| e.into_inner());
        if w.0.elapsed() > Duration::from_secs(60) {
            *w = (Instant::now(), 0);
        }
        w.1 += 1;
        w.1 <= MAX_EVENTS_PER_MINUTE
    }
}

fn event_id() -> String {
    format!("{:032x}", ulid::Ulid::new().0)
}

fn base_event(level: &str, message: String, environment: &str, release: &str) -> Value {
    json!({
        "event_id": event_id(),
        "timestamp": chrono::Utc::now().to_rfc3339(),
        "platform": "native",
        "level": level,
        "logger": "planio",
        "message": { "formatted": message },
        "environment": environment,
        "release": release,
        "server_name": std::env::var("HOSTNAME").unwrap_or_default(),
    })
}

fn install_panic_hook(tx: mpsc::Sender<Value>, environment: String, release: String) {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let mut event = base_event("fatal", format!("panic: {info}"), &environment, &release);
        event["exception"] = json!({ "values": [{
            "type": "panic",
            "value": info.to_string(),
            "stacktrace": null,
        }]});
        event["extra"] = json!({
            "backtrace": std::backtrace::Backtrace::force_capture().to_string(),
        });
        let _ = tx.try_send(event);
        previous(info);
    }));
}

impl<S> Layer<S> for SentryLayer
where
    S: Subscriber + for<'a> LookupSpan<'a>,
{
    fn on_new_span(&self, attrs: &span::Attributes<'_>, id: &span::Id, ctx: Context<'_, S>) {
        if attrs.metadata().name() != "request" {
            return;
        }
        let mut v = FieldVisitor::default();
        attrs.record(&mut v);
        if let (Some(span), Some(Value::String(rid))) = (ctx.span(id), v.fields.get("request_id")) {
            span.extensions_mut().insert(RequestId(rid.clone()));
        }
    }

    fn on_event(&self, event: &Event<'_>, ctx: Context<'_, S>) {
        if *event.metadata().level() != Level::ERROR {
            return;
        }
        if !self.allow() {
            self.dropped.fetch_add(1, Ordering::Relaxed);
            return;
        }
        let mut v = FieldVisitor::default();
        event.record(&mut v);
        let message = v
            .message
            .clone()
            .unwrap_or_else(|| event.metadata().name().to_owned());
        let mut out = base_event("error", message, &self.environment, &self.release);
        out["logger"] = json!(event.metadata().target());
        out["extra"] = json!(v.fields);
        let mut tags = serde_json::Map::new();
        if let Some(scope) = ctx.event_scope(event) {
            for span in scope.from_root() {
                if let Some(rid) = span.extensions().get::<RequestId>() {
                    tags.insert("request_id".into(), json!(rid.0));
                }
            }
        }
        if let Some(file) = event.metadata().file() {
            tags.insert(
                "location".into(),
                json!(format!("{file}:{}", event.metadata().line().unwrap_or(0))),
            );
        }
        out["tags"] = Value::Object(tags);
        let _ = self.tx.try_send(out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_dsns() {
        let d = Dsn::parse("https://abc123@o42.ingest.sentry.io/4501").unwrap();
        assert_eq!(d.key, "abc123");
        assert_eq!(
            d.envelope_url(),
            "https://o42.ingest.sentry.io/api/4501/envelope/"
        );
        let self_hosted = Dsn::parse("http://key:secret@glitchtip.local:8000/sentry/7").unwrap();
        assert_eq!(self_hosted.key, "key");
        assert_eq!(
            self_hosted.envelope_url(),
            "http://glitchtip.local:8000/sentry/api/7/envelope/"
        );
        assert!(Dsn::parse("not a dsn").is_none());
        assert!(Dsn::parse("https://host/1").is_none());
    }

    /// An `error!` inside a request span reaches the DSN's envelope endpoint
    /// with the request id.
    #[test]
    fn sends_error_events_to_the_dsn() {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let dsn = Dsn::parse(&format!("http://publickey@127.0.0.1:{port}/42")).unwrap();
        let subscriber = tracing_subscriber::registry().with(SentryLayer::start(dsn));
        tracing::subscriber::with_default(subscriber, || {
            let span = tracing::info_span!("request", request_id = "req-123");
            let _entered = span.enter();
            tracing::info!("not sent");
            tracing::error!(code = 7, "something broke");
        });
        let (mut conn, _) = listener.accept().unwrap();
        conn.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut received = Vec::new();
        let mut buf = [0u8; 8192];
        while !String::from_utf8_lossy(&received).contains("something broke") {
            match conn.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => received.extend_from_slice(&buf[..n]),
            }
        }
        let _ = conn.write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 0\r\n\r\n");
        let text = String::from_utf8_lossy(&received);
        assert!(text.starts_with("POST /api/42/envelope/ "), "{text}");
        assert!(text.contains("sentry_key=publickey"));
        assert!(text.contains("something broke"));
        assert!(text.contains("\"request_id\":\"req-123\""));
        assert!(!text.contains("not sent"));
    }
}
