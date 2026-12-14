//! Live updates: GraphQL subscriptions over one WebSocket per tab.
//!
//! - Protocol: `graphql-transport-ws` on `/api/subscription` (auth via the session cookie).
//! - Many subscriptions are multiplexed on one socket; the socket opens lazily with the
//!   first subscription and reconnects with exponential backoff (1s → 30s, jittered),
//!   refreshing the access token before each retry and re-subscribing everything.
//! - Every tab has a `request_id` ([`request_id()`]) generated once; send it in every
//!   mutation input and subscription variables so the server skips this tab's own echoes.
//! - Browser-only: during SSR [`use_subscription`] does nothing.
//!
//! ```ignore
//! use_subscription::<ProjectUpdated>(
//!     graphql::PROJECT_UPDATED,
//!     move || g.workspace_id().map(|id| json!({ "workspaceId": id, "requestId": request_id() })),
//!     move |data| g.projects.upsert(data.project_updated),
//! );
//! ```
//! `variables` is reactive: returning `None` pauses the subscription, a new value
//! re-subscribes. The subscription ends when the calling component is disposed.

use leptos::prelude::*;
use serde::de::DeserializeOwned;
use serde_json::Value;

/// This tab's request id (stable for the page's lifetime).
#[derive(Clone, Debug)]
pub struct RequestId(pub String);

/// Provide the request id and the realtime client (once, at the app root).
pub fn provide_realtime() {
    let id = new_request_id();
    provide_context(RequestIdValue(StoredValue::new(id.clone())));
    provide_context(RequestId(id));
    #[cfg(feature = "hydrate")]
    provide_context(client::Realtime::new());
}

/// The tab's `request_id` for mutation inputs and subscription variables.
pub fn request_id() -> String {
    use_context::<RequestId>()
        .map(|r| r.0)
        .unwrap_or_else(new_request_id)
}

#[derive(Clone, Copy)]
struct RequestIdValue(StoredValue<String>);

/// [`request_id()`] as a `Copy` handle owned by the app root, for command handles
/// whose callbacks (e.g. an Undo toast's) may run after the page that created
/// them is gone.
pub fn request_id_value() -> StoredValue<String> {
    use_context::<RequestIdValue>()
        .map(|r| r.0)
        .unwrap_or_else(|| StoredValue::new(request_id()))
}

fn new_request_id() -> String {
    #[cfg(feature = "hydrate")]
    {
        if let Some(uuid) = web_sys::window()
            .and_then(|w| w.crypto().ok())
            .map(|c| c.random_uuid())
        {
            return uuid;
        }
        format!(
            "{:x}{:x}",
            (js_sys::Math::random() * 1e16) as u64,
            (js_sys::Date::now()) as u64
        )
    }
    #[cfg(not(feature = "hydrate"))]
    {
        "ssr".to_owned()
    }
}

/// Subscribe to `document` while `variables()` returns `Some`; `on_data` gets each
/// `data` payload decoded as `T`. Decode errors are logged and skipped.
pub fn use_subscription<T, V, F>(document: &'static str, variables: V, on_data: F)
where
    T: DeserializeOwned + 'static,
    V: Fn() -> Option<Value> + 'static,
    F: Fn(T) + 'static,
{
    #[cfg(feature = "hydrate")]
    {
        let Some(rt) = use_context::<client::Realtime>() else {
            return;
        };
        let on_data = std::rc::Rc::new(on_data);
        let current = StoredValue::new(None::<String>);
        Effect::new(move |_| {
            let vars = variables();
            if let Some(old) = current.try_update_value(Option::take).flatten() {
                rt.unsubscribe(&old);
            }
            if let Some(vars) = vars {
                let on_data = on_data.clone();
                let id = rt.subscribe(
                    document,
                    vars,
                    std::rc::Rc::new(move |data: Value| match serde_json::from_value::<T>(data) {
                        Ok(v) => on_data(v),
                        Err(e) => leptos::logging::warn!("subscription payload: {e}"),
                    }),
                );
                current.set_value(Some(id));
            }
        });
        on_cleanup(move || {
            if let Some(old) = current.try_update_value(Option::take).flatten() {
                rt.unsubscribe(&old);
            }
        });
    }
    #[cfg(not(feature = "hydrate"))]
    {
        let _ = (document, variables, on_data);
    }
}

#[cfg(feature = "hydrate")]
mod client {
    use std::{cell::RefCell, collections::HashMap, rc::Rc};

    use gloo_timers::callback::Timeout;
    use leptos::prelude::*;
    use serde_json::{Value, json};
    use wasm_bindgen::{JsCast, closure::Closure};
    use web_sys::{CloseEvent, MessageEvent, WebSocket};

    type Callback = Rc<dyn Fn(Value)>;

    struct Sub {
        query: &'static str,
        variables: Value,
        on_next: Callback,
    }

    #[derive(Default)]
    struct State {
        ws: Option<WebSocket>,
        acked: bool,
        subs: HashMap<String, Sub>,
        next_id: u64,
        retries: u32,
        reconnect: Option<Timeout>,
        // Keep the JS callbacks alive for the socket's lifetime.
        handlers: Vec<Box<dyn std::any::Any>>,
    }

    type Shared = Rc<RefCell<State>>;

    /// `Copy` handle to the tab's subscription client.
    #[derive(Clone, Copy)]
    pub struct Realtime(StoredValue<Shared, LocalStorage>);

    impl Realtime {
        pub fn new() -> Self {
            Self(StoredValue::new_local(Rc::new(RefCell::new(
                State::default(),
            ))))
        }

        fn shared(&self) -> Shared {
            self.0.get_value()
        }

        pub fn subscribe(
            &self,
            query: &'static str,
            variables: Value,
            on_next: Callback,
        ) -> String {
            let shared = self.shared();
            let (id, send_now, need_connect) = {
                let mut s = shared.borrow_mut();
                s.next_id += 1;
                let id = s.next_id.to_string();
                s.subs.insert(
                    id.clone(),
                    Sub {
                        query,
                        variables,
                        on_next,
                    },
                );
                (id, s.acked, s.ws.is_none() && s.reconnect.is_none())
            };
            if send_now {
                send_subscribe(&shared, &id);
            } else if need_connect {
                connect(shared);
            }
            id
        }

        pub fn unsubscribe(&self, id: &str) {
            let shared = self.shared();
            let mut s = shared.borrow_mut();
            if s.subs.remove(id).is_some()
                && s.acked
                && let Some(ws) = &s.ws
            {
                let _ = ws.send_with_str(&json!({ "id": id, "type": "complete" }).to_string());
            }
        }
    }

    fn url() -> String {
        let loc = window().location();
        let scheme = if loc.protocol().unwrap_or_default() == "https:" {
            "wss"
        } else {
            "ws"
        };
        format!(
            "{scheme}://{}/api/subscription",
            loc.host().unwrap_or_default()
        )
    }

    fn send(shared: &Shared, msg: Value) {
        if let Some(ws) = &shared.borrow().ws {
            let _ = ws.send_with_str(&msg.to_string());
        }
    }

    fn send_subscribe(shared: &Shared, id: &str) {
        let msg = {
            let s = shared.borrow();
            let Some(sub) = s.subs.get(id) else { return };
            json!({ "id": id, "type": "subscribe", "payload": { "query": sub.query, "variables": sub.variables } })
        };
        send(shared, msg);
    }

    fn connect(shared: Shared) {
        let Ok(ws) = WebSocket::new_with_str(&url(), "graphql-transport-ws") else {
            schedule_reconnect(shared);
            return;
        };

        let on_open = {
            let shared = shared.clone();
            Closure::<dyn FnMut()>::new(move || {
                send(&shared, json!({ "type": "connection_init", "payload": {} }));
            })
        };
        let on_message = {
            let shared = shared.clone();
            Closure::<dyn FnMut(MessageEvent)>::new(move |e: MessageEvent| {
                let Some(text) = e.data().as_string() else {
                    return;
                };
                let Ok(msg) = serde_json::from_str::<Value>(&text) else {
                    return;
                };
                handle_message(&shared, msg);
            })
        };
        let on_close = {
            let shared = shared.clone();
            Closure::<dyn FnMut(CloseEvent)>::new(move |_e: CloseEvent| {
                {
                    let mut s = shared.borrow_mut();
                    s.ws = None;
                    s.acked = false;
                    // `handlers` (including this closure) are replaced on the next connect.
                }
                if !shared.borrow().subs.is_empty() {
                    schedule_reconnect(shared.clone());
                }
            })
        };
        ws.set_onopen(Some(on_open.as_ref().unchecked_ref()));
        ws.set_onmessage(Some(on_message.as_ref().unchecked_ref()));
        ws.set_onclose(Some(on_close.as_ref().unchecked_ref()));

        let mut s = shared.borrow_mut();
        s.ws = Some(ws);
        s.handlers = vec![Box::new(on_open), Box::new(on_message), Box::new(on_close)];
    }

    fn handle_message(shared: &Shared, msg: Value) {
        let kind = msg.get("type").and_then(Value::as_str).unwrap_or_default();
        let id = msg.get("id").and_then(Value::as_str).map(str::to_owned);
        match kind {
            "connection_ack" => {
                let ids: Vec<String> = {
                    let mut s = shared.borrow_mut();
                    s.acked = true;
                    s.retries = 0;
                    s.subs.keys().cloned().collect()
                };
                for id in ids {
                    send_subscribe(shared, &id);
                }
            }
            "next" => {
                let Some(id) = id else { return };
                let cb = shared.borrow().subs.get(&id).map(|s| s.on_next.clone());
                let payload = msg.get("payload").cloned().unwrap_or(Value::Null);
                if let Some(errors) = payload.get("errors") {
                    leptos::logging::warn!("subscription {id} errors: {errors}");
                }
                if let (Some(cb), Some(data)) = (cb, payload.get("data").filter(|d| !d.is_null())) {
                    cb(data.clone());
                }
            }
            "error" => {
                leptos::logging::warn!(
                    "subscription {:?} failed: {}",
                    id,
                    msg.get("payload").cloned().unwrap_or_default()
                );
                if let Some(id) = id {
                    shared.borrow_mut().subs.remove(&id);
                }
            }
            "complete" => {
                if let Some(id) = id {
                    shared.borrow_mut().subs.remove(&id);
                }
            }
            "ping" => send(shared, json!({ "type": "pong" })),
            _ => {}
        }
    }

    fn schedule_reconnect(shared: Shared) {
        let delay = {
            let mut s = shared.borrow_mut();
            if s.reconnect.is_some() {
                return;
            }
            let base = 1000u32.saturating_mul(1 << s.retries.min(5)).min(30_000);
            s.retries += 1;
            base + (js_sys::Math::random() * 500.0) as u32
        };
        let timer_shared = shared.clone();
        let timer = Timeout::new(delay, move || {
            timer_shared.borrow_mut().reconnect = None;
            let shared = timer_shared.clone();
            leptos::task::spawn_local(async move {
                // The access cookie may have expired (15 min); refresh before retrying.
                let _ = crate::api::refresh().await;
                if !shared.borrow().subs.is_empty() && shared.borrow().ws.is_none() {
                    connect(shared);
                }
            });
        });
        shared.borrow_mut().reconnect = Some(timer);
    }
}
