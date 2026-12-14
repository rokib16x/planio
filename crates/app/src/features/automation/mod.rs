//! Work management in the app: repeating tasks (the task detail's Repeat
//! row and a row/card icon), time tracking (estimate, timer, entries, the
//! header timer, the list's Time column, My Tasks totals, the project time
//! report), project rules ("Customize → Rules") and the `/workload` page.
//!
//! [`AutomationState`] (provided by the app shell) keeps the workspace-wide
//! data the lists need: which tasks repeat, per-task time totals, the
//! viewer's running timer and which comments rules posted. It is loaded once
//! per workspace and kept live over subscriptions (`taskRepeatChanged`,
//! `timeTrackingChanged`, `myTimerChanged`).

pub mod graphql;
pub mod icons;
pub mod repeat;
pub mod report;
pub mod rules;
pub mod time;
pub mod workload;

use std::collections::{HashMap, HashSet};

use leptos::{prelude::*, task::spawn_local};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};

pub use repeat::{RepeatIcon, TaskAutomationFields};
pub use rules::{ProjectCustomizeButton, RuleCommentBadge};
pub use time::{HeaderTimer, MyTimeTotalsBar, TimeCell, TimeColumnToggle, TimeHeaderCell};
pub use workload::WorkloadPage;

use crate::{
    api::{gql, handle_error},
    components::ui::use_toasts,
    realtime::{request_id, use_subscription},
    state::global::GlobalState,
};

/// Run a query and decode one field.
pub async fn fetch<T: DeserializeOwned>(doc: &str, field: &str, vars: Value) -> Result<T, String> {
    let v = gql::<Value>(doc, vars)
        .await
        .map_err(|e| handle_error(e).to_string())?;
    serde_json::from_value(v.get(field).cloned().unwrap_or(Value::Null)).map_err(|e| e.to_string())
}

/// Run a mutation; toast `title` on failure.
pub async fn mutate<T: DeserializeOwned>(
    doc: &str,
    field: &str,
    vars: Value,
    title: &str,
) -> Option<T> {
    let toasts = use_toasts();
    match fetch::<T>(doc, field, vars).await {
        Ok(v) => Some(v),
        Err(e) => {
            toasts.error(title.to_owned(), e);
            None
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Totals {
    pub task_id: String,
    pub estimate_minutes: Option<i64>,
    pub tracked_seconds: i64,
    pub running_count: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TimeEntry {
    pub id: String,
    pub task_id: String,
    pub teammate_id: String,
    pub entry_date: String,
    pub duration_seconds: i64,
    pub started_at: Option<String>,
    pub running: bool,
    pub note: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RunningTimer {
    pub task_name: String,
    pub entry: TimeEntry,
}

/// Workspace-wide work-management data. `Copy`.
#[derive(Clone, Copy)]
pub struct AutomationState {
    pub repeating: RwSignal<HashSet<String>>,
    pub totals: RwSignal<HashMap<String, Totals>>,
    pub timer: RwSignal<Option<RunningTimer>>,
    /// Comment id → rule name, for comments posted by rules.
    pub rule_comments: RwSignal<HashMap<String, String>>,
    /// Seconds since the epoch, ticking while a timer runs (display only).
    pub now: RwSignal<i64>,
    /// The list's Time column is shown (per browser).
    pub time_column: RwSignal<bool>,
}

pub fn use_automation() -> AutomationState {
    expect_context::<AutomationState>()
}

pub fn now_secs() -> i64 {
    #[cfg(feature = "hydrate")]
    {
        (js_sys::Date::now() / 1000.0) as i64
    }
    #[cfg(not(feature = "hydrate"))]
    {
        chrono::Utc::now().timestamp()
    }
}

/// Seconds a running entry has run so far.
pub fn elapsed(entry: &TimeEntry, now: i64) -> i64 {
    entry
        .started_at
        .as_deref()
        .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
        .map(|t| (now - t.timestamp()).max(0))
        .unwrap_or(0)
}

#[cfg_attr(not(feature = "hydrate"), allow(dead_code))]
const TIME_COLUMN_KEY: &str = "planio_time_column";

fn stored_time_column() -> bool {
    #[cfg(feature = "hydrate")]
    {
        window()
            .local_storage()
            .ok()
            .flatten()
            .and_then(|s| s.get_item(TIME_COLUMN_KEY).ok().flatten())
            .is_none_or(|v| v != "0")
    }
    #[cfg(not(feature = "hydrate"))]
    {
        true
    }
}

pub fn set_time_column(on: bool) {
    use_automation().time_column.set(on);
    #[cfg(feature = "hydrate")]
    if let Some(s) = window().local_storage().ok().flatten() {
        let _ = s.set_item(TIME_COLUMN_KEY, if on { "1" } else { "0" });
    }
}

/// The browser's IANA time zone.
pub fn browser_time_zone() -> Option<String> {
    #[cfg(feature = "hydrate")]
    {
        let f = js_sys::Intl::DateTimeFormat::new(&js_sys::Array::new(), &js_sys::Object::new());
        js_sys::Reflect::get(&f.resolved_options(), &"timeZone".into())
            .ok()
            .and_then(|v| v.as_string())
            .filter(|s| !s.is_empty())
    }
    #[cfg(not(feature = "hydrate"))]
    {
        None
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RepeatChanged {
    task_repeat_changed: RepeatChange,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RepeatChange {
    task_id: String,
    repeat: Option<Value>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TimeChanged {
    time_tracking_changed: TimeChange,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TimeChange {
    task_id: String,
    totals: Totals,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TimerChanged {
    my_timer_changed: TimerChange,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TimerChange {
    running: Option<RunningTimer>,
}

/// Provide [`AutomationState`] and keep it loaded and live (app shell).
pub fn provide_automation() {
    let g = expect_context::<GlobalState>();
    let s = AutomationState {
        repeating: RwSignal::new(HashSet::new()),
        totals: RwSignal::new(HashMap::new()),
        timer: RwSignal::new(None),
        rule_comments: RwSignal::new(HashMap::new()),
        now: RwSignal::new(now_secs()),
        time_column: RwSignal::new(true),
    };
    provide_context(s);

    // Browser-only loads (the lists and the header render without them first).
    Effect::new(move |prev: Option<Option<String>>| {
        let ws = g.workspace_id();
        if prev.as_ref() == Some(&ws) {
            return ws;
        }
        s.time_column.set(stored_time_column());
        if let Some(w) = ws.clone() {
            spawn_local(async move {
                if let Ok(ids) = fetch::<Vec<String>>(
                    graphql::REPEATING_TASK_IDS,
                    "repeatingTaskIds",
                    json!({ "w": w }),
                )
                .await
                {
                    s.repeating.set(ids.into_iter().collect());
                }
                if let Ok(list) = fetch::<Vec<Totals>>(
                    graphql::WORKSPACE_TIME_TOTALS,
                    "workspaceTimeTotals",
                    json!({ "w": w }),
                )
                .await
                {
                    s.totals
                        .set(list.into_iter().map(|t| (t.task_id.clone(), t)).collect());
                }
            });
        }
        ws
    });
    Effect::new(move |_| {
        spawn_local(async move {
            if let Ok(t) = fetch::<Option<RunningTimer>>(
                graphql::MY_RUNNING_TIMER,
                "myRunningTimer",
                json!({}),
            )
            .await
            {
                s.timer.set(t);
            }
            // The time zone preference defaults to the browser's.
            if let Ok(p) = fetch::<Value>(graphql::MY_TIME_ZONE, "myPreferences", json!({})).await
                && p.get("timeZone")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .is_empty()
                && let Some(tz) = browser_time_zone()
            {
                let _ = fetch::<Value>(
                    graphql::SET_TIME_ZONE,
                    "updateMyPreferences",
                    json!({ "i": { "timeZone": tz, "requestId": request_id() } }),
                )
                .await;
            }
        });
    });
    // Tick once a second while a timer runs.
    #[cfg(feature = "hydrate")]
    {
        let handle = StoredValue::new_local(None::<gloo_timers::callback::Interval>);
        Effect::new(move |_| {
            let running = s.timer.with(|t| t.is_some());
            if running {
                s.now.set(now_secs());
                handle.set_value(Some(gloo_timers::callback::Interval::new(
                    1000,
                    move || {
                        s.now.try_set(now_secs());
                    },
                )));
            } else {
                handle.set_value(None);
            }
        });
    }

    let vars = move || {
        g.workspace_id()
            .map(|id| json!({ "workspaceId": id, "requestId": request_id() }))
    };
    use_subscription::<RepeatChanged, _, _>(graphql::TASK_REPEAT_CHANGED, vars, move |d| {
        let c = d.task_repeat_changed;
        s.repeating.update(|set| {
            if c.repeat.is_some() {
                set.insert(c.task_id);
            } else {
                set.remove(&c.task_id);
            }
        });
    });
    use_subscription::<TimeChanged, _, _>(graphql::TIME_CHANGED, vars, move |d| {
        let c = d.time_tracking_changed;
        s.totals.update(|m| {
            m.insert(c.task_id, c.totals);
        });
    });
    use_subscription::<TimerChanged, _, _>(
        graphql::MY_TIMER_CHANGED,
        move || Some(json!({ "requestId": request_id() })),
        move |d| s.timer.set(d.my_timer_changed.running),
    );
    register_palette_actions(s);
}

/// The open task (`…/task/:id`) and project (`/projects/:id`) of a path.
fn path_ids(path: &str) -> (Option<String>, Option<String>) {
    let parts: Vec<&str> = path.split('/').collect();
    let after = |key: &str| {
        parts
            .iter()
            .position(|p| *p == key)
            .and_then(|i| parts.get(i + 1))
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
    };
    (after("task"), after("projects"))
}

fn current_path() -> String {
    #[cfg(feature = "hydrate")]
    {
        window().location().pathname().unwrap_or_default()
    }
    #[cfg(not(feature = "hydrate"))]
    {
        String::new()
    }
}

/// Command palette (Ctrl/⌘+K) actions: start / stop the timer, open the
/// workload, add a rule to the current project.
fn register_palette_actions(s: AutomationState) {
    use crate::{
        components::ui::IconName,
        features::integrations::palette::{PaletteCommand, use_palette},
    };
    let Some(palette) = use_palette() else { return };
    let e = use_context::<crate::state::entities::EntityState>();
    let navigate = crate::nav::stored_navigate();
    let go = move |to: String| {
        navigate.with_value(|n| n(&to, Default::default()));
    };
    palette.register(
        PaletteCommand::new(
            "automation.start_timer",
            "Start timer on this task",
            IconName::Play,
            move || match path_ids(&current_path()).0 {
                Some(id) => {
                    let name = e
                        .and_then(|e| e.tasks.with(&id, |t| t.map(|t| t.name.clone())))
                        .unwrap_or_default();
                    time::start_timer(id, name);
                }
                None => {
                    use_toasts().info(
                        "Open a task first",
                        "The timer starts on the task you have open.",
                    );
                }
            },
        )
        .keywords("time tracking track clock"),
    );
    palette.register(
        PaletteCommand::new(
            "automation.stop_timer",
            "Stop timer",
            IconName::Pause,
            move || {
                if s.timer.get_untracked().is_some() {
                    time::stop_timer();
                }
            },
        )
        .keywords("time tracking clock"),
    );
    palette.register(
        PaletteCommand::new(
            "automation.workload",
            "Open workload",
            IconName::Group,
            move || go("/workload".into()),
        )
        .keywords("capacity people schedule"),
    );
    palette.register(
        PaletteCommand::new(
            "automation.add_rule",
            "Add rule…",
            IconName::Customize,
            move || match path_ids(&current_path()).1 {
                Some(p) => go(format!("/projects/{p}/list?rules=1")),
                None => {
                    use_toasts().info("Open a project first", "Rules belong to a project.");
                }
            },
        )
        .keywords("automation customize when then"),
    );
}

/// Today (browser local) as YYYY-MM-DD.
pub fn today_str() -> String {
    crate::features::task_detail::time::today()
        .format("%Y-%m-%d")
        .to_string()
}
