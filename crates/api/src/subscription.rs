//! Subscriptions over the in-process event bus.
//!
//! Mutations call `ctx.bus().emit(topic, workspace_id, request_id, scope, &payload)`;
//! subscription resolvers call [`subscribe`] with the same topic. Events from the
//! subscriber's own `request_id` are skipped: a client already applied its own
//! change, so it only needs everyone else's.

use futures::{Stream, StreamExt};
use planio_core::events::EventBus;
use serde::de::DeserializeOwned;
use tokio::sync::broadcast::error::RecvError;

/// What a subscription listens to.
pub enum Scope<'a> {
    /// Events for a workspace (`xUpdated(workspaceId:, requestId:)`).
    Workspace(&'a str),
    /// Events for a single entity or sub-scope (`xUpdated(id:, requestId:)`).
    Key(&'a str),
}

pub fn subscribe<T>(
    bus: &EventBus,
    topic: &'static str,
    scope: Scope<'_>,
    request_id: String,
) -> impl Stream<Item = T> + Send + 'static + use<T>
where
    T: DeserializeOwned + Send + 'static,
{
    let (ws, key) = match scope {
        Scope::Workspace(w) => (Some(w.to_owned()), None),
        Scope::Key(k) => (None, Some(k.to_owned())),
    };
    let rx = bus.subscribe();
    futures::stream::unfold(rx, |mut rx| async move {
        loop {
            match rx.recv().await {
                Ok(ev) => return Some((ev, rx)),
                Err(RecvError::Lagged(_)) => continue,
                Err(RecvError::Closed) => return None,
            }
        }
    })
    .filter_map(move |ev| {
        let matches = ev.topic == topic
            && ev.request_id != request_id
            && ws.as_ref().is_none_or(|w| *w == ev.workspace_id)
            && key.as_ref().is_none_or(|k| *k == ev.scope);
        let out = if matches {
            serde_json::from_value::<T>(ev.payload).ok()
        } else {
            None
        };
        async move { out }
    })
}
