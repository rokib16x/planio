//! Notifications in the app (API `domains/notify`):
//!
//! - [`NotifyState`] (provided by the app layout): the unread count of the
//!   current workspace (the Inbox nav badge) and the latest live event;
//! - [`NotifySync`]: subscribes to `notificationEvents`, keeps the count,
//!   hands events to the Inbox and shows desktop notifications for new
//!   entries (Settings → Notifications → Browser notifications);
//! - [`task`]: the task drawer's bell menu ("Remind me", mute);
//! - [`history`]: the task drawer's "All activity" / history feed;
//! - [`MuteMenuItem`]: "Mute notifications" in the project menu.

pub mod graphql;
pub mod history;
pub mod task;

use leptos::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    api::gql,
    components::ui::{Icon, IconName, MenuItem, use_toasts},
    features::settings::use_prefs,
    realtime::{request_id, use_subscription},
    state::global::GlobalState,
};

/// One Inbox entry (`NotificationFragment` without the task objects).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct NotificationItem {
    pub id: String,
    pub workspace_id: String,
    pub kind: String,
    pub category: String,
    pub actor_id: Option<String>,
    pub actor_ids: Vec<String>,
    pub task_id: Option<String>,
    pub task_ids: Vec<String>,
    pub project_id: Option<String>,
    pub task_feed_id: Option<String>,
    pub message_id: Option<String>,
    pub data: Value,
    pub count: i32,
    pub created_at: String,
    pub updated_at: String,
    pub read_at: Option<String>,
    pub archived_at: Option<String>,
    pub is_read: bool,
    pub is_archived: bool,
}

impl NotificationItem {
    /// `data[key]` as a string ("" when missing).
    pub fn data_str(&self, key: &str) -> String {
        self.data
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    }

    /// The tasks the entry is about (its task, or the tasks of `task_added`).
    pub fn task_list(&self) -> Vec<String> {
        match &self.task_id {
            Some(t) => vec![t.clone()],
            None => self.task_ids.clone(),
        }
    }

    /// Where the entry opens.
    pub fn href(&self) -> String {
        if let Some(t) = self.task_list().first() {
            return format!("/inbox/task/{t}");
        }
        if self.message_id.is_some() {
            return format!("/workspaces/{}/messages", self.workspace_id);
        }
        if let Some(p) = &self.project_id {
            return format!("/projects/{p}/overview");
        }
        "/inbox".into()
    }

    /// "Alex assigned you a task", with the names the app knows. Tracked.
    pub fn headline(&self, g: &GlobalState) -> String {
        let mut ids = self.actor_ids.clone();
        if ids.is_empty() {
            ids.extend(self.actor_id.clone());
        }
        let me = g.me_id().unwrap_or_default();
        let names: Vec<String> = ids
            .iter()
            .rev()
            .map(|id| {
                if *id == me {
                    "You".to_owned()
                } else {
                    g.person(id)
                        .map(|p| p.name)
                        .filter(|n| !n.is_empty())
                        .unwrap_or_else(|| "Someone".into())
                }
            })
            .collect();
        planio_core::models::notification::headline(&self.kind, &names, self.count, &self.data)
    }
}

/// An entry as the API sends it, with the task objects for the stores.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RawNotification {
    #[serde(flatten)]
    pub item: NotificationItem,
    pub task: Option<Value>,
    pub tasks: Vec<Value>,
}

impl RawNotification {
    /// Split into the entry and its task objects.
    pub fn split(self) -> (NotificationItem, Vec<Value>) {
        let mut tasks = self.tasks;
        tasks.extend(self.task);
        (self.item, tasks)
    }
}

/// A live change of the viewer's Inbox (`notificationEvents`).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct NotifyEvent {
    /// `upsert`, `delete`, `read`, `unread`, `archive`, `unarchive`.
    pub action: String,
    pub ids: Vec<String>,
    pub unread_count: i64,
    pub notification: Option<RawNotification>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct EventData {
    notification_events: NotifyEvent,
}

/// Notification state shared by the layout (badge) and the Inbox.
#[derive(Clone, Copy)]
pub struct NotifyState {
    /// Unread entries in the current workspace.
    pub unread: RwSignal<i64>,
    /// The latest live event with a sequence number (the Inbox applies each once).
    pub last_event: RwSignal<Option<(u64, NotifyEvent)>>,
    seq: StoredValue<u64>,
}

impl NotifyState {
    pub fn new() -> Self {
        Self {
            unread: RwSignal::new(0),
            last_event: RwSignal::new(None),
            seq: StoredValue::new(0),
        }
    }

    fn push(&self, event: NotifyEvent) {
        self.seq.update_value(|s| *s += 1);
        self.last_event.set(Some((self.seq.get_value(), event)));
    }

    /// Change the unread count locally (optimistic read / archive).
    pub fn adjust(&self, delta: i64) {
        self.unread.update(|n| *n = (*n + delta).max(0));
    }

    /// Re-read the unread count from the server.
    pub fn refresh(&self, workspace_id: String) {
        let unread = self.unread;
        leptos::task::spawn_local(async move {
            if let Ok(v) = gql::<Value>(
                graphql::UNREAD_COUNT,
                json!({ "workspaceId": workspace_id }),
            )
            .await
                && let Some(n) = v.get("notificationUnreadCount").and_then(Value::as_i64)
            {
                unread.set(n);
            }
        });
    }
}

impl Default for NotifyState {
    fn default() -> Self {
        Self::new()
    }
}

/// The provided [`NotifyState`] (a detached one outside the app layout).
pub fn use_notify() -> NotifyState {
    use_context::<NotifyState>().unwrap_or_default()
}

/// Live notification sync (rendered once by the app layout).
#[component]
pub fn NotifySync() -> impl IntoView {
    let state = use_notify();
    let g = expect_context::<GlobalState>();
    let e = expect_context::<crate::state::entities::EntityState>();
    let prefs = use_prefs();
    // Browser only (effects don't run during SSR).
    Effect::new(move |_| {
        if let Some(ws) = g.workspace_id() {
            state.refresh(ws);
        }
    });
    use_subscription::<EventData, _, _>(
        graphql::NOTIFICATION_EVENTS,
        move || {
            g.workspace_id()
                .map(|w| json!({ "workspaceId": w, "requestId": request_id() }))
        },
        move |d| {
            let ev = d.notification_events;
            state.unread.set(ev.unread_count);
            if ev.action == "upsert"
                && let Some(raw) = &ev.notification
            {
                let item = raw.item.clone();
                let tasks: Vec<Value> = raw.tasks.iter().cloned().chain(raw.task.clone()).collect();
                crate::features::inbox::seed_tasks_into(e, Some(g), tasks);
                let enabled = prefs.prefs.with_untracked(|p| {
                    p.browser_notifications && p.inbox_notifications.category(&item.category)
                });
                if enabled && !item.is_read {
                    desktop(&g, &e, &item);
                }
            }
            state.push(ev);
        },
    );
}

/// Show a desktop notification for an entry.
fn desktop(g: &GlobalState, e: &crate::state::entities::EntityState, item: &NotificationItem) {
    let title = untrack(|| item.headline(g));
    let mut body = untrack(|| {
        item.task_list()
            .first()
            .and_then(|t| e.tasks.with(t, |t| t.map(|t| t.name.clone())))
            .unwrap_or_default()
    });
    let excerpt = item.data_str("excerpt");
    if !excerpt.is_empty() {
        body = if body.is_empty() {
            excerpt
        } else {
            format!("{body}\n{excerpt}")
        };
    }
    crate::features::settings::browser::show(&title, &body, &item.href());
}

/// The unread badge (e.g. on the Inbox nav item); nothing when 0.
#[component]
pub fn UnreadBadge() -> impl IntoView {
    let state = use_notify();
    view! {
        <Show when=move || { state.unread.get() > 0 }>
            <span class="pl-notify-badge" aria-label=move || format!("{} unread", state.unread.get())>
                {move || {
                    let n = state.unread.get();
                    if n > 99 { "99+".to_owned() } else { n.to_string() }
                }}
            </span>
        </Show>
    }
}

/// Mute / unmute a task or project for the viewer (optimistic).
pub fn set_muted(target_id: String, muted: bool, signal: RwSignal<bool>) {
    let g = expect_context::<GlobalState>();
    let Some(ws) = untrack(|| g.workspace_id()) else {
        return;
    };
    let toasts = use_toasts();
    let prev = signal.get_untracked();
    signal.set(muted);
    leptos::task::spawn_local(async move {
        let r = gql::<Value>(
            graphql::SET_MUTE,
            json!({ "input": { "workspaceId": ws, "targetId": target_id, "muted": muted, "requestId": request_id() } }),
        )
        .await;
        match r {
            Ok(_) => {
                toasts.success(
                    if muted {
                        "Notifications muted"
                    } else {
                        "Notifications unmuted"
                    },
                    "",
                );
            }
            Err(e) => {
                signal.set(prev);
                toasts.error("Couldn't change notifications", e.to_string());
            }
        }
    });
}

/// Load whether the viewer muted a target (`direct`: exactly this one).
pub fn load_muted(target_id: String, direct: bool, signal: RwSignal<bool>) {
    leptos::task::spawn_local(async move {
        if let Ok(v) = gql::<Value>(
            graphql::MUTED,
            json!({ "targetId": target_id, "direct": direct }),
        )
        .await
            && let Some(m) = v.get("notificationMuted").and_then(Value::as_bool)
        {
            signal.set(m);
        }
    });
}

/// "Mute notifications" / "Unmute notifications" in a project's menu.
#[component]
pub fn MuteMenuItem(#[prop(into)] target_id: Signal<String>) -> impl IntoView {
    let muted = RwSignal::new(false);
    Effect::new(move |_| load_muted(target_id.get(), true, muted));
    view! {
        <MenuItem on_select=move || set_muted(target_id.get_untracked(), !muted.get_untracked(), muted)>
            <Icon icon=IconName::Bell color="fg.muted" />
            {move || if muted.get() { "Unmute notifications" } else { "Mute notifications" }}
        </MenuItem>
    }
}

#[cfg(all(test, feature = "ssr"))]
mod tests {
    /// Every document is valid against the live schema (errors other than
    /// validation, e.g. `UNAUTHENTICATED`, are fine).
    #[tokio::test]
    async fn documents_match_the_schema() {
        use async_graphql::parser::types::{BaseType, DocumentOperations};
        use futures::StreamExt;

        let db = planio_core::db::Db::connect_lazy("postgres://localhost/none").unwrap();
        let schema = planio_api::build_schema(db, planio_core::events::EventBus::new());
        for doc in super::graphql::ALL {
            let parsed =
                async_graphql::parser::parse_query(doc).unwrap_or_else(|e| panic!("{doc}\n=> {e}"));
            // Placeholder values for the variables (only validity is checked).
            let mut vars = serde_json::Map::new();
            let ops: Vec<_> = match &parsed.operations {
                DocumentOperations::Single(op) => vec![op.node.clone()],
                DocumentOperations::Multiple(m) => m.values().map(|o| o.node.clone()).collect(),
            };
            for op in ops {
                for v in op.variable_definitions {
                    let ty = &v.node.var_type.node;
                    let value = match &ty.base {
                        BaseType::List(_) => serde_json::json!([]),
                        BaseType::Named(n) => match n.as_str() {
                            "Boolean" => serde_json::json!(false),
                            "Int" => serde_json::json!(1),
                            "Time" => serde_json::json!("2030-01-01T00:00:00Z"),
                            "ID" | "String" => serde_json::json!("x"),
                            _ => serde_json::json!({}),
                        },
                    };
                    vars.insert(v.node.name.node.to_string(), value);
                }
            }
            let req = || {
                async_graphql::Request::new(*doc).variables(async_graphql::Variables::from_json(
                    serde_json::Value::Object(vars.clone()),
                ))
            };
            let errors = if doc.trim_start().starts_with("subscription") {
                let mut s = schema.execute_stream(req());
                match s.next().await {
                    Some(r) => r.errors,
                    None => Vec::new(),
                }
            } else {
                schema.execute(req()).await.errors
            };
            for e in errors {
                // Resolver errors (UNAUTHENTICATED…) carry a code; incomplete
                // placeholder inputs are fine too.
                assert!(
                    e.extensions.is_some() || e.message.starts_with("Invalid value for argument"),
                    "{doc}\n=> {}",
                    e.message
                );
            }
        }
    }
}
