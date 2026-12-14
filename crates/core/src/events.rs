//! Real-time event bus. Mutations publish here; GraphQL subscriptions and the
//! Leptos live socket fan events out to clients.
//!
//! Every event carries the `request_id` of the client that caused it so that
//! client can skip its own echo.
//!
//! **Several instances.** [`EventBus::new`] is in-process only (tests, tools).
//! The server uses [`EventBus::connect`], which also relays events through
//! Postgres `LISTEN/NOTIFY` on the `planio_events` channel so that every
//! instance sharing the database delivers them:
//!
//! - `publish` fans out locally right away (a `tokio::broadcast`), then hands
//!   the event to a forwarder task that sends `pg_notify` (one at a time, so
//!   events keep their order). Payloads over [`NOTIFY_LIMIT`] bytes are stored
//!   in the `events` table and only their id is notified; the cleanup job
//!   prunes that table.
//! - a listener task (one dedicated connection) receives the notifications,
//!   drops the ones carrying its own instance id (already delivered locally,
//!   so nothing is delivered twice) and re-publishes the rest locally. It
//!   reconnects with backoff when the connection drops.
//! - the same channel carries `{"k":"revoked","s":<session id>}` messages from
//!   the `sessions_notify_revoked` trigger, which feed
//!   [`crate::auth::Revocations`] (signed-out sessions stop working at once).
//!
//! The public API (`publish`, `emit`, `subscribe`) is the same either way.

use std::{
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use serde::{Deserialize, Serialize};
use tokio::sync::{broadcast, mpsc, oneshot};

use crate::{auth::Revocations, db::Db};

/// The Postgres channel events and revocations travel on.
pub const CHANNEL: &str = "planio_events";
/// `request_id` of events that every instance raises itself from a database
/// NOTIFY (`api::domains::notify::live`); they are delivered locally only.
pub const LOCAL_ONLY_REQUEST_ID: &str = "planio-db";
/// Largest message sent inline (Postgres refuses payloads of 8000 bytes or more).
pub const NOTIFY_LIMIT: usize = 7900;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Event {
    pub workspace_id: String,
    pub request_id: String,
    /// Subscription name, e.g. `taskUpdated`, matching the GraphQL schema.
    pub topic: String,
    /// Extra routing key for subscriptions scoped below a workspace
    /// (e.g. a teammate or project id). Empty when not needed.
    pub scope: String,
    pub payload: serde_json::Value,
}

/// Counters for `/metrics`.
#[derive(Debug, Default)]
pub struct BusStats {
    /// Events published on this instance.
    pub published: AtomicU64,
    /// Events relayed to Postgres (inline or through the `events` table).
    pub relayed: AtomicU64,
    /// Events received from other instances.
    pub received: AtomicU64,
    /// Events that could not be relayed (database unavailable).
    pub relay_errors: AtomicU64,
    /// Listener (re)connections.
    pub listener_connects: AtomicU64,
}

#[derive(Clone)]
pub struct EventBus {
    tx: broadcast::Sender<Event>,
    relay: Option<mpsc::Sender<Event>>,
    instance_id: Arc<str>,
    stats: Arc<BusStats>,
    /// Stops the listener when the last clone of the bus is dropped.
    _shutdown: Option<Arc<oneshot::Sender<()>>>,
}

impl Default for EventBus {
    fn default() -> Self {
        Self::new()
    }
}

/// What travels over NOTIFY.
#[derive(Serialize, Deserialize)]
struct Wire {
    /// Publishing instance.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    i: Option<String>,
    /// The event inline…
    #[serde(default, skip_serializing_if = "Option::is_none")]
    e: Option<Event>,
    /// …or the id of its `events` row.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    r: Option<i64>,
    /// Message kind: absent for events, `revoked` for a revoked session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    k: Option<String>,
    /// Session id (`k = revoked`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    s: Option<String>,
}

/// Events waiting to be relayed to other instances (see [`EventBus::connect`]).
const RELAY_QUEUE: usize = 10_000;

impl EventBus {
    /// An in-process bus (no other instance sees its events).
    pub fn new() -> Self {
        let (tx, _) = broadcast::channel(4096);
        Self {
            tx,
            relay: None,
            instance_id: crate::id::new_id("0IN").into(),
            stats: Arc::default(),
            _shutdown: None,
        }
    }

    /// A bus shared by every instance on this database (see the module docs).
    /// Session revocations feed [`Revocations::global`].
    pub fn connect(db: &Db) -> Self {
        Self::connect_with(db, Revocations::global().clone())
    }

    /// Like [`connect`](Self::connect) with an explicit revocation set.
    pub fn connect_with(db: &Db, revocations: Arc<Revocations>) -> Self {
        let mut bus = Self::new();
        // Bounded: if the database stalls, events beyond this are dropped
        // (counted in `relay_errors`) instead of piling up in memory.
        let (relay_tx, relay_rx) = mpsc::channel(RELAY_QUEUE);
        let (stop_tx, stop_rx) = oneshot::channel();
        bus.relay = Some(relay_tx);
        bus._shutdown = Some(Arc::new(stop_tx));
        tokio::spawn(forward(
            db.clone(),
            bus.instance_id.clone(),
            relay_rx,
            bus.stats.clone(),
        ));
        tokio::spawn(listen(
            db.clone(),
            bus.instance_id.clone(),
            bus.tx.clone(),
            revocations,
            bus.stats.clone(),
            stop_rx,
        ));
        bus
    }

    /// This instance's id (on every relayed event).
    pub fn instance_id(&self) -> &str {
        &self.instance_id
    }

    pub fn stats(&self) -> &BusStats {
        &self.stats
    }

    /// Whether events reach other instances.
    pub fn is_shared(&self) -> bool {
        self.relay.is_some()
    }

    pub fn publish(&self, event: Event) {
        self.stats.published.fetch_add(1, Ordering::Relaxed);
        // Events raised from a database NOTIFY (notifications, task history)
        // reach every instance's own listener: relaying them would deliver
        // them twice.
        if let Some(relay) = &self.relay
            && event.request_id != LOCAL_ONLY_REQUEST_ID
            && relay.try_send(event.clone()).is_err()
        {
            self.stats.relay_errors.fetch_add(1, Ordering::Relaxed);
            tracing::debug!(topic = %event.topic, "relay queue full; event not relayed");
        }
        // No receivers is fine.
        let _ = self.tx.send(event);
    }

    /// Convenience: publish a serializable payload.
    pub fn emit<T: Serialize>(
        &self,
        topic: &str,
        workspace_id: &str,
        request_id: &str,
        scope: &str,
        payload: &T,
    ) {
        self.publish(Event {
            workspace_id: workspace_id.to_owned(),
            request_id: request_id.to_owned(),
            topic: topic.to_owned(),
            scope: scope.to_owned(),
            payload: serde_json::to_value(payload).unwrap_or_default(),
        });
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.tx.subscribe()
    }
}

/// Send one event to the other instances.
async fn relay_one(db: &Db, instance: &str, event: Event) -> crate::Result<()> {
    let wire = Wire {
        i: Some(instance.to_owned()),
        e: Some(event),
        r: None,
        k: None,
        s: None,
    };
    let inline = serde_json::to_string(&wire)
        .map_err(|e| crate::Error::Internal(format!("encode event: {e}")))?;
    let message = if inline.len() <= NOTIFY_LIMIT {
        inline
    } else {
        let id: i64 = sqlx::query_scalar(
            "INSERT INTO events (instance_id, payload) VALUES ($1, $2) RETURNING id",
        )
        .bind(instance)
        .bind(sqlx::types::Json(&wire.e))
        .fetch_one(db)
        .await?;
        serde_json::to_string(&Wire {
            i: Some(instance.to_owned()),
            e: None,
            r: Some(id),
            k: None,
            s: None,
        })
        .map_err(|e| crate::Error::Internal(format!("encode event: {e}")))?
    };
    sqlx::query("SELECT pg_notify($1, $2)")
        .bind(CHANNEL)
        .bind(message)
        .execute(db)
        .await?;
    Ok(())
}

/// The forwarder: relays published events in order; retries briefly while the
/// database is unavailable, then drops the event (local clients already have
/// it; other instances' clients resync on their next read).
async fn forward(db: Db, instance: Arc<str>, mut rx: mpsc::Receiver<Event>, stats: Arc<BusStats>) {
    while let Some(event) = rx.recv().await {
        let mut attempt = 0u32;
        loop {
            match relay_one(&db, &instance, event.clone()).await {
                Ok(()) => {
                    stats.relayed.fetch_add(1, Ordering::Relaxed);
                    break;
                }
                Err(e) if attempt < 3 => {
                    attempt += 1;
                    tracing::debug!(error = %e, attempt, "relaying an event failed; retrying");
                    tokio::time::sleep(Duration::from_millis(100 * 2u64.pow(attempt))).await;
                }
                Err(e) => {
                    stats.relay_errors.fetch_add(1, Ordering::Relaxed);
                    tracing::warn!(error = %e, topic = %event.topic, "could not relay an event to other instances");
                    break;
                }
            }
        }
        if db.is_closed() {
            break;
        }
    }
}

/// Handle one notification.
async fn deliver(
    db: &Db,
    instance: &str,
    tx: &broadcast::Sender<Event>,
    revocations: &Revocations,
    stats: &BusStats,
    payload: &str,
) {
    let Ok(wire) = serde_json::from_str::<Wire>(payload) else {
        tracing::debug!("ignoring a malformed event notification");
        return;
    };
    if wire.k.as_deref() == Some("revoked") {
        if let Some(sid) = wire.s {
            revocations.insert(&sid);
        }
        return;
    }
    if wire.i.as_deref() == Some(instance) {
        return; // our own event, delivered locally already
    }
    let event = match (wire.e, wire.r) {
        (Some(e), _) => e,
        (None, Some(id)) => {
            let row: Result<Option<sqlx::types::Json<Event>>, _> =
                sqlx::query_scalar("SELECT payload FROM events WHERE id = $1")
                    .bind(id)
                    .fetch_optional(db)
                    .await;
            match row {
                Ok(Some(e)) => e.0,
                Ok(None) => return,
                Err(e) => {
                    tracing::warn!(error = %e, "could not load a large event");
                    return;
                }
            }
        }
        (None, None) => return,
    };
    stats.received.fetch_add(1, Ordering::Relaxed);
    let _ = tx.send(event);
}

/// The listener: receives other instances' events and session revocations.
async fn listen(
    db: Db,
    instance: Arc<str>,
    tx: broadcast::Sender<Event>,
    revocations: Arc<Revocations>,
    stats: Arc<BusStats>,
    mut stop: oneshot::Receiver<()>,
) {
    let mut backoff = Duration::from_millis(250);
    loop {
        let connected = async {
            let mut listener = sqlx::postgres::PgListener::connect_with(&db).await?;
            listener.listen(CHANNEL).await?;
            Ok::<_, sqlx::Error>(listener)
        };
        let mut listener = tokio::select! {
            _ = &mut stop => return,
            r = connected => match r {
                Ok(l) => l,
                Err(e) => {
                    if db.is_closed() {
                        return;
                    }
                    tracing::warn!(error = %e, "event listener could not connect; retrying");
                    tokio::select! {
                        _ = &mut stop => return,
                        _ = tokio::time::sleep(backoff) => {}
                    }
                    backoff = (backoff * 2).min(Duration::from_secs(10));
                    continue;
                }
            },
        };
        backoff = Duration::from_millis(250);
        stats.listener_connects.fetch_add(1, Ordering::Relaxed);
        // Revocations may have been missed while disconnected.
        if let Err(e) = revocations.resync(&db).await {
            tracing::warn!(error = %e, "could not reload revoked sessions");
        }
        loop {
            let next = tokio::select! {
                _ = &mut stop => return,
                n = listener.try_recv() => n,
            };
            match next {
                Ok(Some(n)) => {
                    deliver(&db, &instance, &tx, &revocations, &stats, n.payload()).await;
                }
                Ok(None) => {
                    // Connection lost; `try_recv` reconnects (and re-listens)
                    // on the next call. Notifications in between are lost.
                    tracing::warn!("event listener lost its connection; reconnecting");
                    stats.listener_connects.fetch_add(1, Ordering::Relaxed);
                    if let Err(e) = revocations.resync(&db).await {
                        tracing::warn!(error = %e, "could not reload revoked sessions");
                    }
                }
                Err(e) => {
                    if db.is_closed() {
                        return;
                    }
                    tracing::warn!(error = %e, "event listener failed; reconnecting");
                    break;
                }
            }
        }
        tokio::select! {
            _ = &mut stop => return,
            _ = tokio::time::sleep(backoff) => {}
        }
    }
}

/// Delete large-event rows older than `older_than` (cleanup job).
pub async fn prune(db: &Db, older_than: Duration) -> crate::Result<u64> {
    Ok(
        sqlx::query("DELETE FROM events WHERE created_at < now() - make_interval(secs => $1)")
            .bind(older_than.as_secs_f64())
            .execute(db)
            .await?
            .rows_affected(),
    )
}
