//! Time tracking in the app: the task detail's Time row (estimate, timer,
//! manual entries), the header timer, the list's Time column and the My
//! Tasks totals.

use leptos::{prelude::*, task::spawn_local};
use planio_core::models::automation::{format_clock, format_duration, parse_duration_minutes};
use serde::Deserialize;
use serde_json::json;

use super::{
    RunningTimer, TimeEntry, Totals, elapsed, fetch, graphql as q,
    icons::{Glyph, Glyph as GlyphIcon},
    mutate, now_secs, set_time_column, today_str, use_automation,
};
use crate::{
    components::ui::{AvatarSize, Button, ButtonSize, ButtonVariant, Palette, use_toasts},
    features::{task_detail::form::Row, teammate::TeammateAvatar},
    realtime::request_id,
    state::global::GlobalState,
};

/// Seconds tracked on a task, the viewer's running timer included.
fn tracked_now(s: &super::AutomationState, task_id: &str) -> i64 {
    let base = s
        .totals
        .with(|m| m.get(task_id).map(|t| t.tracked_seconds))
        .unwrap_or(0);
    let running = s.timer.with(|t| {
        t.as_ref()
            .filter(|t| t.entry.task_id == task_id)
            .map(|t| elapsed(&t.entry, s.now.get()))
    });
    base + running.unwrap_or(0)
}

/// Start a timer on a task (optimistic: shows at once, rolls back on error).
pub fn start_timer(task_id: String, task_name: String) {
    let s = use_automation();
    let g = expect_context::<GlobalState>();
    let Some(ws) = g.workspace_id() else { return };
    let prev = s.timer.get_untracked();
    let started = chrono::DateTime::from_timestamp(now_secs(), 0)
        .unwrap_or_default()
        .to_rfc3339();
    s.timer.set(Some(RunningTimer {
        task_name,
        entry: TimeEntry {
            task_id: task_id.clone(),
            started_at: Some(started),
            running: true,
            ..Default::default()
        },
    }));
    spawn_local(async move {
        match mutate::<TimeEntry>(
            q::START_TIMER,
            "startTimer",
            json!({ "i": { "taskId": task_id, "workspaceId": ws, "requestId": request_id() } }),
            "Couldn't start the timer",
        )
        .await
        {
            Some(e) => s.timer.update(|t| {
                if let Some(t) = t {
                    t.entry = e;
                }
            }),
            None => s.timer.set(prev),
        }
    });
}

/// Stop the viewer's timer (optimistic).
pub fn stop_timer() {
    let s = use_automation();
    let prev = s.timer.get_untracked();
    let Some(running) = prev.clone() else { return };
    s.timer.set(None);
    // The task's total grows by the elapsed time right away.
    let secs = elapsed(&running.entry, now_secs());
    let tid = running.entry.task_id.clone();
    s.totals.update(|m| {
        let t = m.entry(tid.clone()).or_insert_with(|| Totals {
            task_id: tid.clone(),
            ..Default::default()
        });
        t.tracked_seconds += secs;
    });
    spawn_local(async move {
        if mutate::<Option<TimeEntry>>(
            q::STOP_TIMER,
            "stopTimer",
            json!({ "i": { "requestId": request_id() } }),
            "Couldn't stop the timer",
        )
        .await
        .is_none()
        {
            s.timer.set(prev);
            s.totals.update(|m| {
                if let Some(t) = m.get_mut(&tid) {
                    t.tracked_seconds -= secs;
                }
            });
        }
    });
}

/// The header's running timer: elapsed time, the task, and Stop.
#[component]
pub fn HeaderTimer() -> impl IntoView {
    let s = use_automation();
    let navigate = crate::nav::stored_navigate();
    move || {
        s.timer.get().map(|t| {
            let tid = t.entry.task_id.clone();
            let name = if t.task_name.is_empty() { "Untitled task".to_owned() } else { t.task_name.clone() };
            let entry = t.entry.clone();
            view! {
                <div class="pl-auto-header-timer" data-testid="HeaderTimer" data-pl-layer="header-timer">
                    <span class="pl-auto-header-timer__dot" aria-hidden="true"></span>
                    <span class="pl-auto-header-timer__clock">{move || format_clock(elapsed(&entry, s.now.get()))}</span>
                    <button
                        type="button"
                        class="pl-auto-header-timer__task"
                        title=name.clone()
                        on:click=move |_| navigate.with_value(|n| n(&format!("/my_tasks/task/{tid}"), Default::default()))
                    >
                        {name.clone()}
                    </button>
                    <button type="button" class="pl-auto-header-timer__stop" aria-label="Stop timer" title="Stop timer" on:click=move |_| stop_timer()>
                        <GlyphIcon glyph=Glyph::Stop size=12 />
                    </button>
                </div>
            }
        })
    }
}

/// "1h 30m / 4h" for the list column and the detail.
fn actual_vs_estimate(tracked: i64, estimate: Option<i64>) -> String {
    match estimate {
        Some(e) => format!("{} / {}", format_duration(tracked), format_duration(e * 60)),
        None if tracked > 0 => format_duration(tracked),
        None => String::new(),
    }
}

/// The list's Time column header.
#[component]
pub fn TimeHeaderCell() -> impl IntoView {
    let s = use_automation();
    move || {
        (s.time_column.get()
            && crate::features::onboarding::has_bundle(
                planio_core::models::features::Bundle::Automation,
            ))
        .then(|| {
            view! {
                <div class="pl-cell pl-auto-time-cell pl-auto-time-cell--header" title="Tracked time / estimate">
                    <span class="pl-text pl-text--xs">"Time"</span>
                </div>
            }
        })
    }
}

/// The list's Time column: tracked time against the estimate.
#[component]
pub fn TimeCell(#[prop(into)] task_id: String) -> impl IntoView {
    let s = use_automation();
    let id = StoredValue::new(task_id);
    move || {
        (s.time_column.get()
            && crate::features::onboarding::has_bundle(
                planio_core::models::features::Bundle::Automation,
            ))
        .then(|| {
            let estimate = move || s.totals.with(|m| m.get(&id.get_value()).and_then(|t| t.estimate_minutes));
            let tracked = move || tracked_now(&s, &id.get_value());
            let over = move || estimate().is_some_and(|e| tracked() > e * 60);
            let running = move || {
                s.timer.with(|t| t.as_ref().is_some_and(|t| t.entry.task_id == id.get_value()))
                    || s.totals.with(|m| m.get(&id.get_value()).is_some_and(|t| t.running_count > 0))
            };
            view! {
                <div class="pl-cell pl-auto-time-cell" data-over=move || over().then_some("") data-testid="TimeCell">
                    <Show when=running>
                        <span class="pl-auto-header-timer__dot" title="Timer running"></span>
                    </Show>
                    <span class="pl-truncate">{move || actual_vs_estimate(tracked(), estimate())}</span>
                </div>
            }
        })
    }
}

/// "Show time column" for the list's Customize drawer.
#[component]
pub fn TimeColumnToggle() -> impl IntoView {
    let s = use_automation();
    view! {
        <label class="pl-auto-toggle-row">
            <input
                type="checkbox"
                prop:checked=move || s.time_column.get()
                on:change=move |ev| set_time_column(event_target_checked(&ev))
            />
            <span>"Time (tracked / estimate)"</span>
        </label>
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct TaskTime {
    task_time_entries: Vec<TimeEntry>,
    task_time_totals: Totals,
}

/// The task detail's Time row.
#[component]
pub fn TaskTimeRow(task_id: Signal<String>) -> impl IntoView {
    let s = use_automation();
    let g = expect_context::<GlobalState>();
    let cmd = expect_context::<crate::features::task_detail::data::Cmd>();
    let toasts = use_toasts();
    let entries = RwSignal::new(Vec::<TimeEntry>::new());
    let editing_estimate = RwSignal::new(false);
    let estimate_text = RwSignal::new(String::new());
    let logging = RwSignal::new(false);
    let log_duration = RwSignal::new(String::new());
    let log_date = RwSignal::new(today_str());
    let log_note = RwSignal::new(String::new());
    let show_entries = RwSignal::new(false);

    // Load the entries; re-read when the totals change (any client).
    let totals = Memo::new(move |_| {
        let id = task_id.get();
        s.totals.with(|m| m.get(&id).cloned())
    });
    Effect::new(move |_| {
        let id = task_id.get();
        totals.track();
        if id.is_empty() {
            return;
        }
        spawn_local(async move {
            if let Ok(v) = crate::api::gql::<TaskTime>(q::TASK_TIME, json!({ "t": id })).await
                && task_id.get_untracked() == id
            {
                entries.try_set(v.task_time_entries);
                if s.totals
                    .with_untracked(|m| m.get(&id) != Some(&v.task_time_totals))
                {
                    s.totals.update(|m| {
                        m.insert(id.clone(), v.task_time_totals);
                    });
                }
            }
        });
    });

    let estimate = move || totals.get().and_then(|t| t.estimate_minutes);
    let tracked = move || tracked_now(&s, &task_id.get());
    let running_here = move || {
        s.timer
            .with(|t| t.as_ref().is_some_and(|t| t.entry.task_id == task_id.get()))
    };
    let pct = move || {
        estimate()
            .filter(|e| *e > 0)
            .map(|e| ((tracked() as f64 / (e as f64 * 60.0)) * 100.0).min(100.0))
    };

    let save_estimate = move || {
        let Some(ws) = g.workspace_id() else { return };
        let id = task_id.get_untracked();
        let text = estimate_text.get_untracked();
        let minutes = if text.trim().is_empty() {
            None
        } else {
            match parse_duration_minutes(&text) {
                Some(m) => Some(m),
                None => {
                    toasts.error("Couldn't read the estimate", "Try 2h, 90m or 1h 30m.");
                    return;
                }
            }
        };
        editing_estimate.set(false);
        let prev = s.totals.with_untracked(|m| m.get(&id).cloned());
        s.totals.update(|m| {
            let t = m.entry(id.clone()).or_insert_with(|| Totals {
                task_id: id.clone(),
                ..Default::default()
            });
            t.estimate_minutes = minutes;
        });
        spawn_local(async move {
            let res = mutate::<Totals>(
                q::SET_ESTIMATE,
                "setTaskEstimate",
                json!({ "i": { "taskId": id, "workspaceId": ws, "minutes": minutes, "requestId": request_id() } }),
                "Couldn't save the estimate",
            )
            .await;
            if res.is_none() {
                s.totals.update(|m| match prev {
                    Some(p) => {
                        m.insert(id.clone(), p);
                    }
                    None => {
                        m.remove(&id);
                    }
                });
            }
        });
    };

    let add_entry = move || {
        let Some(ws) = g.workspace_id() else { return };
        let Some(minutes) =
            parse_duration_minutes(&log_duration.get_untracked()).filter(|m| *m > 0)
        else {
            toasts.error("Couldn't read the duration", "Try 45m, 1h 30m or 1:30.");
            return;
        };
        let id = task_id.get_untracked();
        let date = log_date.get_untracked();
        let note = log_note.get_untracked();
        // Optimistic.
        let temp = TimeEntry {
            id: format!("temp-{}", now_secs()),
            task_id: id.clone(),
            teammate_id: g.me_id().unwrap_or_default(),
            entry_date: date.clone(),
            duration_seconds: minutes * 60,
            note: note.clone(),
            ..Default::default()
        };
        let temp_id = temp.id.clone();
        entries.update(|v| v.insert(0, temp));
        s.totals.update(|m| {
            m.entry(id.clone())
                .or_insert_with(|| Totals {
                    task_id: id.clone(),
                    ..Default::default()
                })
                .tracked_seconds += minutes * 60;
        });
        logging.set(false);
        log_duration.set(String::new());
        log_note.set(String::new());
        spawn_local(async move {
            let res = mutate::<TimeEntry>(
                q::LOG_TIME,
                "logTime",
                json!({ "i": { "taskId": id, "workspaceId": ws, "date": date, "minutes": minutes, "note": note, "requestId": request_id() } }),
                "Couldn't log the time",
            )
            .await;
            match res {
                Some(e) => entries.update(|v| {
                    if let Some(x) = v.iter_mut().find(|x| x.id == temp_id) {
                        *x = e;
                    }
                }),
                None => {
                    entries.update(|v| v.retain(|x| x.id != temp_id));
                    s.totals.update(|m| {
                        if let Some(t) = m.get_mut(&id) {
                            t.tracked_seconds -= minutes * 60;
                        }
                    });
                }
            }
        });
    };

    let delete_entry = move |e: TimeEntry| {
        let id = task_id.get_untracked();
        entries.update(|v| v.retain(|x| x.id != e.id));
        s.totals.update(|m| {
            if let Some(t) = m.get_mut(&id) {
                t.tracked_seconds -= e.duration_seconds;
            }
        });
        spawn_local(async move {
            if mutate::<serde_json::Value>(
                q::DELETE_TIME_ENTRY,
                "deleteTimeEntry",
                json!({ "i": { "id": e.id, "requestId": request_id() } }),
                "Couldn't delete the entry",
            )
            .await
            .is_none()
            {
                entries.update(|v| v.push(e.clone()));
                s.totals.update(|m| {
                    if let Some(t) = m.get_mut(&id) {
                        t.tracked_seconds += e.duration_seconds;
                    }
                });
            }
        });
    };

    view! {
        <Row label="Time" class="pl-td-row--top">
            <div class="pl-auto-time" data-testid="TaskTime">
                <div class="pl-auto-time__summary">
                    <span class="pl-auto-time__tracked" data-over=move || pct().is_some_and(|p| p >= 100.0 && estimate().is_some_and(|e| tracked() > e * 60)).then_some("")>
                        {move || format_duration(tracked())}
                    </span>
                    <span class="pl-auto-muted">" of "</span>
                    {move || if editing_estimate.get() {
                        view! {
                            <input
                                class="pl-auto-input pl-auto-input--estimate"
                                placeholder="e.g. 2h"
                                aria-label="Estimate"
                                prop:value=move || estimate_text.get()
                                on:input=move |ev| estimate_text.set(event_target_value(&ev))
                                on:keydown=move |ev| {
                                    if ev.key() == "Enter" { save_estimate(); }
                                    if ev.key() == "Escape" { editing_estimate.set(false); }
                                }
                                on:blur=move |_| { if editing_estimate.get_untracked() { save_estimate(); } }
                                autofocus
                            />
                        }.into_any()
                    } else {
                        view! {
                            <button
                                type="button"
                                class="pl-auto-link"
                                data-testid="EstimateButton"
                                on:click=move |_| {
                                    estimate_text.set(estimate().map(|e| format_duration(e * 60)).unwrap_or_default());
                                    editing_estimate.set(true);
                                }
                            >
                                {move || estimate().map(|e| format!("{} estimated", format_duration(e * 60))).unwrap_or_else(|| "Add estimate".into())}
                            </button>
                        }.into_any()
                    }}
                    <span class="pl-flex-1"></span>
                    {move || if running_here() {
                        view! {
                            <Button size=ButtonSize::Xs palette=Palette::Red on:click=move |_| stop_timer()>
                                <GlyphIcon glyph=Glyph::Stop size=10 />
                                {move || s.timer.with(|t| t.as_ref().map(|t| format_clock(elapsed(&t.entry, s.now.get()))).unwrap_or_default())}
                            </Button>
                        }.into_any()
                    } else {
                        view! {
                            <Button
                                size=ButtonSize::Xs
                                variant=ButtonVariant::Outline
                                on:click=move |_| {
                                    let id = task_id.get_untracked();
                                    let name = cmd.e.tasks.with(&id, |t| t.map(|t| t.name.clone())).unwrap_or_default();
                                    start_timer(id, name);
                                }
                            >
                                <GlyphIcon glyph=Glyph::Play size=10 />
                                "Start timer"
                            </Button>
                        }.into_any()
                    }}
                    <Button size=ButtonSize::Xs variant=ButtonVariant::Ghost on:click=move |_| logging.update(|v| *v = !*v)>
                        "Log time"
                    </Button>
                </div>
                {move || pct().map(|p| view! {
                    <div class="pl-auto-progress" role="progressbar" aria-valuenow=p.round().to_string() aria-valuemin="0" aria-valuemax="100">
                        <div class="pl-auto-progress__bar" style=format!("width:{p:.0}%")></div>
                    </div>
                })}
                <Show when=move || logging.get()>
                    <div class="pl-auto-log">
                        <input class="pl-auto-input" placeholder="1h 30m" aria-label="Duration" prop:value=move || log_duration.get() on:input=move |ev| log_duration.set(event_target_value(&ev))
                            on:keydown=move |ev| if ev.key() == "Enter" { add_entry(); } />
                        <input class="pl-auto-input" type="date" aria-label="Date" prop:value=move || log_date.get() on:input=move |ev| log_date.set(event_target_value(&ev)) />
                        <input class="pl-auto-input pl-flex-1" placeholder="Note (optional)" aria-label="Note" prop:value=move || log_note.get() on:input=move |ev| log_note.set(event_target_value(&ev))
                            on:keydown=move |ev| if ev.key() == "Enter" { add_entry(); } />
                        <Button size=ButtonSize::Xs palette=Palette::Teal on:click=move |_| add_entry()>"Add"</Button>
                    </div>
                </Show>
                <Show when=move || !entries.with(Vec::is_empty)>
                    <button type="button" class="pl-auto-link pl-auto-time__toggle" on:click=move |_| show_entries.update(|v| *v = !*v)>
                        {move || {
                            let n = entries.with(Vec::len);
                            let what = if n == 1 { "entry" } else { "entries" };
                            if show_entries.get() { format!("Hide {n} time {what}") } else { format!("Show {n} time {what}") }
                        }}
                    </button>
                    <Show when=move || show_entries.get()>
                        <div class="pl-auto-entries">
                            <For each=move || entries.get() key=|e| (e.id.clone(), e.duration_seconds, e.running) let:e>
                                {
                                    let mine = g.me_id().is_some_and(|m| m == e.teammate_id);
                                    let e2 = e.clone();
                                    view! {
                                        <div class="pl-auto-entry">
                                            <TeammateAvatar teammate_id=e.teammate_id.clone() size=AvatarSize::Xs />
                                            <span class="pl-auto-entry__date">{e.entry_date.clone()}</span>
                                            <span class="pl-auto-entry__dur">{if e.running { "running".to_owned() } else { format_duration(e.duration_seconds) }}</span>
                                            <span class="pl-auto-entry__note pl-truncate">{e.note.clone()}</span>
                                            <Show when=move || mine && !e2.running>
                                                {
                                                    let e3 = e2.clone();
                                                    view! {
                                                        <button type="button" class="pl-auto-entry__delete" aria-label="Delete entry" on:click=move |_| delete_entry(e3.clone())>"×"</button>
                                                    }
                                                }
                                            </Show>
                                        </div>
                                    }
                                }
                            </For>
                        </div>
                    </Show>
                </Show>
            </div>
        </Row>
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct MyTotals {
    estimate_minutes: i64,
    tracked_seconds: i64,
    week_seconds: i64,
}

/// My Tasks: estimates and time of the viewer's open tasks, and this week.
#[component]
pub fn MyTimeTotalsBar() -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let s = use_automation();
    let totals = RwSignal::new(None::<MyTotals>);
    Effect::new(move |_| {
        let Some(ws) = g.workspace_id() else { return };
        s.totals.track();
        s.timer.track();
        spawn_local(async move {
            if let Ok(t) =
                fetch::<MyTotals>(q::MY_TIME_TOTALS, "myTimeTotals", json!({ "w": ws })).await
            {
                totals.try_set(Some(t));
            }
        });
    });
    move || {
        totals.get().filter(|t| t.estimate_minutes > 0 || t.tracked_seconds > 0 || t.week_seconds > 0).map(|t| {
            view! {
                <div class="pl-auto-my-totals" data-testid="MyTimeTotals" title="Your open tasks">
                    <GlyphIcon glyph=Glyph::Clock size=12 />
                    <span>{format!("{} tracked", format_duration(t.tracked_seconds))}</span>
                    <span class="pl-auto-muted">"·"</span>
                    <span>{format!("{} estimated", format_duration(t.estimate_minutes * 60))}</span>
                    <span class="pl-auto-muted">"·"</span>
                    <span>{format!("{} this week", format_duration(t.week_seconds))}</span>
                </div>
            }
        })
    }
}
