//! Live delivery: the database announces every new / coalesced / removed
//! notification (`pg_notify('planio_notify', …)`) and every task history change
//! (`planio_task_history`) when the writing transaction commits; this listener
//! turns them into event-bus events for `notificationEvents` and
//! `taskHistoryChanged`. It works whatever wrote the rows (any API path, a
//! scheduled job, another server instance).
//!
//! Every instance listens and publishes to its own subscribers; the event bus
//! does not relay these events (request id `planio-db`) to other instances,
//! so each is delivered once.

use std::time::Duration;

use planio_core::{db::Db, events::EventBus, repo::notify as repo};
use serde::Deserialize;
use sqlx::postgres::PgListener;
use tokio::task::JoinHandle;

use super::{inbox, reminders::HISTORY_TOPIC};

/// Request id of events raised by the database (never a client's).
pub const DB_REQUEST_ID: &str = planio_core::events::LOCAL_ONLY_REQUEST_ID;

#[derive(Deserialize)]
struct Payload {
    id: String,
    recipient: String,
    workspace: String,
    action: String,
}

async fn handle(db: &Db, bus: &EventBus, channel: &str, payload: &str) {
    if channel == "planio_task_history" {
        bus.emit(HISTORY_TOPIC, "", DB_REQUEST_ID, payload, &payload);
        return;
    }
    let Ok(p) = serde_json::from_str::<Payload>(payload) else {
        return;
    };
    let notification = if p.action == "upsert" {
        match repo::by_id(db, &p.id).await {
            Ok(Some(n)) => Some(n),
            // Gone again (e.g. cancelled in a later transaction).
            Ok(None) => return,
            Err(e) => {
                tracing::warn!(error = %e, "notification lookup failed");
                return;
            }
        }
    } else {
        None
    };
    inbox::publish(
        bus,
        &p.recipient,
        DB_REQUEST_ID,
        &inbox::BusEvent {
            action: p.action,
            ids: vec![p.id],
            workspace_id: p.workspace,
            notification,
        },
    );
}

/// Listen until the process ends (reconnecting with backoff).
pub fn spawn_listener(db: Db, bus: EventBus) -> JoinHandle<()> {
    tokio::spawn(async move {
        let mut backoff = Duration::from_millis(500);
        loop {
            match PgListener::connect_with(&db).await {
                Ok(mut listener) => {
                    if let Err(e) = listener
                        .listen_all(["planio_notify", "planio_task_history"])
                        .await
                    {
                        tracing::warn!(error = %e, "notification listener: LISTEN failed");
                    } else {
                        backoff = Duration::from_millis(500);
                        loop {
                            match listener.recv().await {
                                Ok(n) => handle(&db, &bus, n.channel(), n.payload()).await,
                                Err(e) => {
                                    tracing::warn!(error = %e, "notification listener lost its connection");
                                    break;
                                }
                            }
                        }
                    }
                }
                Err(e) => tracing::warn!(error = %e, "notification listener: connect failed"),
            }
            tokio::time::sleep(backoff).await;
            backoff = (backoff * 2).min(Duration::from_secs(30));
        }
    })
}
