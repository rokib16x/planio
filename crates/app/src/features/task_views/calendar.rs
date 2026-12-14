//! Calendar view: a continuous week-by-week calendar
//! (±6 months around a base date, extended by 3 months when scrolling near an end)
//! with tasks on their due date, a month picker and "Today". A
//! "+" on each day adds a task due that day, and task chips can be dragged to
//! another day.

use chrono::{Datelike, Duration, NaiveDate};
use leptos::{ev, html, leptos_dom::helpers::request_animation_frame, prelude::*};
use leptos_router::hooks::use_navigate;
use wasm_bindgen::JsCast;

use super::{
    cells::NameField,
    ctx::use_view,
    dnd::{self, Dnd, DragGhost},
};
use crate::{
    components::ui::{
        Button, ButtonSize, ButtonVariant, Icon, IconButton, IconName, IconSize, Placement,
        Popover, PopoverBody, PopoverHeader, PopoverTrigger, dates::date_prefs,
        popover::use_popover, token,
    },
    features::task::{components::*, dates},
};

/// Week rows (their first day, per the week-start preference). Tracked.
fn rows_between(from: NaiveDate, to: NaiveDate) -> Vec<NaiveDate> {
    let mut d = dates::week_start(from);
    let mut out = Vec::new();
    while d <= to {
        out.push(d);
        d += Duration::days(7);
    }
    out
}

fn item_id(d: NaiveDate) -> String {
    format!("calendar-list-item-{}", d.format("%Y-%m-%d"))
}

#[derive(Clone, Copy)]
struct CalCtx {
    current: RwSignal<NaiveDate>,
    range: RwSignal<(NaiveDate, NaiveDate)>,
    scroller: NodeRef<html::Div>,
    dnd: Dnd,
    on_drop: Callback<dnd::Drop>,
}

impl CalCtx {
    fn scroll_to(&self, d: NaiveDate) {
        let target = item_id(d);
        request_animation_frame(move || {
            if let Some(el) = document().get_element_by_id(&target) {
                el.scroll_into_view();
            }
        });
    }

    /// `setMonth`: re-center the range on `d` and scroll there.
    fn set_month(&self, d: NaiveDate) {
        self.current.set(dates::first_of_month(d));
        self.range
            .set((dates::add_months(d, -6), dates::add_months(d, 6)));
        self.scroll_to(dates::first_of_month(d));
    }
}

#[component]
pub fn CalendarView() -> impl IntoView {
    let ctx = use_view();
    let today = dates::today();
    let dnd = Dnd::new();
    let on_drop = Callback::new(move |d: dnd::Drop| {
        if let Ok(date) = NaiveDate::parse_from_str(&d.container, "%Y-%m-%d") {
            ctx.cmd.set_due_date(&d.id, Some(date));
        }
    });
    let cal = CalCtx {
        current: RwSignal::new(dates::first_of_month(today)),
        range: RwSignal::new((dates::add_months(today, -6), dates::add_months(today, 6))),
        scroller: NodeRef::new(),
        dnd,
        on_drop,
    };
    provide_context(cal);
    // Initial position: a week before today.
    let scrolled_once = StoredValue::new(false);
    Effect::new(move |_| {
        if ctx.loaded.get() && cal.scroller.get().is_some() && !scrolled_once.get_value() {
            scrolled_once.set_value(true);
            cal.scroll_to(today - Duration::days(7));
        }
    });
    let on_scroll = move |_| {
        let Some(el) = cal.scroller.get_untracked() else {
            return;
        };
        let el: web_sys::Element = el.into();
        let r = el.get_bounding_client_rect();
        // The month label follows the row crossing 20% of the viewport.
        let probe = r.top() + r.height() * 0.2;
        if let Ok(rows) = el.query_selector_all(".pl-cal-row") {
            for i in 0..rows.length() {
                let Some(row) = rows
                    .item(i)
                    .and_then(|n| n.dyn_into::<web_sys::Element>().ok())
                else {
                    continue;
                };
                let rr = row.get_bounding_client_rect();
                if rr.top() <= probe && rr.bottom() > probe {
                    if let Some(d) = row
                        .get_attribute("data-date")
                        .and_then(|s| NaiveDate::parse_from_str(&s, "%Y-%m-%d").ok())
                    {
                        let mid = d + Duration::days(6);
                        let m = dates::first_of_month(mid);
                        if cal.current.get_untracked() != m {
                            cal.current.set(m);
                        }
                    }
                    break;
                }
            }
        }
        // Grow the range near the ends (keep the view still when prepending).
        let top = el.scroll_top();
        let max = el.scroll_height() - el.client_height();
        if top < 600 {
            let before = el.scroll_height();
            cal.range.update(|(a, _)| *a = dates::add_months(*a, -3));
            let el2 = el.clone();
            request_animation_frame(move || {
                let after = el2.scroll_height();
                el2.set_scroll_top(el2.scroll_top() + (after - before));
            });
        } else if max - top < 600 {
            cal.range.update(|(_, b)| *b = dates::add_months(*b, 3));
        }
    };
    view! {
        <div class="pl-tasks-calendar" data-testid="TasksCalendar">
            <div class="pl-tasks-header pl-tasks-header--board">
                <div class="pl-tasks-header__left">
                    <MonthPicker />
                </div>
                <div class="pl-tasks-header__right" style="margin-left:auto">
                    <Button
                        variant=ButtonVariant::Ghost
                        size=ButtonSize::Xs
                        on:click=move |_| cal.set_month(today)
                    >
                        "Today"
                    </Button>
                </div>
            </div>
            <div class="pl-cal-weekdays">
                {move || {
                    date_prefs()
                        .weekday_names()
                        .into_iter()
                        .map(|w| view! { <div class="pl-cal-weekdays__day">{w}</div> })
                        .collect_view()
                }}
            </div>
            <div class="pl-tasks-calendar__content" node_ref=cal.scroller data-dnd-scroll="" on:scroll=on_scroll>
                <div class="pl-cal-list">
                    <For
                        each=move || {
                            let (a, b) = cal.range.get();
                            rows_between(a, b)
                        }
                        key=|d| *d
                        let:start
                    >
                        <div class="pl-cal-row" data-date=start.format("%Y-%m-%d").to_string()>
                            {(0..7).map(|i| view! { <CalendarDay date=start + Duration::days(i) /> }).collect_view()}
                        </div>
                    </For>
                </div>
            </div>
        </div>
        <DragGhost dnd=dnd />
    }
}

/// Month picker: "MMMM y" + a popover with a year switcher and months.
#[component]
fn MonthPicker() -> impl IntoView {
    let cal = expect_context::<CalCtx>();
    let open = RwSignal::new(false);
    let year = RwSignal::new(cal.current.get_untracked().year());
    Effect::new(move |_| {
        if open.get() {
            year.set(cal.current.get_untracked().year());
        }
    });
    view! {
        <div class="pl-flex pl-items-center">
            <span class="pl-cal-title">{move || cal.current.get().format("%B %Y").to_string()}</span>
            <Popover open=open placement=Placement::BottomStart size=crate::components::ui::PopoverSize::Xs>
                <PopoverTrigger slot>
                    <IconButton label="Pick month" variant=ButtonVariant::Ghost size=ButtonSize::Sm style="margin-left:var(--spacing-1);height:var(--spacing-6)">
                        <Icon icon=IconName::ChevronDown color="fg.muted" />
                    </IconButton>
                </PopoverTrigger>
                {move || {
                    let pop = use_popover();
                    view! {
                        <PopoverHeader>
                            <div class="pl-flex pl-items-center">
                                <IconButton label="Previous year" variant=ButtonVariant::Ghost on:click=move |_| year.update(|y| *y -= 1)>
                                    <Icon icon=IconName::ChevronLeft color="fg.muted" />
                                </IconButton>
                                <span class="pl-cal-picker__year">{move || year.get()}</span>
                                <IconButton label="Next year" variant=ButtonVariant::Ghost on:click=move |_| year.update(|y| *y += 1)>
                                    <Icon icon=IconName::ChevronRight color="fg.muted" />
                                </IconButton>
                            </div>
                        </PopoverHeader>
                        <PopoverBody>
                            <div class="pl-cal-picker__grid">
                                {(1..=12u32)
                                    .map(|m| {
                                        let date = move || NaiveDate::from_ymd_opt(year.get(), m, 1).unwrap_or_default();
                                        let today = dates::today();
                                        let variant = move || {
                                            let d = date();
                                            if d == cal.current.get() {
                                                "pl-button--solid"
                                            } else if d.year() == today.year() && d.month() == today.month() {
                                                "pl-button--outline"
                                            } else {
                                                "pl-button--ghost"
                                            }
                                        };
                                        view! {
                                            <button
                                                type="button"
                                                class=move || format!("pl-button pl-button--sm pl-palette-teal pl-cal-picker__month {}", variant())
                                                on:click=move |_| {
                                                    cal.set_month(date());
                                                    if let Some(p) = pop {
                                                        p.open.set(false);
                                                    }
                                                }
                                            >
                                                {move || date().format("%b").to_string().to_uppercase()}
                                            </button>
                                        }
                                    })
                                    .collect_view()}
                            </div>
                        </PopoverBody>
                    }
                }}
            </Popover>
        </div>
    }
}

#[component]
fn CalendarDay(date: NaiveDate) -> impl IntoView {
    let ctx = use_view();
    let cal = expect_context::<CalCtx>();
    let today = dates::today();
    let is_today = date == today;
    let first = date.day() == 1;
    let label = if first {
        crate::components::ui::dates::date_prefs().long_date(date)
    } else {
        date.day().to_string()
    };
    let project_due = Memo::new(move |_| {
        ctx.project_id()
            .and_then(|pid| {
                ctx.g
                    .projects
                    .with(&pid, |p| p.and_then(|p| p.due_date.clone()))
            })
            .and_then(|d| dates::local_date(&d))
            == Some(date)
    });
    let ids = Memo::new(move |_| ctx.task_ids_due_on(date));
    let key = date.format("%Y-%m-%d").to_string();
    let hover = RwSignal::new(false);
    let drop_here = move || {
        cal.dnd
            .placeholder_in(dnd::DAY, &date.format("%Y-%m-%d").to_string())
            .is_some()
    };
    view! {
        <div
            class="pl-cal-day"
            id=item_id(date)
            data-today=is_today.then_some("")
            data-first=first.then_some("")
            data-project-due=move || project_due.get().then_some("")
            data-drop=move || drop_here().then_some("")
            data-dnd-container=dnd::DAY
            data-dnd-id=key
            on:pointerenter=move |_| hover.set(true)
            on:pointerleave=move |_| hover.set(false)
        >
            <div class="pl-cal-day__head">
                <span class="pl-cal-day__date">{label}</span>
                {move || project_due.get().then(|| view! { <span class="pl-cal-day__due">"Project Due"</span> })}
                <span
                    class="pl-cal-day__add pl-clickable-light"
                    role="button"
                    aria-label="Add task on this day"
                    style=move || if hover.get() { "" } else { "visibility:hidden" }
                    on:click=move |_| {
                        if let Some(first) = ctx.section_ids().first() {
                            ctx.add_task_due(first, Some(date));
                        }
                    }
                >
                    <Icon icon=IconName::Plus size=IconSize::Sm color="fg.muted" />
                </span>
            </div>
            <div class="pl-cal-day__tasks">
                <For each=move || ids.get() key=|id| id.clone() let:id>
                    <CalendarChip task_id=id />
                </For>
            </div>
        </div>
    }
}

/// A task chip on a calendar day, colored by its (other) project.
#[component]
fn CalendarChip(task_id: String) -> impl IntoView {
    let ctx = use_view();
    let (es, g, cmd) = (ctx.es, ctx.g, ctx.cmd);
    let cal = expect_context::<CalCtx>();
    let navigate = use_navigate();
    let id = StoredValue::new(task_id.clone());
    let task = Memo::new(move |_| {
        es.tasks
            .with(&id.get_value(), |t| t.cloned())
            .unwrap_or_default()
    });
    let hover = RwSignal::new(false);
    let focused = RwSignal::new(false);
    let project = Memo::new(move |_| {
        let current = ctx.project_id();
        let tid = id.get_value();
        es.project_tasks
            .all()
            .into_iter()
            .find(|p| p.task_id == tid && Some(&p.project_id) != current.as_ref())
            .map(|p| p.project_id)
    });
    let style = move || match project.get() {
        Some(p) => format!("background:{};color:white", token(&g.project_color(&p))),
        None => String::new(),
    };
    let subtasks = Memo::new(move |_| subtask_ids(&es, &id.get_value()).len());
    let on_down = move |e: ev::PointerEvent| {
        if target_within(e.as_ref(), "[role=checkbox], input") {
            return;
        }
        let Some(el) = event_target::<web_sys::Element>(&e)
            .closest(".pl-cal-chip")
            .ok()
            .flatten()
        else {
            return;
        };
        cal.dnd.start(
            &e,
            dnd::DAY,
            id.get_value(),
            task.get_untracked().name,
            el,
            cal.on_drop,
        );
    };
    move || {
        if task.with(|t| t.is_new) {
            return view! {
                <div class="pl-cal-chip pl-cal-chip--input">
                    <NameField task_id=id.get_value() focused=focused />
                </div>
            }
            .into_any();
        }
        let navigate = navigate.clone();
        view! {
            <div
                class="pl-cal-chip"
                class:pl-cal-chip--project=move || project.with(Option::is_some)
                class:pl-dnd-source=move || cal.dnd.is_dragging(dnd::DAY, &id.get_value())
                data-completed=move || task.with(|t| t.completed).then_some("")
                style=style
                on:pointerenter=move |_| hover.set(true)
                on:pointerleave=move |_| hover.set(false)
                on:pointerdown=on_down
                on:click=move |e| {
                    e.stop_propagation();
                    if !cal.dnd.click_suppressed() {
                        navigate(&ctx.task_path(&id.get_value()), Default::default());
                    }
                }
            >
                <CheckIcon
                    completed=Signal::derive(move || task.with(|t| t.completed))
                    on_toggle=Callback::new(move |e: ev::MouseEvent| {
                        e.stop_propagation();
                        cmd.set_completed(&id.get_value(), !task.get_untracked().completed);
                    })
                    class="pl-cal-chip__check"
                />
                {move || {
                    let a = task.with(|t| t.assignee_id.clone());
                    (!a.is_empty()).then(|| view! { <TeammateAvatar teammate_id=a class="pl-cal-chip__avatar" /> })
                }}
                <span class="pl-cal-chip__name">{move || task.with(|t| t.name.clone())}</span>
                {move || (subtasks.get() > 0).then(|| view! {
                    <span class="pl-cal-chip__subtasks">
                        {subtasks.get()}
                        <Icon icon=IconName::FlowChildren size=IconSize::Sm inherit=true />
                    </span>
                })}
            </div>
        }
        .into_any()
    }
}
