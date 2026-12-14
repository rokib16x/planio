//! The workspace page's Calendar tab: a month grid of every task with a due
//! date the viewer can see in the workspace (the project calendar view is
//! bound to one list's context, so this is its own grid). Tasks open in the
//! drawer at `/workspaces/:id/calendar/task/:taskId`; the grid refreshes live
//! when tasks change.

use std::time::Duration;

use chrono::{Datelike, Duration as Days, NaiveDate};
use leptos::{
    leptos_dom::helpers::{TimeoutHandle, set_timeout_with_handle},
    prelude::*,
    task::spawn_local,
};
use leptos_router::hooks::use_location;
use serde::Deserialize;
use serde_json::json;

use super::{
    common::{TaskWithEdges, fetch, seed_tasks, start_of_day_api},
    graphql as q,
};
use crate::{
    components::ui::{
        Button, ButtonSize, ButtonVariant, Icon, IconButton, IconName, IconSize, Spinner,
        dates::{parse_local, today_local, tz_offset},
        token,
    },
    realtime::{request_id, use_subscription},
    state::{entities::EntityState, global::GlobalState},
};

const WEEKDAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
/// Chips shown per day before "+N more".
const PER_DAY: usize = 4;

fn first_of_month(d: NaiveDate) -> NaiveDate {
    NaiveDate::from_ymd_opt(d.year(), d.month(), 1).unwrap_or(d)
}

fn add_months(d: NaiveDate, n: i32) -> NaiveDate {
    let m = d.year() * 12 + d.month0() as i32 + n;
    NaiveDate::from_ymd_opt(m.div_euclid(12), m.rem_euclid(12) as u32 + 1, 1).unwrap_or(d)
}

/// The Sundays-first weeks covering the month of `month`.
pub fn month_grid(month: NaiveDate) -> Vec<[NaiveDate; 7]> {
    let first = first_of_month(month);
    let start = first - Days::days(first.weekday().num_days_from_sunday() as i64);
    let next = add_months(first, 1);
    let mut weeks = Vec::new();
    let mut d = start;
    while d < next {
        let mut w = [d; 7];
        for (i, slot) in w.iter_mut().enumerate() {
            *slot = d + Days::days(i as i64);
        }
        weeks.push(w);
        d += Days::days(7);
    }
    weeks
}

#[component]
pub fn WorkspaceCalendar() -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let e = expect_context::<EntityState>();
    let navigate = crate::nav::stored_navigate();
    let location = use_location();
    let tz = tz_offset();
    let today = today_local(tz);
    let month = RwSignal::new(first_of_month(today));
    let task_ids = RwSignal::new(Vec::<String>::new());
    let loading = RwSignal::new(true);
    let expanded = RwSignal::new(None::<NaiveDate>);
    let seq = StoredValue::new(0u64);
    let load = move || {
        let Some(ws) = untrack(|| g.workspace_id()) else {
            return;
        };
        let weeks = month_grid(month.get_untracked());
        let (Some(first), Some(last)) = (weeks.first().map(|w| w[0]), weeks.last().map(|w| w[6]))
        else {
            return;
        };
        seq.update_value(|s| *s += 1);
        let mine = seq.get_value();
        loading.set(true);
        spawn_local(async move {
            let r = fetch::<Vec<TaskWithEdges>>(
                q::CALENDAR_TASKS,
                "workspaceCalendarTasks",
                json!({ "workspaceId": ws, "from": start_of_day_api(first), "to": start_of_day_api(last + Days::days(1)) }),
            )
            .await;
            if seq.get_value() != mine {
                return;
            }
            loading.set(false);
            match r {
                Ok(tasks) => task_ids.set(seed_tasks(e, tasks)),
                Err(err) => {
                    crate::components::ui::use_toasts().error("Couldn't load the calendar", err);
                }
            }
        });
    };
    Effect::new(move |_| {
        month.track();
        g.workspace_id();
        load();
    });
    // Live: refetch (debounced) when tasks change anywhere in the workspace.
    let timer = StoredValue::new(None::<TimeoutHandle>);
    let schedule = move || {
        if let Some(h) = timer.get_value() {
            h.clear();
        }
        if let Ok(h) = set_timeout_with_handle(load, Duration::from_millis(400)) {
            timer.set_value(Some(h));
        }
    };
    #[derive(Deserialize)]
    struct Any {}
    let vars = move || {
        g.workspace_id()
            .map(|id| json!({ "workspaceId": id, "requestId": request_id() }))
    };
    for doc in [
        q::TASK_UPDATED_IDS,
        q::TASK_DELETED_IDS,
        q::TASK_UNDELETED_IDS,
        q::PROJECT_TASK_CREATED_IDS,
    ] {
        use_subscription::<Any, _, _>(doc, vars, move |_| schedule());
    }
    // Tasks by local due day (reactive on the shared store, so edits in the drawer show at once).
    let by_day = Memo::new(move |_| {
        let mut out: std::collections::BTreeMap<NaiveDate, Vec<(String, String, bool, String)>> =
            Default::default();
        for id in task_ids.get() {
            let Some(t) = e.tasks.get(&id) else { continue };
            let Some(day) = parse_local(&t.due_date, tz).map(|d| d.date_naive()) else {
                continue;
            };
            let project = e
                .project_tasks
                .all()
                .into_iter()
                .find(|pt| pt.task_id == id)
                .map(|pt| pt.project_id)
                .unwrap_or_default();
            out.entry(day)
                .or_default()
                .push((id, t.name.clone(), t.completed, project));
        }
        out
    });
    let open_task = move |id: String| {
        let ws = g.workspace_id().unwrap_or_default();
        navigate.with_value(|n| {
            n(
                &format!("/workspaces/{ws}/calendar/task/{id}"),
                Default::default(),
            )
        });
    };
    view! {
        <div class="pl-collab-calendar" data-testid="WorkspaceCalendar">
            <div class="pl-collab-calendar__bar">
                <Button size=ButtonSize::Sm variant=ButtonVariant::Outline on:click=move |_| month.set(first_of_month(today))>"Today"</Button>
                <IconButton label="Previous month" variant=ButtonVariant::Ghost size=ButtonSize::Sm on:click=move |_| month.update(|m| *m = add_months(*m, -1))>
                    <Icon icon=IconName::ChevronLeft />
                </IconButton>
                <IconButton label="Next month" variant=ButtonVariant::Ghost size=ButtonSize::Sm on:click=move |_| month.update(|m| *m = add_months(*m, 1))>
                    <Icon icon=IconName::ChevronRight />
                </IconButton>
                <h3 class="pl-collab-calendar__month">{move || month.get().format("%B %Y").to_string()}</h3>
                <Show when=move || loading.get()>
                    <Spinner />
                </Show>
                <span class="pl-text pl-text--xs pl-collab-muted pl-ml-auto">"Tasks with a due date in this workspace's projects and your My Tasks"</span>
            </div>
            <div class="pl-collab-calendar__grid" role="grid" aria-label="Calendar">
                {WEEKDAYS.into_iter().map(|d| view! { <div class="pl-collab-calendar__weekday" role="columnheader">{d}</div> }).collect_view()}
                {move || {
                    let m = month.get();
                    month_grid(m)
                        .into_iter()
                        .flatten()
                        .map(|day| {
                            let in_month = day.month() == m.month();
                            let items = move || by_day.with(|b| b.get(&day).cloned().unwrap_or_default());
                            let selected_task = move || location.pathname.get();
                            view! {
                                <div
                                    class="pl-collab-calendar__day"
                                    role="gridcell"
                                    data-outside=(!in_month).then_some("")
                                    data-today=(day == today).then_some("")
                                    data-date=day.format("%Y-%m-%d").to_string()
                                >
                                    <span class="pl-collab-calendar__date">{day.day()}</span>
                                    {move || {
                                        let all = items();
                                        let open = expanded.get() == Some(day);
                                        let n = all.len();
                                        let shown: Vec<_> = if open { all } else { all.into_iter().take(PER_DAY).collect() };
                                        let path = selected_task();
                                        view! {
                                            {shown
                                                .into_iter()
                                                .map(|(id, name, done, project)| {
                                                    let color = if project.is_empty() { token("gray.400") } else { token(&g.project_color(&project)) };
                                                    let sel = path.ends_with(&format!("/task/{id}"));
                                                    let tid = id.clone();
                                                    let label = name.clone();
                                                    view! {
                                                        <button
                                                            type="button"
                                                            class="pl-collab-calendar__chip"
                                                            data-completed=done.then_some("")
                                                            data-selected=sel.then_some("")
                                                            style=format!("--chip-color:{color}")
                                                            title=name.clone()
                                                            on:click=move |_| open_task(tid.clone())
                                                        >
                                                            {done.then(|| view! { <Icon icon=IconName::Check size=IconSize::Xs /> })}
                                                            <span class="pl-truncate">{label}</span>
                                                        </button>
                                                    }
                                                })
                                                .collect_view()}
                                            {(n > PER_DAY && !open).then(|| view! {
                                                <button type="button" class="pl-collab-calendar__more" on:click=move |_| expanded.set(Some(day))>
                                                    {format!("+{} more", n - PER_DAY)}
                                                </button>
                                            })}
                                        }
                                    }}
                                </div>
                            }
                        })
                        .collect_view()
                }}
            </div>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_covers_month() {
        let nov = NaiveDate::from_ymd_opt(2026, 11, 15).unwrap();
        let g = month_grid(nov);
        assert_eq!(g[0][0], NaiveDate::from_ymd_opt(2026, 11, 1).unwrap()); // a Sunday
        assert!(
            g.last()
                .unwrap()
                .contains(&NaiveDate::from_ymd_opt(2026, 11, 30).unwrap())
        );
        assert_eq!(
            add_months(nov, 2),
            NaiveDate::from_ymd_opt(2027, 1, 1).unwrap()
        );
        assert_eq!(
            add_months(nov, -11),
            NaiveDate::from_ymd_opt(2025, 12, 1).unwrap()
        );
    }
}
