//! The project Timeline tab: a Gantt chart of the project's tasks by section.
//!
//! - Rows: sections (collapsible) and their tasks; a bar runs from the start
//!   date to the due date (a task with only a due date is one day long),
//!   milestones are diamonds, tasks without dates only show in the label column.
//! - Drag a bar to move it, drag an edge to resize it (snapped to days); the
//!   change is applied at once and sent with `setTaskDates` (rolled back with a
//!   toast on error). Focused bars move with ←/→ and resize with Shift+←/→.
//! - Drag on an empty part of a row to draw a new task (or to give an undated
//!   task its dates); drag from a bar's connector dot onto another bar to make
//!   that task depend on it; click an arrow to remove the dependency.
//! - Day / Week / Month zoom, a today line and a "Today" button.
//! - Read-only for archived projects; refreshes on `projectChanged`.

use std::collections::{HashMap, HashSet};

use chrono::{Datelike, Duration, NaiveDate};
use leptos::{prelude::*, task::spawn_local};
use leptos_router::hooks::use_navigate;
use serde_json::json;

use super::{
    api::{
        Dependency, TimelineData, TimelineTask, date_to_server, load_timeline, mutate,
        set_task_dates, status_label,
    },
    graphql as q,
    live::use_project_changed,
};
use crate::{
    api::handle_error,
    components::ui::{AvatarSize, Icon, IconName, IconSize, use_toasts},
    features::{task::dates, teammate::TeammateAvatar},
    realtime::request_id,
    state::global::GlobalState,
};

/// Width of the sticky label column (px).
const LABEL_W: f64 = 260.0;
const SECTION_H: f64 = 36.0;
const TASK_H: f64 = 34.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Zoom {
    Day,
    Week,
    Month,
}

impl Zoom {
    fn px(self) -> f64 {
        match self {
            Zoom::Day => 40.0,
            Zoom::Week => 16.0,
            Zoom::Month => 5.0,
        }
    }
    fn label(self) -> &'static str {
        match self {
            Zoom::Day => "Days",
            Zoom::Week => "Weeks",
            Zoom::Month => "Months",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode {
    Move,
    Start,
    End,
}

/// A bar being moved or resized.
#[derive(Clone, PartialEq, Debug)]
struct Drag {
    task_id: String,
    mode: Mode,
    x0: f64,
    delta: i64,
    moved: bool,
}

/// A range being drawn on a row (a new task, or dates for an undated task).
#[derive(Clone, PartialEq, Debug)]
struct Draw {
    section_id: String,
    /// The undated task whose row it is drawn on.
    task_id: Option<String>,
    y: f64,
    x0: f64,
    a: i64,
    b: i64,
    /// Pointer still down.
    active: bool,
    moved: bool,
}

/// A dependency being drawn from a bar's connector.
#[derive(Clone, PartialEq, Debug)]
struct Link {
    from: String,
    x0: f64,
    y0: f64,
    x: f64,
    y: f64,
}

/// One row of the chart.
#[derive(Clone, PartialEq, Debug)]
enum Row {
    Section {
        id: String,
        name: String,
        count: usize,
        y: f64,
    },
    Task {
        id: String,
        section_id: String,
        y: f64,
    },
}

impl Row {
    fn key(&self) -> String {
        match self {
            Row::Section { id, .. } => format!("s:{id}"),
            Row::Task { id, .. } => format!("t:{id}"),
        }
    }
}

/// The dates a task shows, with a drag in progress applied.
fn shown(t: &TimelineTask, drag: Option<&Drag>) -> (Option<NaiveDate>, Option<NaiveDate>) {
    let (s, d) = (t.start(), t.due());
    let Some(drag) = drag.filter(|d| d.task_id == t.id) else {
        return (s, d);
    };
    let delta = Duration::days(drag.delta);
    match (s, d, drag.mode) {
        (Some(s), Some(d), Mode::Move) => (Some(s + delta), Some(d + delta)),
        (Some(s), Some(d), Mode::Start) => (Some((s + delta).min(d)), Some(d)),
        (Some(s), Some(d), Mode::End) => (Some(s), Some((d + delta).max(s))),
        other => (other.0, other.1),
    }
}

fn day_x(day: NaiveDate, origin: NaiveDate, ppd: f64) -> f64 {
    (day - origin).num_days() as f64 * ppd
}

/// The first and last day of the chart: from a couple of weeks before the
/// earliest date (or today) to a few months after the latest one.
fn chart_range(tasks: &[TimelineTask], today: NaiveDate) -> (NaiveDate, NaiveDate) {
    let mut lo = today - Duration::days(21);
    let mut hi = today + Duration::days(120);
    for t in tasks {
        if let Some(s) = t.start() {
            lo = lo.min(s - Duration::days(14));
        }
        if let Some(d) = t.due() {
            hi = hi.max(d + Duration::days(45));
        }
    }
    let lo = dates::first_of_month(lo);
    let hi = dates::add_months(dates::first_of_month(hi), 1);
    (lo, hi)
}

#[component]
pub fn ProjectTimeline(#[prop(into)] project_id: Signal<String>) -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let toasts = use_toasts();
    let navigate = use_navigate();
    let rid = StoredValue::new(request_id());

    let data = RwSignal::new(TimelineData::default());
    let loaded = RwSignal::new(false);
    let zoom = RwSignal::new(Zoom::Week);
    let collapsed = RwSignal::new(HashSet::<String>::new());
    let drag = RwSignal::new(None::<Drag>);
    let draw = RwSignal::new(None::<Draw>);
    let draft_name = RwSignal::new(String::new());
    let link = RwSignal::new(None::<Link>);
    let hover_task = RwSignal::new(None::<String>);
    let selected_dep = RwSignal::new(None::<String>);
    let scrolled_once = StoredValue::new(false);
    let scroll_ref = NodeRef::<leptos::html::Div>::new();
    let body_ref = NodeRef::<leptos::html::Div>::new();
    let read_only = Signal::derive(move || g.is_archived(&project_id.get()));
    let workspace_id = move || untrack(|| g.workspace_id()).unwrap_or_default();
    // Custom field values for the bar tooltips.
    crate::features::fields::use_project_fields(project_id);

    let reload = move || {
        let pid = project_id.get_untracked();
        if pid.is_empty() {
            return;
        }
        spawn_local(async move {
            match load_timeline(&pid).await {
                Ok(d) => {
                    if project_id.get_untracked() == pid {
                        data.set(d);
                        loaded.set(true);
                    }
                }
                Err(e) => {
                    let e = handle_error(e);
                    leptos::logging::warn!("timeline: {e}");
                    loaded.set(true);
                }
            }
        });
    };
    Effect::new(move |_| {
        project_id.track();
        loaded.set(false);
        scrolled_once.set_value(false);
        reload();
    });
    use_project_changed(project_id, reload);

    let today = dates::today();
    let range = Memo::new(move |_| data.with(|d| chart_range(&d.tasks, today)));
    let ppd = Signal::derive(move || zoom.get().px());
    let origin = Signal::derive(move || range.get().0);
    let total_w = Signal::derive(move || {
        let (lo, hi) = range.get();
        (hi - lo).num_days() as f64 * ppd.get()
    });

    let rows = Memo::new(move |_| {
        let hidden = collapsed.get();
        data.with(|d| {
            let mut out = Vec::new();
            let mut y = 0.0;
            for s in &d.sections {
                let tasks: Vec<&TimelineTask> = d
                    .tasks
                    .iter()
                    .filter(|t| t.project_task_section_id == s.id)
                    .collect();
                out.push(Row::Section {
                    id: s.id.clone(),
                    name: s.name.clone(),
                    count: tasks.len(),
                    y,
                });
                y += SECTION_H;
                if hidden.contains(&s.id) {
                    continue;
                }
                for t in tasks {
                    out.push(Row::Task {
                        id: t.id.clone(),
                        section_id: s.id.clone(),
                        y,
                    });
                    y += TASK_H;
                }
            }
            out
        })
    });
    let total_h = Signal::derive(move || {
        rows.with(|r| {
            r.last()
                .map(|l| match l {
                    Row::Section { y, .. } => y + SECTION_H,
                    Row::Task { y, .. } => y + TASK_H,
                })
                .unwrap_or(0.0)
        })
    });
    // Vertical center of each visible task row.
    let task_y = Memo::new(move |_| {
        rows.with(|r| {
            r.iter()
                .filter_map(|row| match row {
                    Row::Task { id, y, .. } => Some((id.clone(), y + TASK_H / 2.0)),
                    _ => None,
                })
                .collect::<HashMap<String, f64>>()
        })
    });

    let scroll_to_today = move || {
        if let Some(el) = scroll_ref.get_untracked() {
            let x = day_x(today, origin.get_untracked(), ppd.get_untracked());
            let w = el.client_width() as f64 - LABEL_W;
            el.set_scroll_left((x - w / 3.0).max(0.0) as i32);
        }
    };
    // Show today once the data is there, and after a zoom change.
    Effect::new(move |prev: Option<Zoom>| {
        let z = zoom.get();
        if loaded.get() && scroll_ref.get().is_some() {
            if !scrolled_once.get_value() || prev.is_some_and(|p| p != z) {
                request_animation_frame(scroll_to_today);
            }
            scrolled_once.set_value(true);
        }
        z
    });

    // --- writes -----------------------------------------------------------

    let task_of =
        move |id: &str| data.with_untracked(|d| d.tasks.iter().find(|t| t.id == id).cloned());

    // Optimistically set a task's dates, then save them.
    let save_dates =
        move |prev: TimelineTask, start: Option<Option<NaiveDate>>, due: Option<NaiveDate>| {
            let id = prev.id.clone();
            data.update(|d| {
                if let Some(t) = d.tasks.iter_mut().find(|t| t.id == id) {
                    if let Some(s) = start {
                        t.start_date = s.map(date_to_server);
                    }
                    t.due_date = due.map(date_to_server);
                }
            });
            let ws = workspace_id();
            let rid = rid.get_value();
            spawn_local(async move {
                if let Err(e) = set_task_dates(&id, &ws, &rid, start, Some(due)).await {
                    data.update(|d| {
                        if let Some(t) = d.tasks.iter_mut().find(|t| t.id == id) {
                            *t = prev;
                        }
                    });
                    let e = handle_error(e);
                    toasts.error("Couldn't change the dates", e.to_string());
                }
            });
        };

    // Apply a finished drag (or keyboard move) of `mode` by `delta` days.
    let commit_drag = move |task_id: &str, mode: Mode, delta: i64| {
        if delta == 0 {
            return;
        }
        let Some(t) = task_of(task_id) else { return };
        let fake = Drag {
            task_id: t.id.clone(),
            mode,
            x0: 0.0,
            delta,
            moved: true,
        };
        let (s, d) = shown(&t, Some(&fake));
        if t.is_milestone() {
            save_dates(t, None, d);
            return;
        }
        // Keep "due date only" tasks that way when they are only moved.
        let start = if t.start_date.is_some() || mode == Mode::Start {
            Some(s)
        } else {
            None
        };
        save_dates(t, start, d);
    };

    let open_task = {
        let navigate = navigate.clone();
        move |task_id: &str| {
            if task_id.starts_with("tmp-") {
                return;
            }
            navigate(
                &format!("/projects/{}/task/{task_id}", project_id.get_untracked()),
                Default::default(),
            );
        }
    };
    let open_task = StoredValue::new(open_task);

    let create_task = move || {
        let Some(dr) = draw.get_untracked() else {
            return;
        };
        let name = draft_name.get_untracked().trim().to_owned();
        draw.set(None);
        draft_name.set(String::new());
        if name.is_empty() {
            return;
        }
        let o = origin.get_untracked();
        let (a, b) = (dr.a.min(dr.b), dr.a.max(dr.b));
        let (start, due) = (o + Duration::days(a), o + Duration::days(b));
        let temp = format!("tmp-{}", js_now());
        data.update(|d| {
            d.tasks.push(TimelineTask {
                id: temp.clone(),
                project_task_section_id: dr.section_id.clone(),
                name: name.clone(),
                start_date: (start != due).then(|| date_to_server(start)),
                due_date: Some(date_to_server(due)),
                task_kind: "TASK".into(),
                position: f64::MAX,
                ..Default::default()
            })
        });
        let input = json!({
            "projectId": project_id.get_untracked(),
            "projectTaskSectionId": dr.section_id,
            "name": name,
            "startDate": (start != due).then(|| date_to_server(start)),
            "dueDate": date_to_server(due),
            "workspaceId": workspace_id(),
            "requestId": rid.get_value(),
        });
        spawn_local(async move {
            match mutate::<TimelineTask>(q::CREATE_TIMELINE_TASK, "createTimelineTask", input).await
            {
                Ok(t) => {
                    data.update(|d| {
                        if let Some(x) = d.tasks.iter_mut().find(|x| x.id == temp) {
                            *x = t;
                        }
                    });
                    reload();
                }
                Err(e) => {
                    data.update(|d| d.tasks.retain(|x| x.id != temp));
                    let e = handle_error(e);
                    toasts.error("Couldn't create the task", e.to_string());
                }
            }
        });
    };

    let add_dependency = move |dependent: String, blocker: String| {
        if dependent == blocker
            || data.with_untracked(|d| {
                d.dependencies
                    .iter()
                    .any(|x| x.task_id == dependent && x.depends_on_task_id == blocker)
            })
        {
            return;
        }
        let temp = format!("tmp-{}", js_now());
        data.update(|d| {
            d.dependencies.push(Dependency {
                id: temp.clone(),
                task_id: dependent.clone(),
                depends_on_task_id: blocker.clone(),
                ..Default::default()
            })
        });
        let input = json!({ "taskId": dependent, "dependsOnTaskId": blocker,
                            "workspaceId": workspace_id(), "requestId": rid.get_value() });
        spawn_local(async move {
            match mutate::<Dependency>(q::CREATE_TASK_DEPENDENCY, "createTaskDependency", input)
                .await
            {
                Ok(dep) => data.update(|d| {
                    if let Some(x) = d.dependencies.iter_mut().find(|x| x.id == temp) {
                        *x = dep;
                    }
                }),
                Err(e) => {
                    data.update(|d| d.dependencies.retain(|x| x.id != temp));
                    let e = handle_error(e);
                    toasts.error("Couldn't add the dependency", e.to_string());
                }
            }
        });
    };

    let remove_dependency = move |id: String| {
        selected_dep.set(None);
        let Some(prev) =
            data.with_untracked(|d| d.dependencies.iter().find(|x| x.id == id).cloned())
        else {
            return;
        };
        data.update(|d| d.dependencies.retain(|x| x.id != id));
        if id.starts_with("tmp-") {
            return;
        }
        let input =
            json!({ "id": id, "workspaceId": workspace_id(), "requestId": rid.get_value() });
        spawn_local(async move {
            if let Err(e) = mutate::<serde_json::Value>(
                q::DELETE_TASK_DEPENDENCY,
                "deleteTaskDependency",
                input,
            )
            .await
            {
                data.update(|d| d.dependencies.push(prev));
                let e = handle_error(e);
                toasts.error("Couldn't remove the dependency", e.to_string());
            }
        });
    };

    // --- pointer tracking (window listeners, browser only) ------------------

    // Chart coordinates (relative to the lanes) of a client point.
    let to_chart = move |cx: f64, cy: f64| -> (f64, f64) {
        body_ref
            .get_untracked()
            .map(|b| {
                let r = b.get_bounding_client_rect();
                (cx - r.left() - LABEL_W, cy - r.top())
            })
            .unwrap_or((cx, cy))
    };

    #[cfg(feature = "hydrate")]
    {
        use leptos::ev;
        let on_move = window_event_listener(ev::pointermove, move |e: ev::PointerEvent| {
            let (cx, cy) = (e.client_x() as f64, e.client_y() as f64);
            if drag.with_untracked(Option::is_some) {
                let (p, ro) = (ppd.get_untracked(), read_only.get_untracked());
                drag.update(|d| {
                    if let Some(d) = d {
                        let dx = cx - d.x0;
                        if dx.abs() > 3.0 {
                            d.moved = true;
                        }
                        d.delta = if ro {
                            0
                        } else {
                            ((dx / p).round() as i64).clamp(-3650, 3650)
                        };
                    }
                });
                e.prevent_default();
            } else if draw.with_untracked(|d| d.as_ref().is_some_and(|d| d.active)) {
                let (x, _) = to_chart(cx, cy);
                let day = (x / ppd.get_untracked()).floor() as i64;
                draw.update(|d| {
                    if let Some(d) = d {
                        if (cx - d.x0).abs() > 4.0 {
                            d.moved = true;
                        }
                        d.b = day.max(0);
                    }
                });
                e.prevent_default();
            } else if link.with_untracked(Option::is_some) {
                let (x, y) = to_chart(cx, cy);
                link.update(|l| {
                    if let Some(l) = l {
                        l.x = x;
                        l.y = y;
                    }
                });
            }
        });
        let on_up = window_event_listener(ev::pointerup, move |_e: ev::PointerEvent| {
            if let Some(d) = drag.get_untracked() {
                drag.set(None);
                if d.moved {
                    commit_drag(&d.task_id, d.mode, d.delta);
                } else {
                    open_task.with_value(|f| f(&d.task_id));
                }
            } else if let Some(d) = draw.get_untracked().filter(|d| d.active) {
                if !d.moved {
                    draw.set(None);
                    return;
                }
                if let Some(task_id) = d.task_id.clone() {
                    // Dates for an undated task.
                    draw.set(None);
                    let o = origin.get_untracked();
                    let (a, b) = (d.a.min(d.b), d.a.max(d.b));
                    if let Some(t) = task_of(&task_id) {
                        let (s, due) = (o + Duration::days(a), o + Duration::days(b));
                        let start = if t.is_milestone() {
                            None
                        } else {
                            Some(Some(s))
                        };
                        save_dates(t, start, Some(due));
                    }
                } else {
                    draw.update(|x| {
                        if let Some(x) = x {
                            x.active = false;
                        }
                    });
                }
            } else if let Some(l) = link.get_untracked() {
                link.set(None);
                if let Some(target) = hover_task.get_untracked()
                    && target != l.from
                {
                    add_dependency(target, l.from);
                }
            }
        });
        let handles = send_wrapper::SendWrapper::new((on_move, on_up));
        on_cleanup(move || {
            let (a, b) = handles.take();
            a.remove();
            b.remove();
        });
    }
    #[cfg(not(feature = "hydrate"))]
    let _ = &add_dependency;

    // --- view ---------------------------------------------------------------

    let status = move || data.with(|d| d.status_update.clone());
    let overview_href = move || format!("/projects/{}/overview", project_id.get());

    view! {
        <div class="pl-tl" data-testid="Timeline" data-readonly=move || read_only.get().then_some("")>
            <div class="pl-tl__toolbar">
                <button type="button" class="pl-tl__today-btn" on:click=move |_| scroll_to_today()>
                    "Today"
                </button>
                <div class="pl-tl__zoom" role="group" aria-label="Zoom">
                    {[Zoom::Day, Zoom::Week, Zoom::Month]
                        .into_iter()
                        .map(|z| {
                            view! {
                                <button
                                    type="button"
                                    class="pl-tl__zoom-btn"
                                    aria-pressed=move || (zoom.get() == z).to_string()
                                    on:click=move |_| zoom.set(z)
                                >
                                    {z.label()}
                                </button>
                            }
                        })
                        .collect_view()}
                </div>
                <span class="pl-tl__hint">
                    {move || {
                        if read_only.get() {
                            ""
                        } else {
                            "Drag bars to move, edges to resize, empty rows to add a task, dots to link tasks."
                        }
                    }}
                </span>
                <div class="pl-tl__status">
                    {move || match status() {
                        Some(s) => {
                            let (label, cls) = status_label(&s.status);
                            view! {
                                <a href=overview_href class=format!("pl-tl__status-chip pl-tl__status-chip--{cls}") title=s.note.clone()>
                                    <span class="pl-tl__status-dot"></span>
                                    {label}
                                </a>
                            }
                                .into_any()
                        }
                        None => {
                            view! {
                                <a href=overview_href class="pl-tl__status-link">
                                    "Set project status"
                                </a>
                            }
                                .into_any()
                        }
                    }}
                </div>
            </div>
            <Show when=move || read_only.get()>
                <div class="pl-tl__banner" role="status">
                    <Icon icon=IconName::LockAlt size=IconSize::Sm />
                    "This project is archived. The timeline is read-only."
                </div>
            </Show>
            <Show
                when=move || loaded.get()
                fallback=|| view! { <div class="pl-tl__loading">"Loading timeline…"</div> }
            >
                <div class="pl-tl__scroll" node_ref=scroll_ref>
                    <div
                        class="pl-tl__canvas"
                        style=move || format!("width:{}px", LABEL_W + total_w.get())
                    >
                        <Scale origin=origin range=range ppd=ppd zoom=zoom today=today />
                        <div
                            class="pl-tl__body"
                            node_ref=body_ref
                            style=move || format!("height:{}px", total_h.get().max(80.0))
                        >
                            <Grid origin=origin range=range ppd=ppd zoom=zoom today=today total_h=total_h />
                            <For each=move || rows.get() key=|r| (r.key(), format!("{:?}", r)) let:row>
                                {match row {
                                    Row::Section { id, name, count, y } => {
                                        view! {
                                            <SectionRow
                                                id=id
                                                name=name
                                                count=count
                                                y=y
                                                collapsed=collapsed
                                                draw=draw
                                                read_only=read_only
                                                ppd=ppd
                                                to_chart=to_chart
                                            />
                                        }
                                            .into_any()
                                    }
                                    Row::Task { id, section_id, y } => {
                                        view! {
                                            <TaskRow
                                                id=id
                                                section_id=section_id
                                                y=y
                                                data=data
                                                origin=origin
                                                ppd=ppd
                                                drag=drag
                                                draw=draw
                                                link=link
                                                hover_task=hover_task
                                                read_only=read_only
                                                to_chart=to_chart
                                                on_key=Callback::new(move |(id, mode, delta): (String, Mode, i64)| {
                                                    if delta == 0 {
                                                        open_task.with_value(|f| f(&id));
                                                    } else {
                                                        commit_drag(&id, mode, delta);
                                                    }
                                                })
                                            />
                                        }
                                            .into_any()
                                    }
                                }}
                            </For>
                            <Arrows
                                data=data
                                task_y=task_y
                                origin=origin
                                ppd=ppd
                                drag=drag
                                total_w=total_w
                                total_h=total_h
                                link=link
                                selected=selected_dep
                                read_only=read_only
                                on_remove=Callback::new(remove_dependency)
                            />
                            <DraftBar
                                draw=draw
                                ppd=ppd
                                name=draft_name
                                on_create=Callback::new(move |_| create_task())
                            />
                        </div>
                    </div>
                </div>
                <Show when=move || data.with(|d| d.sections.is_empty())>
                    <div class="pl-tl__empty">"This project has no sections yet."</div>
                </Show>
            </Show>
        </div>
    }
}

fn js_now() -> u64 {
    #[cfg(feature = "hydrate")]
    {
        js_sys::Date::now() as u64
    }
    #[cfg(not(feature = "hydrate"))]
    {
        0
    }
}

/// The month row and the day/week row of the header.
#[component]
fn Scale(
    origin: Signal<NaiveDate>,
    range: Memo<(NaiveDate, NaiveDate)>,
    ppd: Signal<f64>,
    zoom: RwSignal<Zoom>,
    today: NaiveDate,
) -> impl IntoView {
    let months = move || {
        let (lo, hi) = range.get();
        let p = ppd.get();
        let mut out = Vec::new();
        let mut m = dates::first_of_month(lo);
        while m < hi {
            let next = dates::add_months(m, 1);
            let x = day_x(m.max(lo), lo, p);
            let w = day_x(next.min(hi), lo, p) - x;
            let label = if w < 60.0 {
                m.format("%b").to_string()
            } else {
                m.format("%B %Y").to_string()
            };
            out.push((x, w, label));
            m = next;
        }
        out
    };
    let ticks = move || {
        let (lo, hi) = range.get();
        let p = ppd.get();
        let mut out = Vec::new();
        match zoom.get() {
            Zoom::Day => {
                let mut d = lo;
                while d < hi {
                    let label = format!("{}", d.day());
                    let wk = dates::is_weekend(d);
                    out.push((day_x(d, lo, p), p, label, wk, d == today));
                    d += Duration::days(1);
                }
            }
            Zoom::Week | Zoom::Month => {
                let mut d = dates::week_start(lo);
                while d < hi {
                    let label = format!("{}", d.day());
                    let x = day_x(d.max(lo), lo, p);
                    out.push((x, 7.0 * p, label, false, false));
                    d += Duration::days(7);
                }
            }
        }
        out
    };
    let _ = origin;
    view! {
        <div class="pl-tl__header">
            <div class="pl-tl__corner">"Tasks"</div>
            <div class="pl-tl__scale">
                <div class="pl-tl__months">
                    {move || {
                        months()
                            .into_iter()
                            .map(|(x, w, label)| {
                                view! {
                                    <div class="pl-tl__month" style=format!("left:{x}px;width:{w}px")>
                                        <span>{label}</span>
                                    </div>
                                }
                            })
                            .collect_view()
                    }}
                </div>
                <div class="pl-tl__days">
                    {move || {
                        ticks()
                            .into_iter()
                            .map(|(x, w, label, wk, is_today)| {
                                view! {
                                    <div
                                        class="pl-tl__day"
                                        data-weekend=wk.then_some("")
                                        data-today=is_today.then_some("")
                                        style=format!("left:{x}px;width:{w}px")
                                    >
                                        {label}
                                    </div>
                                }
                            })
                            .collect_view()
                    }}
                </div>
            </div>
        </div>
    }
}

/// Background: week lines, weekend shading (day zoom) and the today line.
#[component]
fn Grid(
    origin: Signal<NaiveDate>,
    range: Memo<(NaiveDate, NaiveDate)>,
    ppd: Signal<f64>,
    zoom: RwSignal<Zoom>,
    today: NaiveDate,
    total_h: Signal<f64>,
) -> impl IntoView {
    let weekends = move || {
        if zoom.get() != Zoom::Day {
            return Vec::new();
        }
        let (lo, hi) = range.get();
        let p = ppd.get();
        let mut out = Vec::new();
        let mut d = lo;
        while d < hi {
            if d.weekday() == chrono::Weekday::Sat {
                out.push(day_x(d, lo, p));
            }
            d += Duration::days(1);
        }
        out
    };
    let lines_style = move || {
        let p = ppd.get();
        // Week lines start on the first Sunday of the chart.
        let lo = origin.get();
        let offset = day_x(dates::week_start(lo), lo, p);
        format!(
            "height:{}px;background-size:{}px 100%;background-position:{}px 0",
            total_h.get(),
            7.0 * p,
            offset
        )
    };
    let today_x = move || day_x(today, origin.get(), ppd.get()) + ppd.get() / 2.0;
    view! {
        <div class="pl-tl__grid" style=lines_style>
            {move || {
                let p = ppd.get();
                weekends()
                    .into_iter()
                    .map(|x| view! { <div class="pl-tl__weekend" style=format!("left:{x}px;width:{}px", 2.0 * p)></div> })
                    .collect_view()
            }}
            <div class="pl-tl__today-line" style=move || format!("left:{}px", today_x()) title="Today"></div>
        </div>
    }
}

#[component]
#[allow(clippy::too_many_arguments)]
fn SectionRow(
    id: String,
    name: String,
    count: usize,
    y: f64,
    collapsed: RwSignal<HashSet<String>>,
    draw: RwSignal<Option<Draw>>,
    read_only: Signal<bool>,
    ppd: Signal<f64>,
    to_chart: impl Fn(f64, f64) -> (f64, f64) + Copy + Send + Sync + 'static,
) -> impl IntoView {
    let sid = StoredValue::new(id);
    let is_collapsed = move || sid.with_value(|id| collapsed.with(|c| c.contains(id)));
    let toggle = move |_| {
        let id = sid.get_value();
        collapsed.update(|c| {
            if !c.remove(&id) {
                c.insert(id);
            }
        });
    };
    let start_draw = move |e: leptos::ev::PointerEvent| {
        if read_only.get_untracked() || e.button() != 0 {
            return;
        }
        let (x, _) = to_chart(e.client_x() as f64, e.client_y() as f64);
        let day = (x / ppd.get_untracked()).floor() as i64;
        e.prevent_default();
        draw.set(Some(Draw {
            section_id: sid.get_value(),
            task_id: None,
            y: y + 4.0,
            x0: e.client_x() as f64,
            a: day,
            b: day,
            active: true,
            moved: false,
        }));
    };
    view! {
        <div class="pl-tl__row pl-tl__row--section" style=format!("top:{y}px;height:{SECTION_H}px")>
            <div class="pl-tl__label pl-tl__label--section">
                <button
                    type="button"
                    class="pl-tl__toggle"
                    aria-expanded=move || (!is_collapsed()).to_string()
                    aria-label="Toggle section"
                    on:click=toggle
                >
                    {move || {
                        view! {
                            <Icon
                                icon=if is_collapsed() { IconName::ChevronRight } else { IconName::ChevronDown }
                                size=IconSize::Sm
                            />
                        }
                    }}
                </button>
                <span class="pl-tl__section-name pl-truncate">{name}</span>
                <span class="pl-tl__count">{count}</span>
            </div>
            <div class="pl-tl__lane" on:pointerdown=start_draw title="Drag to add a task to this section"></div>
        </div>
    }
}

#[component]
#[allow(clippy::too_many_arguments)]
fn TaskRow(
    id: String,
    section_id: String,
    y: f64,
    data: RwSignal<TimelineData>,
    origin: Signal<NaiveDate>,
    ppd: Signal<f64>,
    drag: RwSignal<Option<Drag>>,
    draw: RwSignal<Option<Draw>>,
    link: RwSignal<Option<Link>>,
    hover_task: RwSignal<Option<String>>,
    read_only: Signal<bool>,
    to_chart: impl Fn(f64, f64) -> (f64, f64) + Copy + Send + Sync + 'static,
    on_key: Callback<(String, Mode, i64)>,
) -> impl IntoView {
    let tid = StoredValue::new(id);
    let sid = StoredValue::new(section_id);
    let task = Memo::new(move |_| {
        tid.with_value(|id| data.with(|d| d.tasks.iter().find(|t| &t.id == id).cloned()))
            .unwrap_or_default()
    });
    let dates_shown = move || {
        let t = task.get();
        drag.with(|d| shown(&t, d.as_ref()))
    };
    let undated = move || task.with(|t| t.due().is_none());
    let g = expect_context::<GlobalState>();
    let assignee = Signal::derive(move || task.with(|t| t.assignee_id.clone().unwrap_or_default()));
    let assignee_name = move || {
        g.person(&assignee.get())
            .map(|p| p.name)
            .unwrap_or_default()
    };

    let start_draw = move |e: leptos::ev::PointerEvent| {
        if read_only.get_untracked() || e.button() != 0 {
            return;
        }
        let (x, _) = to_chart(e.client_x() as f64, e.client_y() as f64);
        let day = (x / ppd.get_untracked()).floor() as i64;
        e.prevent_default();
        let undated = task.with_untracked(|t| t.due().is_none());
        draw.set(Some(Draw {
            section_id: sid.get_value(),
            task_id: undated.then(|| tid.get_value()),
            y: y + 4.0,
            x0: e.client_x() as f64,
            a: day,
            b: day,
            active: true,
            moved: false,
        }));
    };
    let start_drag = move |mode: Mode| {
        move |e: leptos::ev::PointerEvent| {
            if e.button() != 0 {
                return;
            }
            e.prevent_default();
            e.stop_propagation();
            if read_only.get_untracked() {
                // Read-only: a click still opens the task.
                drag.set(Some(Drag {
                    task_id: tid.get_value(),
                    mode: Mode::Move,
                    x0: e.client_x() as f64,
                    delta: 0,
                    moved: false,
                }));
                return;
            }
            drag.set(Some(Drag {
                task_id: tid.get_value(),
                mode,
                x0: e.client_x() as f64,
                delta: 0,
                moved: false,
            }));
        }
    };
    let start_link = move |e: leptos::ev::PointerEvent| {
        if read_only.get_untracked() || e.button() != 0 {
            return;
        }
        e.prevent_default();
        e.stop_propagation();
        let (x, y) = to_chart(e.client_x() as f64, e.client_y() as f64);
        link.set(Some(Link {
            from: tid.get_value(),
            x0: x,
            y0: y,
            x,
            y,
        }));
    };
    let on_keydown = move |e: leptos::ev::KeyboardEvent| {
        if e.key() == "Enter" {
            on_key.run((tid.get_value(), Mode::Move, 0));
            return;
        }
        if read_only.get_untracked() {
            return;
        }
        let delta = match e.key().as_str() {
            "ArrowLeft" => -1,
            "ArrowRight" => 1,
            _ => return,
        };
        e.prevent_default();
        let mode = if e.shift_key() { Mode::End } else { Mode::Move };
        on_key.run((tid.get_value(), mode, delta));
    };
    let bar_style = move || {
        let (s, d) = dates_shown();
        let (Some(s), Some(d)) = (s, d) else {
            return "display:none".to_owned();
        };
        let (o, p) = (origin.get(), ppd.get());
        if task.with(|t| t.is_milestone()) {
            let size = 18.0;
            let x = day_x(d, o, p) + p / 2.0 - size / 2.0;
            format!("left:{x}px;width:{size}px")
        } else {
            let x = day_x(s, o, p);
            let w = ((d - s).num_days() + 1) as f64 * p;
            format!("left:{x}px;width:{}px", w.max(6.0))
        }
    };
    // Width of a (non-milestone) bar: narrow bars show their name outside.
    let bar_w = move || match dates_shown() {
        (Some(s), Some(d)) => ((d - s).num_days() + 1) as f64 * ppd.get(),
        _ => 0.0,
    };
    let outside = move || task.with(|t| t.is_milestone()) || bar_w() < 56.0;
    let show_avatar = move || !assignee.get().is_empty() && bar_w() >= 88.0;
    let label = move || {
        let (s, d) = dates_shown();
        match (s, d) {
            (Some(s), Some(d)) if s != d => {
                format!("{} – {}", s.format("%b %-d"), d.format("%b %-d"))
            }
            (_, Some(d)) => d.format("%b %-d").to_string(),
            _ => String::new(),
        }
    };
    let dragging = move || {
        drag.with(|d| {
            d.as_ref()
                .is_some_and(|d| d.moved && tid.with_value(|id| *id == d.task_id))
        })
    };
    let link_target = move || {
        link.with(|l| {
            l.as_ref()
                .is_some_and(|l| tid.with_value(|id| *id != l.from))
        }) && hover_task.with(|h| tid.with_value(|id| h.as_deref() == Some(id.as_str())))
    };
    let name = move || {
        task.with(|t| {
            if t.name.is_empty() {
                "Untitled task".to_owned()
            } else {
                t.name.clone()
            }
        })
    };

    view! {
        <div class="pl-tl__row pl-tl__row--task" style=format!("top:{y}px;height:{TASK_H}px")>
            <div class="pl-tl__label">
                <span class="pl-tl__check" data-done=move || task.with(|t| t.completed).then_some("")>
                    {move || {
                        let icon = if task.with(|t| t.completed) { IconName::CheckCircleFilled } else { IconName::CheckCircle };
                        view! { <Icon icon=icon size=IconSize::Sm /> }
                    }}
                </span>
                <a
                    class="pl-tl__task-name pl-truncate"
                    href=move || {
                        format!(
                            "/projects/{}/task/{}",
                            data.with(|d| d.project_id.clone()),
                            tid.get_value()
                        )
                    }
                >
                    {name}
                </a>
                <Show when=undated>
                    <span class="pl-tl__nodate" title="Drag on this row to set its dates">"No dates"</span>
                </Show>
            </div>
            <div class="pl-tl__lane" on:pointerdown=start_draw>
                <div
                    class="pl-tl__bar"
                    class:pl-tl__bar--milestone=move || task.with(|t| t.is_milestone())
                    class:pl-tl__bar--done=move || task.with(|t| t.completed)
                    class:pl-tl__bar--dragging=dragging
                    class:pl-tl__bar--target=link_target
                    data-task-id=move || tid.get_value()
                    style=bar_style
                    tabindex="0"
                    role="button"
                    aria-label=move || format!("{}, {}", name(), label())
                    on:pointerdown=start_drag(Mode::Move)
                    on:pointerenter=move |_| hover_task.set(Some(tid.get_value()))
                    on:pointerleave=move |_| {
                        if hover_task.with_untracked(|h| tid.with_value(|id| h.as_deref() == Some(id.as_str()))) {
                            hover_task.set(None);
                        }
                    }
                    on:keydown=on_keydown
                    title=move || {
                        let fields = crate::features::fields::tooltip_text(&data.with(|d| d.project_id.clone()), &tid.get_value());
                        format!("{} ({}){fields}", name(), label())
                    }
                >
                    <Show when=move || !task.with(|t| t.is_milestone())>
                        <span class="pl-tl__handle pl-tl__handle--start" on:pointerdown=start_drag(Mode::Start)></span>
                        <Show when=move || !outside()>
                            <span class="pl-tl__bar-text pl-truncate">
                                {move || task.with(|t| t.completed).then_some("✓ ")}
                                {name}
                            </span>
                        </Show>
                        <Show when=show_avatar>
                            <span class="pl-tl__avatar" title=assignee_name>
                                <TeammateAvatar teammate_id=assignee size=AvatarSize::Xs2 show_profile=false />
                            </span>
                        </Show>
                        <span class="pl-tl__handle pl-tl__handle--end" on:pointerdown=start_drag(Mode::End)></span>
                    </Show>
                    <span class="pl-tl__connector" title="Drag onto another task to make it depend on this one" on:pointerdown=start_link></span>
                </div>
                <Show when=outside>
                    <span class="pl-tl__milestone-label" style=move || {
                        let (_, d) = dates_shown();
                        let (p, o) = (ppd.get(), origin.get());
                        let pad = if task.with(|t| t.is_milestone()) { p / 2.0 + 14.0 } else { p + 16.0 };
                        d.map(|d| format!("left:{}px", day_x(d, o, p) + pad))
                            .unwrap_or_else(|| "display:none".into())
                    }>
                        {move || task.with(|t| t.completed).then_some("✓ ")}
                        {name}
                    </span>
                </Show>
            </div>
        </div>
    }
}

/// Dependency arrows (and the one being drawn).
#[component]
#[allow(clippy::too_many_arguments)]
fn Arrows(
    data: RwSignal<TimelineData>,
    task_y: Memo<HashMap<String, f64>>,
    origin: Signal<NaiveDate>,
    ppd: Signal<f64>,
    drag: RwSignal<Option<Drag>>,
    total_w: Signal<f64>,
    total_h: Signal<f64>,
    link: RwSignal<Option<Link>>,
    selected: RwSignal<Option<String>>,
    read_only: Signal<bool>,
    on_remove: Callback<String>,
) -> impl IntoView {
    // `(dependency id, path, midpoint)` for every dependency with both ends shown.
    let paths = move || {
        let (o, p) = (origin.get(), ppd.get());
        let ys = task_y.get();
        let dr = drag.get();
        data.with(|d| {
            let bounds = |id: &str| -> Option<(f64, f64, f64)> {
                let t = d.tasks.iter().find(|t| t.id == id)?;
                let (s, e) = shown(t, dr.as_ref());
                let (s, e) = (s?, e?);
                let y = *ys.get(id)?;
                if t.is_milestone() {
                    let c = day_x(e, o, p) + p / 2.0;
                    Some((c - 9.0, c + 9.0, y))
                } else {
                    Some((day_x(s, o, p), day_x(e, o, p) + p, y))
                }
            };
            d.dependencies
                .iter()
                .filter_map(|dep| {
                    let (_, x1, y1) = bounds(&dep.depends_on_task_id)?;
                    let (x2, _, y2) = bounds(&dep.task_id)?;
                    let path = if x2 - 8.0 >= x1 + 8.0 {
                        let mx = x1 + 8.0;
                        format!("M{x1},{y1} H{mx} V{y2} H{}", x2 - 2.0)
                    } else {
                        // Loop around when the dependent starts before the blocker ends.
                        let ym = if y2 > y1 {
                            y1 + TASK_H / 2.0
                        } else {
                            y1 - TASK_H / 2.0
                        };
                        format!(
                            "M{x1},{y1} H{} V{ym} H{} V{y2} H{}",
                            x1 + 8.0,
                            x2 - 12.0,
                            x2 - 2.0
                        )
                    };
                    Some((dep.id.clone(), path, ((x1 + x2) / 2.0, (y1 + y2) / 2.0)))
                })
                .collect::<Vec<_>>()
        })
    };
    let picked = move || {
        let id = selected.get()?;
        paths()
            .into_iter()
            .find(|(d, _, _)| *d == id)
            .map(|(d, _, m)| (d, m))
    };
    view! {
        <svg
            class="pl-tl__arrows"
            style=move || format!("width:{}px;height:{}px", total_w.get(), total_h.get())
            aria-hidden="true"
        >
            <defs>
                <marker id="pl-tl-arrow" viewBox="0 0 8 8" refX="7" refY="4" markerWidth="7" markerHeight="7" orient="auto-start-reverse">
                    <path d="M0,0 L8,4 L0,8 z" class="pl-tl__arrow-head"></path>
                </marker>
            </defs>
            {move || {
                paths()
                    .into_iter()
                    .map(|(id, d, _)| {
                        let id2 = id.clone();
                        let is_sel = selected.with(|s| s.as_deref() == Some(id.as_str()));
                        view! {
                            <g class="pl-tl__dep" data-selected=is_sel.then_some("")>
                                <path class="pl-tl__dep-hit" d=d.clone()
                                    on:click=move |e: leptos::ev::MouseEvent| {
                                        if read_only.get_untracked() {
                                            return;
                                        }
                                        if e.alt_key() {
                                            on_remove.run(id2.clone());
                                        } else {
                                            selected.set(Some(id2.clone()));
                                        }
                                    }
                                ></path>
                                <path class="pl-tl__dep-line" d=d marker-end="url(#pl-tl-arrow)"></path>
                            </g>
                        }
                    })
                    .collect_view()
            }}
            {move || {
                link.get()
                    .map(|l| {
                        view! {
                            <path
                                class="pl-tl__dep-line pl-tl__dep-line--draft"
                                d=format!("M{},{} L{},{}", l.x0, l.y0, l.x, l.y)
                                marker-end="url(#pl-tl-arrow)"
                            ></path>
                        }
                    })
            }}
        </svg>
        {move || {
            picked()
                .map(|(id, (x, y))| {
                    let id2 = id.clone();
                    view! {
                        <div class="pl-tl__dep-menu" style=format!("left:{}px;top:{}px", x + LABEL_W, y)>
                            <button type="button" class="pl-tl__dep-remove" on:click=move |_| on_remove.run(id2.clone())>
                                "Remove dependency"
                            </button>
                            <button type="button" class="pl-tl__dep-cancel" aria-label="Cancel" on:click=move |_| selected.set(None)>
                                "×"
                            </button>
                        </div>
                    }
                })
        }}
    }
}

/// The range being drawn, then the name input of the new task.
#[component]
fn DraftBar(
    draw: RwSignal<Option<Draw>>,
    ppd: Signal<f64>,
    name: RwSignal<String>,
    on_create: Callback<()>,
) -> impl IntoView {
    let input_ref = NodeRef::<leptos::html::Input>::new();
    Effect::new(move |_| {
        if let Some(el) = input_ref.get() {
            let _ = el.focus();
        }
    });
    move || {
        let d = draw.get()?;
        if d.task_id.is_some() && !d.active {
            return None;
        }
        let p = ppd.get();
        let (a, b) = (d.a.min(d.b), d.a.max(d.b));
        let style = format!(
            "left:{}px;top:{}px;width:{}px",
            LABEL_W + a as f64 * p,
            d.y,
            ((b - a + 1) as f64 * p).max(6.0)
        );
        Some(if d.active {
            view! { <div class="pl-tl__draft" style=style></div> }.into_any()
        } else {
            view! {
                <div class="pl-tl__draft pl-tl__draft--naming" style=style>
                    <input
                        node_ref=input_ref
                        class="pl-tl__draft-input"
                        placeholder="Task name, then Enter"
                        aria-label="New task name"
                        prop:value=move || name.get()
                        on:input=move |e| name.set(event_target_value(&e))
                        on:keydown=move |e| match e.key().as_str() {
                            "Enter" => on_create.run(()),
                            "Escape" => {
                                draw.set(None);
                                name.set(String::new());
                            }
                            _ => {}
                        }
                        on:blur=move |_| {
                            if name.get_untracked().trim().is_empty() {
                                draw.set(None);
                            } else {
                                on_create.run(());
                            }
                        }
                    />
                </div>
            }
            .into_any()
        })
    }
}
