//! `/workload` (+ `/workload/task/:taskId`): each person's assigned tasks
//! per day (or week) from start / due dates, against a weekly capacity.
//! Overloaded days and weeks are highlighted; dragging a task to another
//! person or day reassigns / reschedules it. Filters: project
//! (`?project=<id>`, also from a project's "Customize → Workload") and
//! person. Live: re-read on task changes and capacity changes.

use std::collections::HashMap;

use chrono::{Datelike, Duration, NaiveDate};
use leptos::{prelude::*, task::spawn_local};
use leptos_meta::Title;
use leptos_router::{components::Outlet, hooks::use_query_map};
use serde::Deserialize;
use serde_json::json;

use super::{fetch, graphql as q, mutate};
use crate::{
    components::{
        layout::MainHeader,
        ui::{
            AvatarSize, Button, ButtonSize, ButtonVariant, Heading, HeadingSize, Icon, IconButton,
            IconName, Palette, Placement, Popover, PopoverTrigger, dates::date_prefs,
        },
    },
    features::{task_detail::time as dtime, teammate::TeammateAvatar},
    realtime::{request_id, use_subscription},
    state::global::GlobalState,
};

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Person {
    teammate_id: String,
    name: String,
    unit: String,
    per_week: f64,
    unscheduled: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct WTask {
    task_id: String,
    name: String,
    assignee_id: String,
    start: Option<String>,
    due: String,
    estimate_minutes: Option<i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Day {
    teammate_id: String,
    date: String,
    tasks: i64,
    minutes: f64,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Week {
    teammate_id: String,
    week_start: String,
    tasks: i64,
    minutes: f64,
    overloaded: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Workload {
    people: Vec<Person>,
    tasks: Vec<WTask>,
    days: Vec<Day>,
    weeks: Vec<Week>,
}

fn day(d: NaiveDate) -> String {
    d.format("%Y-%m-%d").to_string()
}

fn parse(s: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(s, "%Y-%m-%d").ok()
}

fn monday(d: NaiveDate) -> NaiveDate {
    d - Duration::days(d.weekday().num_days_from_monday() as i64)
}

/// A load against a capacity: "3 / 10" tasks or "6h / 40h".
fn load_label(unit: &str, tasks: i64, minutes: f64, cap: f64) -> String {
    if unit == "HOURS" {
        format!("{:.1}h / {}h", minutes / 60.0, trim(cap))
    } else {
        format!("{tasks} / {}", trim(cap))
    }
}

fn trim(x: f64) -> String {
    if (x - x.round()).abs() < 1e-9 {
        format!("{}", x.round() as i64)
    } else {
        format!("{x:.1}")
    }
}

/// How full a day is (0..=1+), against a fifth of the weekly capacity.
fn day_ratio(unit: &str, per_week: f64, tasks: i64, minutes: f64) -> f64 {
    let cap = (per_week / 5.0).max(0.0001);
    if unit == "HOURS" {
        minutes / 60.0 / cap
    } else {
        tasks as f64 / cap
    }
}

#[component]
pub fn WorkloadPage() -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let query = use_query_map();
    let navigate = crate::nav::stored_navigate();
    let start = RwSignal::new(monday(dtime::today()));
    let weeks_shown = 2i64;
    let by_week = RwSignal::new(false);
    let project = RwSignal::new(
        query
            .with_untracked(|q| q.get("project"))
            .unwrap_or_default(),
    );
    let person = RwSignal::new(String::new());
    let data = RwSignal::new(None::<Workload>);
    let version = RwSignal::new(0u32);
    let dragging = RwSignal::new(None::<String>);
    let drop_target = RwSignal::new(None::<(String, String)>);

    // `?project=` changes (navigation from a project's menu).
    Effect::new(move |_| {
        if let Some(p) = query.with(|q| q.get("project")) {
            project.set(p);
        }
    });
    let range = move || {
        let s = start.get();
        (s, s + Duration::days(weeks_shown * 7 - 1))
    };
    Effect::new(move |_| {
        let Some(ws) = g.workspace_id() else { return };
        version.track();
        let (from, to) = range();
        let p = project.get();
        let t = person.get();
        spawn_local(async move {
            let vars = json!({
                "w": ws, "from": day(from), "to": day(to),
                "p": if p.is_empty() { vec![] } else { vec![p] },
                "t": if t.is_empty() { vec![] } else { vec![t] },
            });
            match fetch::<Workload>(q::WORKLOAD, "workload", vars).await {
                Ok(w) => {
                    data.try_set(Some(w));
                }
                Err(e) => leptos::logging::warn!("workload: {e}"),
            }
        });
    });
    // Live: any task or capacity change re-reads the grid (coalesced).
    let pending = StoredValue::new(false);
    let refresh = move || {
        if pending.get_value() {
            return;
        }
        pending.set_value(true);
        set_timeout(
            move || {
                pending.set_value(false);
                version.try_update(|v| *v += 1);
            },
            std::time::Duration::from_millis(400),
        );
    };
    let vars = move || {
        g.workspace_id()
            .map(|id| json!({ "workspaceId": id, "requestId": request_id() }))
    };
    use_subscription::<serde_json::Value, _, _>(q::WORKLOAD_TASK_UPDATED, vars, move |_| refresh());
    use_subscription::<serde_json::Value, _, _>(q::CAPACITY_CHANGED, vars, move |_| refresh());

    let days = Memo::new(move |_| {
        let (from, to) = range();
        let mut v = Vec::new();
        let mut d = from;
        while d <= to {
            v.push(d);
            d += Duration::days(1);
        }
        v
    });
    let day_map = Memo::new(move |_| {
        data.with(|w| {
            w.as_ref()
                .map(|w| {
                    w.days
                        .iter()
                        .map(|d| {
                            (
                                (d.teammate_id.clone(), d.date.clone()),
                                (d.tasks, d.minutes),
                            )
                        })
                        .collect::<HashMap<_, _>>()
                })
                .unwrap_or_default()
        })
    });

    // Drop a task on a person / day: optimistic move, then the mutation.
    let drop_on = move |task_id: String, to_person: String, to_day: Option<String>| {
        let Some(ws) = g.workspace_id() else { return };
        let prev = data.get_untracked();
        let Some(t) = prev
            .as_ref()
            .and_then(|w| w.tasks.iter().find(|t| t.task_id == task_id).cloned())
        else {
            return;
        };
        let reassign = t.assignee_id != to_person;
        let new_due = to_day.clone().filter(|d| *d != t.due);
        if !reassign && new_due.is_none() {
            return;
        }
        data.update(|w| {
            if let Some(w) = w
                && let Some(x) = w.tasks.iter_mut().find(|x| x.task_id == task_id)
            {
                if let (Some(nd), Some(old)) = (new_due.as_deref().and_then(parse), parse(&x.due)) {
                    let delta = nd - old;
                    x.start = x.start.as_deref().and_then(parse).map(|s| day(s + delta));
                    x.due = day(nd);
                }
                x.assignee_id = to_person.clone();
            }
        });
        spawn_local(async move {
            let ok = mutate::<serde_json::Value>(
                q::RESCHEDULE,
                "rescheduleWorkloadTask",
                json!({ "i": {
                    "taskId": task_id, "workspaceId": ws, "dueDate": new_due,
                    "assigneeId": reassign.then_some(to_person), "requestId": request_id(),
                } }),
                "Couldn't move the task",
            )
            .await
            .is_some();
            if !ok {
                data.try_set(prev);
            }
            version.try_update(|v| *v += 1);
        });
    };

    let projects = move || {
        let mut v: Vec<(String, String)> = g
            .projects
            .all()
            .into_iter()
            .filter(|p| p.archived_at.is_none())
            .map(|p| (p.id, p.name))
            .collect();
        v.sort_by_key(|a| a.1.to_lowercase());
        v
    };
    let people_opts = move || {
        let mut v: Vec<(String, String)> = g
            .teammates
            .all()
            .into_iter()
            .map(|t| (t.id, t.name))
            .collect();
        v.sort_by_key(|a| a.1.to_lowercase());
        v
    };
    let range_label = move || {
        let (from, to) = range();
        let p = date_prefs();
        format!("{} – {}", p.short_date(from), p.short_date(to))
    };

    view! {
        <Title text="Workload | Planio" />
        <div class="pl-page pl-page--fill" data-testid="Workload">
            <MainHeader>
                <div class="pl-page-header__col" style="margin-top:var(--spacing-3)">
                    <Heading level=2 size=HeadingSize::Lg>"Workload"</Heading>
                </div>
            </MainHeader>
            <div class="pl-auto-workload">
                <div class="pl-auto-workload__bar">
                    <IconButton label="Previous week" size=ButtonSize::Sm variant=ButtonVariant::Outline on:click=move |_| start.update(|s| *s -= Duration::days(7))><Icon icon=IconName::ChevronLeft /></IconButton>
                    <Button size=ButtonSize::Xs variant=ButtonVariant::Outline on:click=move |_| start.set(monday(dtime::today()))>"Today"</Button>
                    <IconButton label="Next week" size=ButtonSize::Sm variant=ButtonVariant::Outline on:click=move |_| start.update(|s| *s += Duration::days(7))><Icon icon=IconName::ChevronRight /></IconButton>
                    <span class="pl-auto-workload__range">{range_label}</span>
                    <span class="pl-flex-1"></span>
                    <select class="pl-auto-select" aria-label="Project" prop:value=move || project.get() on:change=move |ev| project.set(event_target_value(&ev))>
                        <option value="">"All projects"</option>
                        {move || projects().into_iter().map(|(id, n)| view! { <option value=id.clone()>{n}</option> }).collect_view()}
                    </select>
                    <select class="pl-auto-select" aria-label="Person" prop:value=move || person.get() on:change=move |ev| person.set(event_target_value(&ev))>
                        <option value="">"Everyone"</option>
                        {move || people_opts().into_iter().map(|(id, n)| view! { <option value=id.clone()>{n}</option> }).collect_view()}
                    </select>
                    <div class="pl-auto-seg" role="group" aria-label="Scale">
                        <button type="button" aria-pressed=move || (!by_week.get()).to_string() on:click=move |_| by_week.set(false)>"Days"</button>
                        <button type="button" aria-pressed=move || by_week.get().to_string() on:click=move |_| by_week.set(true)>"Weeks"</button>
                    </div>
                </div>
                <div class="pl-auto-workload__scroll">
                    <div
                        class="pl-auto-grid"
                        style=move || {
                            let cols = if by_week.get() { weeks_shown as usize } else { days.with(Vec::len) };
                            format!("grid-template-columns: 14rem repeat({cols}, minmax(6.5rem, 1fr))")
                        }
                    >
                        // Header row.
                        <div class="pl-auto-grid__corner">"Person"</div>
                        {move || if by_week.get() {
                            (0..weeks_shown).map(|i| {
                                let m = start.get() + Duration::days(i * 7);
                                view! { <div class="pl-auto-grid__head">{format!("Week of {}", date_prefs().short_date(m))}</div> }
                            }).collect_view().into_any()
                        } else {
                            days.get().into_iter().map(|d| {
                                let weekend = d.weekday().num_days_from_monday() >= 5;
                                let today = d == dtime::today();
                                view! {
                                    <div class="pl-auto-grid__head" data-weekend=weekend.then_some("") data-today=today.then_some("")>
                                        <span class="pl-auto-grid__dow">{planio_core::models::automation::WEEKDAY_SHORT[d.weekday().num_days_from_monday() as usize]}</span>
                                        <span>{d.day().to_string()}</span>
                                    </div>
                                }
                            }).collect_view().into_any()
                        }}
                        // One row per person.
                        {move || data.get().map(|w| w.people.clone()).unwrap_or_default().into_iter().map(|p| {
                            let pid = p.teammate_id.clone();
                            let person_tasks = {
                                let pid = pid.clone();
                                move || data.with(|w| w.as_ref().map(|w| w.tasks.iter().filter(|t| t.assignee_id == pid).cloned().collect::<Vec<_>>()).unwrap_or_default())
                            };
                            let week_over = {
                                let pid = pid.clone();
                                move || data.with(|w| w.as_ref().is_some_and(|w| w.weeks.iter().any(|x| x.teammate_id == pid && x.overloaded)))
                            };
                            let p2 = p.clone();
                            view! {
                                <div class="pl-auto-grid__person" data-over=move || week_over().then_some("")>
                                    <TeammateAvatar teammate_id=pid.clone() size=AvatarSize::Sm />
                                    <div class="pl-auto-grid__who">
                                        <span class="pl-truncate">{p.name.clone()}</span>
                                        <CapacityEditor person=p2 on_saved=Callback::new(move |_| version.update(|v| *v += 1)) />
                                    </div>
                                </div>
                                {move || if by_week.get() {
                                    let pid = pid.clone();
                                    let p = p.clone();
                                    (0..weeks_shown).map(move |i| {
                                        let m = day(start.get() + Duration::days(i * 7));
                                        let wk = data.with(|w| w.as_ref().and_then(|w| w.weeks.iter().find(|x| x.teammate_id == pid && x.week_start == m).cloned())).unwrap_or_default();
                                        let ratio = if p.unit == "HOURS" { wk.minutes / 60.0 / p.per_week.max(0.0001) } else { wk.tasks as f64 / p.per_week.max(0.0001) };
                                        view! {
                                            <div class="pl-auto-cell pl-auto-cell--week" data-over=wk.overloaded.then_some("")>
                                                <div class="pl-auto-meter"><div class="pl-auto-meter__fill" style=format!("width:{:.0}%", (ratio * 100.0).min(100.0))></div></div>
                                                <span class="pl-auto-cell__load">{load_label(&p.unit, wk.tasks, wk.minutes, p.per_week)}</span>
                                            </div>
                                        }
                                    }).collect_view().into_any()
                                } else {
                                    let pid = pid.clone();
                                    let p = p.clone();
                                    let tasks_now = person_tasks();
                                    days.get().into_iter().map(move |d| {
                                        let ds = day(d);
                                        let (n, mins) = day_map.with(|m| m.get(&(pid.clone(), ds.clone())).copied()).unwrap_or((0, 0.0));
                                        let ratio = day_ratio(&p.unit, p.per_week, n, mins);
                                        let over = ratio > 1.0 + 1e-9;
                                        let weekend = d.weekday().num_days_from_monday() >= 5;
                                        let due_here: Vec<WTask> = tasks_now.iter().filter(|t| t.due == ds).cloned().collect();
                                        let spanning = n as usize > due_here.len();
                                        let (pid2, ds2, pid3, ds3) = (pid.clone(), ds.clone(), pid.clone(), ds.clone());
                                        let is_target = move || drop_target.get().is_some_and(|(a, b)| a == pid3 && b == ds3);
                                        view! {
                                            <div
                                                class="pl-auto-cell"
                                                data-over=over.then_some("")
                                                data-weekend=weekend.then_some("")
                                                data-drop=move || is_target().then_some("")
                                                data-testid="WorkloadCell"
                                                data-person=pid.clone()
                                                data-day=ds.clone()
                                                on:dragover=move |ev| {
                                                    ev.prevent_default();
                                                    drop_target.set(Some((pid2.clone(), ds2.clone())));
                                                }
                                                on:dragleave=move |_| drop_target.set(None)
                                                on:drop={
                                                    let (pid, ds) = (pid.clone(), ds.clone());
                                                    move |ev: leptos::ev::DragEvent| {
                                                        ev.prevent_default();
                                                        drop_target.set(None);
                                                        let id = ev.data_transfer().and_then(|dt| dt.get_data("text/plain").ok()).filter(|s| !s.is_empty()).or_else(|| dragging.get_untracked());
                                                        dragging.set(None);
                                                        if let Some(id) = id {
                                                            drop_on(id, pid.clone(), Some(ds.clone()));
                                                        }
                                                    }
                                                }
                                            >
                                                {(n > 0).then(|| view! {
                                                    <div class="pl-auto-meter" title=load_label(&p.unit, n, mins, p.per_week / 5.0)>
                                                        <div class="pl-auto-meter__fill" style=format!("width:{:.0}%", (ratio * 100.0).min(100.0))></div>
                                                    </div>
                                                })}
                                                {due_here.into_iter().map(|t| {
                                                    let tid = t.task_id.clone();
                                                    let tid2 = t.task_id.clone();
                                                    let multi = t.start.as_deref().is_some_and(|s| s != t.due);
                                                    let title = match (&t.start, t.estimate_minutes) {
                                                        (Some(s), Some(e)) if multi => format!("{} · {s} → {} · {}", t.name, t.due, planio_core::models::automation::format_duration(e * 60)),
                                                        (Some(s), None) if multi => format!("{} · {s} → {}", t.name, t.due),
                                                        (_, Some(e)) => format!("{} · {}", t.name, planio_core::models::automation::format_duration(e * 60)),
                                                        _ => t.name.clone(),
                                                    };
                                                    view! {
                                                        <div
                                                            class="pl-auto-chip"
                                                            draggable="true"
                                                            title=title
                                                            data-testid="WorkloadTask"
                                                            data-task=tid.clone()
                                                            data-dragging=move || (dragging.get().as_deref() == Some(tid2.as_str())).then_some("")
                                                            on:dragstart={
                                                                let tid = tid.clone();
                                                                move |ev: leptos::ev::DragEvent| {
                                                                    if let Some(dt) = ev.data_transfer() {
                                                                        let _ = dt.set_data("text/plain", &tid);
                                                                        dt.set_effect_allowed("move");
                                                                    }
                                                                    dragging.set(Some(tid.clone()));
                                                                }
                                                            }
                                                            on:dragend=move |_| { dragging.set(None); drop_target.set(None); }
                                                            on:click={
                                                                let tid = tid.clone();
                                                                move |_| navigate.with_value(|n| n(&format!("/workload/task/{tid}"), Default::default()))
                                                            }
                                                        >
                                                            {multi.then(|| view! { <span class="pl-auto-chip__span" aria-hidden="true">"↤"</span> })}
                                                            <span class="pl-truncate">{if t.name.is_empty() { "Untitled task".to_owned() } else { t.name.clone() }}</span>
                                                        </div>
                                                    }
                                                }).collect_view()}
                                                {spanning.then(|| view! { <span class="pl-auto-cell__more">{format!("+{} ongoing", n as usize - due_here_len(&tasks_now, &ds))}</span> })}
                                            </div>
                                        }
                                    }).collect_view().into_any()
                                }}
                            }
                        }).collect_view()}
                    </div>
                    <Show when=move || data.with(|w| w.as_ref().is_some_and(|w| w.people.is_empty()))>
                        <p class="pl-auto-hint">"Nobody to show."</p>
                    </Show>
                    <div class="pl-auto-workload__foot">
                        {move || {
                            let n: i64 = data.with(|w| w.as_ref().map(|w| w.people.iter().map(|p| p.unscheduled).sum()).unwrap_or(0));
                            (n > 0).then(|| format!("{n} assigned tasks have no due date and aren't on the grid."))
                        }}
                        <span class="pl-auto-hint">"Drag a task to another person or day to reassign or reschedule it. Capacity: click the numbers under a name."</span>
                    </div>
                </div>
            </div>
            <Outlet />
        </div>
    }
}

fn due_here_len(tasks: &[WTask], ds: &str) -> usize {
    tasks.iter().filter(|t| t.due == ds).count()
}

/// The capacity under a person's name (click to edit).
#[component]
fn CapacityEditor(person: Person, on_saved: Callback<()>) -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let open = RwSignal::new(false);
    let unit = RwSignal::new(person.unit.clone());
    let per_week = RwSignal::new(trim(person.per_week));
    let shown = RwSignal::new((person.unit.clone(), person.per_week));
    let id = StoredValue::new(person.teammate_id.clone());
    let save = move || {
        let Some(ws) = g.workspace_id() else { return };
        let Ok(n) = per_week.get_untracked().trim().parse::<f64>() else {
            return;
        };
        let prev = shown.get_untracked();
        shown.set((unit.get_untracked(), n));
        open.set(false);
        spawn_local(async move {
            if mutate::<serde_json::Value>(
                q::SET_CAPACITY,
                "setWorkloadCapacity",
                json!({ "i": { "workspaceId": ws, "teammateId": id.get_value(), "unit": unit.get_untracked(), "perWeek": n, "requestId": request_id() } }),
                "Couldn't save the capacity",
            )
            .await
            .is_none()
            {
                shown.set(prev);
            } else {
                on_saved.run(());
            }
        });
    };
    view! {
        <Popover placement=Placement::BottomStart open=open auto_width=true>
            <PopoverTrigger slot>
                <span class="pl-auto-capacity" role="button" title="Weekly capacity">
                    {move || {
                        let (u, n) = shown.get();
                        if u == "HOURS" { format!("{}h / week", trim(n)) } else { format!("{} tasks / week", trim(n)) }
                    }}
                </span>
            </PopoverTrigger>
            <div class="pl-auto-capacity-form">
                <div class="pl-auto-repeat__title">"Weekly capacity"</div>
                <div class="pl-auto-repeat__line">
                    <input class="pl-auto-input pl-auto-input--num" type="number" min="0" max="1000" step="0.5" aria-label="Capacity"
                        prop:value=move || per_week.get() on:input=move |ev| per_week.set(event_target_value(&ev))
                        on:keydown=move |ev| if ev.key() == "Enter" { save(); } />
                    <select class="pl-auto-select" aria-label="Unit" prop:value=move || unit.get() on:change=move |ev| unit.set(event_target_value(&ev))>
                        <option value="TASKS">"tasks"</option>
                        <option value="HOURS">"hours (from estimates)"</option>
                    </select>
                </div>
                <div class="pl-auto-repeat__footer">
                    <Button size=ButtonSize::Sm palette=Palette::Teal on:click=move |_| save()>"Save"</Button>
                </div>
            </div>
        </Popover>
    }
}
