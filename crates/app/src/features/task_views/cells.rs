//! The cells of a list row, one per column type.

use leptos::{
    ev, html,
    leptos_dom::helpers::{TimeoutHandle, set_timeout_with_handle},
    prelude::*,
    task::spawn_local,
};
use leptos_router::hooks::use_navigate;
use serde::Deserialize;
use serde_json::json;
use std::time::Duration;
use wasm_bindgen::JsCast;

use super::{
    ctx::{ViewCtx, col, use_view},
    dnd::{self, Dnd},
};
use crate::{
    api::{Connection, gql},
    components::ui::{
        ButtonVariant, Icon, IconButton, IconName, IconSize, Menu, MenuItem, MenuTrigger,
        Placement, Tooltip, TooltipSize,
    },
    features::task::{
        commands::is_temp,
        components::*,
        graphql as q,
        model::{TagRes, normalize_tag},
    },
};

/// Row-level drag wiring provided by the list (`None` when rows can't be dragged).
#[derive(Clone, Copy)]
pub struct RowDnd {
    pub dnd: Dnd,
    pub on_drop: Callback<dnd::Drop>,
    /// Rows can be dragged (sections layout, unsorted).
    pub enabled: Signal<bool>,
}

/// Parse a CSS pixel width (`"600px"`).
pub fn px(w: &str, fallback: f64) -> f64 {
    w.trim_end_matches("px").trim().parse().unwrap_or(fallback)
}

/// Run `on_out` on a pointerdown outside `root` (and outside floating lists/popovers)
/// while `active` is true.
pub fn use_click_outside(
    root: NodeRef<html::Div>,
    active: Signal<bool>,
    on_out: impl Fn() + 'static,
) {
    let handle = StoredValue::new_local(None::<WindowListenerHandle>);
    let on_out = std::rc::Rc::new(on_out);
    Effect::new(move |_| {
        if let Some(h) = handle.try_update_value(Option::take).flatten() {
            h.remove();
        }
        if active.get() {
            let on_out = on_out.clone();
            let h = window_event_listener(ev::pointerdown, move |e| {
                let ev: &web_sys::Event = e.as_ref();
                if target_within(ev, ".pl-search-list, .pl-popover-content, .pl-menu-content") {
                    return;
                }
                let inside = root.get_untracked().is_some_and(|r| {
                    ev.target()
                        .and_then(|t| t.dyn_into::<web_sys::Node>().ok())
                        .is_some_and(|n| r.contains(Some(&n)))
                });
                if !inside {
                    on_out();
                }
            });
            handle.set_value(Some(h));
        }
    });
    on_cleanup(move || {
        if let Some(h) = handle.try_update_value(Option::take).flatten() {
            h.remove();
        }
    });
}

/// One cell for a column type.
#[component]
pub fn Cell(
    task_id: String,
    kind: String,
    #[prop(into)] width: Signal<String>,
    #[prop(optional)] subtask: bool,
    /// The field of a `CUSTOM` column.
    #[prop(into, optional)]
    field_id: String,
) -> impl IntoView {
    match kind.as_str() {
        "CUSTOM" => view! { <crate::features::fields::FieldCell task_id=task_id field_id=field_id width=width /> }
            .into_any(),
        col::TASK_NAME => {
            view! { <NameCell task_id=task_id width=width subtask=subtask /> }.into_any()
        }
        col::ASSIGNEE => view! { <AssigneeCell task_id=task_id width=width /> }.into_any(),
        col::DUE_DATE => view! { <DueDateCell task_id=task_id width=width /> }.into_any(),
        col::PROJECT | col::PROJECTS => {
            view! { <ProjectsCell task_id=task_id width=width /> }.into_any()
        }
        col::TAGS => view! { <TagsCell task_id=task_id width=width /> }.into_any(),
        col::PRIORITY => view! { <PriorityCell task_id=task_id width=width /> }.into_any(),
        _ => ().into_any(),
    }
}

fn cell_style(width: Signal<String>, min: f64, max: f64) -> impl Fn() -> String {
    move || {
        let w = px(&width.get(), min).clamp(min, max);
        format!("width:{w}px;min-width:{w}px")
    }
}

/// Name cell: grab handle, expand, check, name input, counters, "Details".
#[component]
pub fn NameCell(
    task_id: String,
    #[prop(into)] width: Signal<String>,
    #[prop(optional)] subtask: bool,
) -> impl IntoView {
    let ctx = use_view();
    let es = ctx.es;
    let cmd = ctx.cmd;
    let navigate = use_navigate();
    let row_dnd = use_context::<RowDnd>();
    let id = StoredValue::new(task_id.clone());
    let task = Memo::new(move |_| {
        es.tasks
            .with(&id.get_value(), |t| t.cloned())
            .unwrap_or_default()
    });
    let transitioning = RwSignal::new(false);
    let focused = RwSignal::new(false);
    let expanded = use_context::<RwSignal<bool>>(); // subtask expansion of the row

    let toggle_done = move |e: ev::MouseEvent| {
        e.stop_propagation();
        let t = task.get_untracked();
        if !t.completed {
            transitioning.set(true);
            set_timeout(
                move || {
                    if transitioning.try_get_untracked() == Some(true) {
                        cmd.set_completed(&id.get_value(), true);
                        transitioning.try_set(false);
                    }
                },
                Duration::from_millis(1000),
            );
        } else {
            cmd.set_completed(&id.get_value(), false);
        }
    };
    let open_detail = {
        let navigate = navigate.clone();
        move |e: ev::MouseEvent| {
            if row_dnd.is_some_and(|r| r.dnd.click_suppressed()) || is_temp(&id.get_value()) {
                return;
            }
            // Cmd/Ctrl-click toggles the selection, Shift-click selects a range.
            if !subtask && (e.meta_key() || e.ctrl_key()) {
                ctx.toggle_select(&id.get_value());
                return;
            }
            if !subtask && e.shift_key() {
                e.prevent_default();
                ctx.select_range(&id.get_value());
                return;
            }
            navigate(&ctx.task_path(&id.get_value()), Default::default());
        }
    };
    let selected = Memo::new(move |_| ctx.is_selected(&id.get_value()));
    let subtasks = Memo::new(move |_| subtask_ids(&es, &id.get_value()));
    let feeds = Signal::derive(move || feed_count(&es, &id.get_value()));
    let nav2 = navigate.clone();
    let open_task =
        Callback::new(move |_| nav2(&ctx.task_path(&id.get_value()), Default::default()));
    let parent_name = move || {
        let t = task.get();
        (ctx.is_my_tasks() && !t.task_parent_id.is_empty()).then(|| {
            es.tasks
                .with(&t.task_parent_id, |p| p.map(|p| p.name.clone()))
                .unwrap_or_default()
        })
    };
    let show_expand = move || {
        !ctx.is_my_tasks()
            && !subtasks.with(Vec::is_empty)
            && task.with(|t| t.task_parent_id.is_empty())
    };

    let on_grab_down = move |e: ev::PointerEvent| {
        let Some(r) = row_dnd else { return };
        if !r.enabled.get_untracked() {
            return;
        }
        let Some(row) = event_target::<web_sys::Element>(&e)
            .closest(".pl-task-row")
            .ok()
            .flatten()
        else {
            return;
        };
        e.stop_propagation();
        r.dnd.start(
            &e,
            dnd::TASK,
            id.get_value(),
            task.get_untracked().name,
            row,
            r.on_drop,
        );
    };
    // Keyboard reordering: Alt+ArrowUp / Alt+ArrowDown.
    let on_grab_key = move |e: ev::KeyboardEvent| {
        if !(e.alt_key() && (e.key() == "ArrowUp" || e.key() == "ArrowDown")) {
            return;
        }
        let Some(r) = row_dnd else { return };
        if !r.enabled.get_untracked() {
            return;
        }
        e.prevent_default();
        keyboard_move(&ctx, &id.get_value(), e.key() == "ArrowUp");
        if let Some(el) = e
            .current_target()
            .and_then(|t| t.dyn_into::<web_sys::HtmlElement>().ok())
        {
            let tid = id.get_value();
            set_timeout(
                move || {
                    let _ = el; // the row may have re-rendered: refocus by id
                    if let Ok(Some(n)) = document()
                        .query_selector(&format!("[data-dnd-id=\"{tid}\"] .pl-cell__grab"))
                    {
                        let _ = n.unchecked_into::<web_sys::HtmlElement>().focus();
                    }
                },
                Duration::from_millis(30),
            );
        }
    };

    view! {
        <div
            class="pl-cell pl-cell--name pl-cell--hover"
            class:pl-cell--subtask=subtask
            data-focused=move || focused.get().then_some("")
            style=cell_style(width, 400.0, 800.0)
            on:click=open_detail
        >
            <div class="pl-task-done-transition" data-active=move || transitioning.get().then_some("")></div>
            {(!subtask).then(|| view! {
                <span
                    class="pl-row-select"
                    data-checked=move || selected.get().then_some("")
                    role="checkbox"
                    tabindex="0"
                    aria-label="Select task"
                    aria-checked=move || if selected.get() { "true" } else { "false" }
                    on:click=move |e: ev::MouseEvent| {
                        e.stop_propagation();
                        if e.shift_key() {
                            ctx.select_range(&id.get_value());
                        } else {
                            ctx.toggle_select(&id.get_value());
                        }
                    }
                    on:keydown=move |e: ev::KeyboardEvent| {
                        if e.key() == " " || e.key() == "Enter" {
                            e.prevent_default();
                            ctx.toggle_select(&id.get_value());
                        }
                    }
                >
                    <Icon icon=IconName::Check size=IconSize::Xs inherit=true />
                </span>
            })}
            <span
                class="pl-cell__grab"
                role="button"
                tabindex="0"
                aria-label="Drag to reorder (Alt+Arrow keys)"
                on:pointerdown=on_grab_down
                on:keydown=on_grab_key
                on:click=|e| e.stop_propagation()
            >
                <Icon icon=IconName::GridVertical size=IconSize::Sm color="fg.muted" />
            </span>
            {move || {
                if show_expand() {
                    let expanded = expanded;
                    view! {
                        <IconButton
                            label="Show sub task"
                            variant=ButtonVariant::Ghost
                            class="pl-cell__expand"
                            on:click=move |e: ev::MouseEvent| {
                                e.stop_propagation();
                                if let Some(x) = expanded {
                                    x.update(|v| *v = !*v);
                                }
                            }
                        >
                            {move || {
                                let open = expanded.is_some_and(|x| x.get());
                                view! {
                                    <Icon
                                        icon=if open { IconName::ChevronDown } else { IconName::ChevronRight }
                                        size=IconSize::Sm
                                        color="fg.muted"
                                    />
                                }
                            }}
                        </IconButton>
                    }
                    .into_any()
                } else {
                    view! { <span class="pl-cell__expand-empty"></span> }.into_any()
                }
            }}
            <CheckIcon
                completed=Signal::derive(move || task.with(|t| t.completed))
                transitioning=transitioning
                on_toggle=Callback::new(toggle_done)
                class="pl-cell__check"
            />
            <NameField task_id=task_id.clone() focused=focused />
            <div class="pl-cell__meta">
                {move || parent_name().map(|n| view! {
                    <span class="pl-cell__parent">
                        <Icon icon=IconName::ChevronLeft size=IconSize::Xs color="fg.muted" />
                        <span class="pl-truncate">{n}</span>
                    </span>
                })}
                <crate::features::automation::RepeatIcon task_id=task_id.clone() />
                <LikeButton task_id=task_id.clone() show=false />
                <MetaCount count=feeds icon=IconName::MessageRounded label="The number of taskFeed" on_click=open_task />
                <MetaCount
                    count=Signal::derive(move || subtasks.with(Vec::len))
                    icon=IconName::FlowChildren
                    label="The number of subtask"
                    on_click=open_task
                />
            </div>
            <div class="pl-cell__right">
                <MoveBetweenSections task_id=task_id.clone() />
                <span class="pl-cell__details">"Details"</span>
                <Icon icon=IconName::ChevronRight color="fg.muted" />
            </div>
        </div>
    }
}

/// Alt+Arrow: move a task one position up/down, across section boundaries.
fn keyboard_move(ctx: &ViewCtx, task_id: &str, up: bool) {
    let sections = untrack(|| ctx.section_ids());
    let Some(sid) = untrack(|| ctx.section_of_task(task_id)) else {
        return;
    };
    let ids = untrack(|| ctx.task_ids_in_section(&sid));
    let Some(i) = ids.iter().position(|x| x == task_id) else {
        return;
    };
    let si = sections.iter().position(|s| *s == sid).unwrap_or(0);
    if up {
        if i > 0 {
            ctx.move_task_to(task_id, &sid, i - 1);
        } else if si > 0 {
            let prev = &sections[si - 1];
            let n = untrack(|| ctx.task_ids_in_section(prev)).len();
            ctx.move_task_to(task_id, prev, n);
        }
    } else if i + 1 < ids.len() {
        ctx.move_task_to(task_id, &sid, i + 1);
    } else if si + 1 < sections.len() {
        ctx.move_task_to(task_id, &sections[si + 1], 0);
    }
}

/// Task name input: auto-sized; saves 500ms after typing stops, on
/// blur and on Enter. A new task with an empty name is removed on blur.
#[component]
pub fn NameField(
    task_id: String,
    focused: RwSignal<bool>,
    #[prop(optional)] multiline: bool,
) -> impl IntoView {
    let ctx = use_view();
    let es = ctx.es;
    let cmd = ctx.cmd;
    let id = StoredValue::new(task_id);
    let name = Memo::new(move |_| {
        es.tasks
            .with(&id.get_value(), |t| t.map(|t| t.name.clone()))
            .unwrap_or_default()
    });
    let is_new = Memo::new(move |_| {
        es.tasks
            .with(&id.get_value(), |t| t.is_some_and(|t| t.is_new))
    });
    let completed = Memo::new(move |_| {
        es.tasks
            .with(&id.get_value(), |t| t.is_some_and(|t| t.completed))
    });
    let value = RwSignal::new(name.get_untracked());
    let pending = StoredValue::new(None::<TimeoutHandle>);
    let input_ref = NodeRef::<html::Input>::new();
    let area_ref = NodeRef::<html::Textarea>::new();
    // Follow outside changes while not editing.
    Effect::new(move |_| {
        let n = name.get();
        if !focused.get_untracked() {
            value.set(n);
        }
    });
    // New tasks get focus.
    Effect::new(move |_| {
        if is_new.get() {
            if let Some(el) = input_ref.get() {
                focus_later(Some(el.unchecked_into()));
            }
            if let Some(el) = area_ref.get() {
                focus_later(Some(el.unchecked_into()));
            }
        }
    });
    let flush = move || {
        if let Some(h) = pending.try_update_value(Option::take).flatten() {
            h.clear();
        }
        cmd.set_name(&id.get_value(), value.get_untracked());
    };
    let on_input = move |v: String| {
        // Not created on the server yet: keep the text on the optimistic row so it
        // carries over to the real one (`AddTask` swaps ids when created).
        if is_temp(&id.get_value()) {
            es.tasks.update(&id.get_value(), |t| t.name = v.clone());
        }
        value.set(v);
        if let Some(h) = pending.try_update_value(Option::take).flatten() {
            h.clear();
        }
        if let Ok(h) = set_timeout_with_handle(
            move || cmd.set_name(&id.get_value(), value.get_untracked()),
            Duration::from_millis(500),
        ) {
            pending.set_value(Some(h));
        }
    };
    let on_blur = move |_| {
        focused.set(false);
        let tid = id.get_value();
        let new = untrack(|| es.tasks.with(&tid, |t| t.is_some_and(|t| t.is_new)));
        if new && value.get_untracked().trim().is_empty() {
            if let Some(h) = pending.try_update_value(Option::take).flatten() {
                h.clear();
            }
            // Clicked away from an unnamed new task: drop it.
            cmd.delete_task(&tid, || {});
            return;
        }
        flush();
    };
    let on_key = move |e: ev::KeyboardEvent| {
        if e.key() == "Enter" {
            e.prevent_default();
            if let Some(t) = e
                .target()
                .and_then(|t| t.dyn_into::<web_sys::HtmlElement>().ok())
            {
                let _ = t.blur();
            }
        }
    };
    if multiline {
        return view! {
            <div class="pl-name-area" data-value=move || value.get() data-completed=move || completed.get().then_some("")>
                <textarea
                    node_ref=area_ref
                    rows="1"
                    class="pl-name-area__input"
                    placeholder="Write a task name"
                    prop:value=move || value.get()
                    on:input=move |e| on_input(event_target_value(&e))
                    on:click=|e| e.stop_propagation()
                    on:pointerdown=|e| e.stop_propagation()
                    on:focus=move |_| focused.set(true)
                    on:blur=on_blur
                    on:keydown=on_key
                ></textarea>
            </div>
        }
        .into_any();
    }
    view! {
        <div
            class="pl-name-field"
            data-value=move || value.get()
            data-completed=move || completed.get().then_some("")
            data-empty=move || (is_new.get() || value.with(String::is_empty)).then_some("")
        >
            <input
                node_ref=input_ref
                class="pl-name-field__input"
                placeholder=move || if focused.get() { "Write a task name" } else { "" }
                prop:value=move || value.get()
                on:input=move |e| on_input(event_target_value(&e))
                on:click=|e| e.stop_propagation()
                on:focus=move |_| focused.set(true)
                on:blur=on_blur
                on:keydown=on_key
            />
        </div>
    }
    .into_any()
}

/// "Move to section": radio menu of the scope's sections.
#[component]
pub fn MoveBetweenSections(task_id: String) -> impl IntoView {
    let ctx = use_view();
    let id = StoredValue::new(task_id);
    let current = Memo::new(move |_| ctx.section_of_task(&id.get_value()).unwrap_or_default());
    view! {
        <span on:click=|e| e.stop_propagation()>
            <Menu placement=Placement::BottomEnd>
                <MenuTrigger slot>
                    <Tooltip content="Move tasks between sections" size=TooltipSize::Md open_delay=500>
                        <button type="button" class="pl-icon-button--unstyled pl-clickable-light" aria-label="Move tasks between sections">
                            <Icon icon=IconName::MoveVertical color="fg.muted" />
                        </button>
                    </Tooltip>
                </MenuTrigger>
                {move || {
                    ctx.sections()
                        .into_iter()
                        .map(|s| {
                            let sid = s.id.clone();
                            let selected = s.id == current.get();
                            view! {
                                <MenuItem on_select=Callback::new(move |_| {
                                    let n = untrack(|| ctx.task_ids_in_section(&sid)).len();
                                    ctx.move_task_to(&id.get_value(), &sid, n);
                                }) class="pl-menu-item--radio">
                                    <span class="pl-menu-item__text">{s.name.clone()}</span>
                                    <span class="pl-menu-item__indicator" style=if selected { "" } else { "visibility:hidden" }>
                                        <Icon icon=IconName::Check size=IconSize::Sm inherit=true />
                                    </span>
                                </MenuItem>
                            }
                        })
                        .collect_view()
                }}
            </Menu>
        </span>
    }
}

/// Assignee cell: avatar + name; click to search teammates; ✕ unassigns.
#[component]
pub fn AssigneeCell(task_id: String, #[prop(into)] width: Signal<String>) -> impl IntoView {
    let ctx = use_view();
    let (es, g, cmd) = (ctx.es, ctx.g, ctx.cmd);
    let id = StoredValue::new(task_id);
    let assignee = Memo::new(move |_| {
        es.tasks
            .with(&id.get_value(), |t| t.map(|t| t.assignee_id.clone()))
            .unwrap_or_default()
    });
    let hover = RwSignal::new(false);
    let focused = RwSignal::new(false);
    let query = RwSignal::new(String::new());
    let active = RwSignal::new(0usize);
    let root = NodeRef::<html::Div>::new();
    use_click_outside(root, focused.into(), move || focused.set(false));
    let items = Memo::new(move |_| {
        let q = query.get().to_lowercase();
        g.teammates
            .all()
            .into_iter()
            .filter(|t| {
                q.is_empty()
                    || t.name.to_lowercase().contains(&q)
                    || t.email.to_lowercase().contains(&q)
            })
            .map(|t| SearchItem {
                id: t.id.clone(),
                label: t.name.clone(),
                leading: SearchLeading::Teammate(t.id.clone()),
                detail: t.email.clone(),
            })
            .collect::<Vec<_>>()
    });
    let select = move |tid: String| {
        cmd.assign(&id.get_value(), tid);
        query.set(String::new());
        focused.set(false);
    };
    let footer = Signal::derive(move || {
        let q = query.get();
        if q.is_empty() {
            "Invite teammates via email".to_owned()
        } else {
            format!("Invite '{q}' via email")
        }
    });
    view! {
        <div
            node_ref=root
            class="pl-cell pl-cell--hover"
            data-focused=move || focused.get().then_some("")
            style=cell_style(width, 120.0, 280.0)
            on:pointerenter=move |_| hover.set(true)
            on:pointerleave=move |_| hover.set(false)
            on:click=move |_| {
                active.set(0);
                focused.set(true)
            }
        >
            {move || {
                if focused.get() {
                    let input_ref = NodeRef::<html::Input>::new();
                    Effect::new(move |_| focus_later(input_ref.get().map(|e| e.unchecked_into())));
                    view! {
                        <input
                            node_ref=input_ref
                            class="pl-cell__input"
                            placeholder="Name or email"
                            prop:value=move || query.get()
                            on:input=move |e| {
                                active.set(0);
                                query.set(event_target_value(&e))
                            }
                            on:keydown=move |e| {
                                let list = items.get_untracked();
                                if e.key() == "Escape" {
                                    focused.set(false);
                                } else if search_keydown(&e, list.len(), active, |i| select(list[i].id.clone())) {
                                    e.prevent_default();
                                }
                            }
                        />
                    }
                    .into_any()
                } else if assignee.with(String::is_empty) {
                    hover.get().then(|| view! { <span class="pl-avatar-empty"><TeammateAvatar teammate_id="" /></span> }).into_any()
                } else {
                    view! {
                        <span class="pl-cell__assignee">
                            <TeammateAvatar teammate_id=Signal::derive(move || assignee.get()) />
                            <span class="pl-truncate">{move || teammate_name(&g, &es, &assignee.get())}</span>
                        </span>
                        {move || hover.get().then(|| view! {
                            <span
                                class="pl-cell__reset"
                                role="button"
                                aria-label="Remove assignee"
                                on:click=move |e| {
                                    e.stop_propagation();
                                    cmd.unassign(&id.get_value());
                                }
                            >
                                <Icon icon=IconName::X size=IconSize::Sm color="fg.muted" class="pl-clickable-light" />
                            </span>
                        })}
                    }
                    .into_any()
                }
            }}
            <SearchList
                anchor=root
                open=focused
                items=items
                active=active
                footer=footer
                on_select=Callback::new(select)
            />
        </div>
    }
}

/// Due date cell: date picker popover; calendar icon on hover; ✕ clears.
#[component]
pub fn DueDateCell(task_id: String, #[prop(into)] width: Signal<String>) -> impl IntoView {
    let ctx = use_view();
    let (es, cmd) = (ctx.es, ctx.cmd);
    let id = StoredValue::new(task_id);
    let due = Memo::new(move |_| {
        es.tasks
            .with(&id.get_value(), |t| t.map(|t| t.due_date.clone()))
            .unwrap_or_default()
    });
    let hover = RwSignal::new(false);
    let open = RwSignal::new(false);
    view! {
        <div
            class="pl-cell pl-cell--hover"
            data-focused=move || open.get().then_some("")
            style=cell_style(width, 120.0, 280.0)
            on:pointerenter=move |_| hover.set(true)
            on:pointerleave=move |_| hover.set(false)
        >
            <DueDatePopover
                due=due
                open=open
                class="pl-cell__fill"
                on_change=Callback::new(move |d| cmd.set_due_date(&id.get_value(), d))
            >
                <span class="pl-cell__fill">
                    {move || (hover.get() && due.with(String::is_empty)).then(|| view! {
                        <Icon icon=IconName::CalendarAlt color="fg.muted" class="pl-clickable-light" />
                    })}
                    <DueDateText due=due />
                    {move || (hover.get() && !due.with(String::is_empty)).then(|| view! {
                        <span
                            class="pl-cell__reset"
                            role="button"
                            aria-label="Clear due date"
                            on:click=move |e| {
                                e.stop_propagation();
                                cmd.set_due_date(&id.get_value(), None);
                            }
                        >
                            <Icon icon=IconName::X size=IconSize::Sm color="fg.muted" class="pl-clickable-light" />
                        </span>
                    })}
                </span>
            </DueDatePopover>
        </div>
    }
}

/// Projects cell: project chips; click to add/remove projects.
#[component]
pub fn ProjectsCell(task_id: String, #[prop(into)] width: Signal<String>) -> impl IntoView {
    let ctx = use_view();
    let (es, g, cmd) = (ctx.es, ctx.g, ctx.cmd);
    let id = StoredValue::new(task_id);
    let rows = Memo::new(move |_| {
        let tid = id.get_value();
        es.project_tasks
            .all()
            .into_iter()
            .filter(|p| p.task_id == tid)
            .map(|p| (p.id, p.project_id))
            .collect::<Vec<_>>()
    });
    let focused = RwSignal::new(false);
    let query = RwSignal::new(String::new());
    let active = RwSignal::new(0usize);
    let root = NodeRef::<html::Div>::new();
    use_click_outside(root, focused.into(), move || {
        focused.set(false);
        query.set(String::new());
    });
    let items = Memo::new(move |_| {
        let q = query.get().to_lowercase();
        let have: Vec<String> = rows.get().into_iter().map(|(_, p)| p).collect();
        g.projects
            .all()
            .into_iter()
            .filter(|p| !have.contains(&p.id) && p.name.to_lowercase().contains(&q))
            .map(|p| SearchItem {
                id: p.id.clone(),
                label: p.name.clone(),
                leading: SearchLeading::Color(crate::components::ui::token(
                    &g.project_color(&p.id),
                )),
                detail: String::new(),
            })
            .collect::<Vec<_>>()
    });
    let select = move |pid: String| {
        cmd.add_project(&id.get_value(), pid);
        query.set(String::new());
        focused.set(false);
    };
    view! {
        <div
            class="pl-cell pl-cell--hover"
            data-focused=move || focused.get().then_some("")
            style=cell_style(width, 120.0, 280.0)
            on:click=move |_| focused.set(true)
        >
            <Show when=move || !focused.get()>
                <div class="pl-cell__chips">
                    <For each=move || rows.get() key=|r| r.0.clone() let:r>
                        <ProjectChip project_id=r.1 />
                    </For>
                </div>
            </Show>
            <Show when=move || focused.get()>
                <div node_ref=root class="pl-cell-editor" on:click=|e| e.stop_propagation()>
                    <For each=move || rows.get() key=|r| r.0.clone() let:r>
                        {
                            let ptid = r.0.clone();
                            view! { <ProjectChip project_id=r.1 on_delete=Callback::new(move |_| cmd.remove_project_task(&ptid)) /> }
                        }
                    </For>
                    {
                        let input_ref = NodeRef::<html::Input>::new();
                        Effect::new(move |_| focus_later(input_ref.get().map(|e| e.unchecked_into())));
                        view! {
                            <input
                                node_ref=input_ref
                                class="pl-cell-editor__input"
                                prop:value=move || query.get()
                                on:input=move |e| {
                                    active.set(0);
                                    query.set(event_target_value(&e))
                                }
                                on:keydown=move |e| {
                                    let list = items.get_untracked();
                                    if e.key() == "Escape" {
                                        focused.set(false);
                                    } else if search_keydown(&e, list.len(), active, |i| select(list[i].id.clone())) {
                                        e.prevent_default();
                                    }
                                }
                            />
                        }
                    }
                </div>
            </Show>
            <SearchList
                anchor=root
                open=Signal::derive(move || focused.get() && !query.with(String::is_empty))
                items=items
                active=active
                on_select=Callback::new(select)
            />
        </div>
    }
}

#[derive(Deserialize)]
struct TagsData {
    tags: Connection<TagRes>,
}

/// Tags cell: tag chips; click to add (search workspace tags) or remove.
#[component]
pub fn TagsCell(task_id: String, #[prop(into)] width: Signal<String>) -> impl IntoView {
    let ctx = use_view();
    let (es, g, cmd) = (ctx.es, ctx.g, ctx.cmd);
    let id = StoredValue::new(task_id);
    let rows = Memo::new(move |_| {
        let tid = id.get_value();
        es.task_tags
            .all()
            .into_iter()
            .filter(|t| t.task_id == tid)
            .map(|t| t.id)
            .collect::<Vec<_>>()
    });
    let focused = RwSignal::new(false);
    let query = RwSignal::new(String::new());
    let active = RwSignal::new(0usize);
    let results = RwSignal::new(Vec::<SearchItem>::new());
    let root = NodeRef::<html::Div>::new();
    use_click_outside(root, focused.into(), move || {
        focused.set(false);
        query.set(String::new());
    });
    // Tag search: debounced `nameContainsFold` query.
    let timer = StoredValue::new(None::<TimeoutHandle>);
    Effect::new(move |_| {
        let q = query.get();
        if q.is_empty() {
            return;
        }
        if let Some(h) = timer.try_update_value(Option::take).flatten() {
            h.clear();
        }
        let ws = g.workspace_id().unwrap_or_default();
        let h = set_timeout_with_handle(
            move || {
                spawn_local(async move {
                    if let Ok(d) = gql::<TagsData>(q::TAGS, json!({ "first": 10, "where": { "nameContainsFold": q, "workspaceID": ws } })).await {
                        let tags = d.tags.into_nodes();
                        let items = tags
                            .iter()
                            .map(|t| SearchItem {
                                id: t.id.clone(),
                                label: t.name.clone(),
                                leading: SearchLeading::None,
                                detail: String::new(),
                            })
                            .collect();
                        for t in tags {
                            normalize_tag(&es, t);
                        }
                        results.try_set(items);
                    }
                });
            },
            Duration::from_millis(300),
        );
        if let Ok(h) = h {
            timer.set_value(Some(h));
        }
    });
    let select = move |tag_id: String| {
        cmd.add_tag(&id.get_value(), tag_id);
        query.set(String::new());
        focused.set(false);
    };
    let footer = Signal::derive(move || format!("Create tag for '{}'", query.get()));
    view! {
        <div
            class="pl-cell pl-cell--hover"
            data-focused=move || focused.get().then_some("")
            style=cell_style(width, 120.0, 280.0)
            on:click=move |_| focused.set(true)
        >
            <Show when=move || !focused.get()>
                <div class="pl-cell__chips">
                    <For each=move || rows.get() key=|r| r.clone() let:r>
                        <TagChip task_tag_id=r />
                    </For>
                </div>
            </Show>
            <Show when=move || focused.get()>
                <div node_ref=root class="pl-cell-editor pl-cell-editor--end" on:click=|e| e.stop_propagation()>
                    <For each=move || rows.get() key=|r| r.clone() let:r>
                        <TagChip task_tag_id=r on_delete=Callback::new(move |ttid: String| cmd.remove_tag(&ttid)) />
                    </For>
                    {
                        let input_ref = NodeRef::<html::Input>::new();
                        Effect::new(move |_| focus_later(input_ref.get().map(|e| e.unchecked_into())));
                        view! {
                            <input
                                node_ref=input_ref
                                class="pl-cell-editor__input"
                                prop:value=move || query.get()
                                on:input=move |e| {
                                    active.set(0);
                                    query.set(event_target_value(&e))
                                }
                                on:keydown=move |e| {
                                    let list = results.get_untracked();
                                    if e.key() == "Escape" {
                                        focused.set(false);
                                    } else if search_keydown(&e, list.len(), active, |i| select(list[i].id.clone())) {
                                        e.prevent_default();
                                    }
                                }
                            />
                        }
                    }
                </div>
            </Show>
            <SearchList
                anchor=root
                open=Signal::derive(move || focused.get() && !query.with(String::is_empty))
                items=results
                active=active
                footer=footer
                on_select=Callback::new(select)
            />
        </div>
    }
}

/// Priority cell: priority chip; menu of priorities.
#[component]
pub fn PriorityCell(task_id: String, #[prop(into)] width: Signal<String>) -> impl IntoView {
    let ctx = use_view();
    let (es, cmd) = (ctx.es, ctx.cmd);
    let id = StoredValue::new(task_id);
    let pid = Memo::new(move |_| {
        es.tasks
            .with(&id.get_value(), |t| t.map(|t| t.task_priority_id.clone()))
            .unwrap_or_default()
    });
    let hover = RwSignal::new(false);
    let open = RwSignal::new(false);
    view! {
        <div
            class="pl-cell pl-cell--hover"
            data-focused=move || open.get().then_some("")
            style=cell_style(width, 120.0, 280.0)
            on:pointerenter=move |_| hover.set(true)
            on:pointerleave=move |_| hover.set(false)
        >
            <Menu placement=Placement::BottomEnd open=open trigger_class="pl-cell__fill">
                <MenuTrigger slot>
                    <span class="pl-cell__fill">
                        <PriorityChip priority_id=pid />
                        {move || (hover.get() && pid.with(String::is_empty)).then(|| view! {
                            <Icon icon=IconName::ChevronDown size=IconSize::Sm color="fg.muted" style="margin-left:auto" />
                        })}
                    </span>
                </MenuTrigger>
                {move || {
                    let mut ps = es.task_priorities.all();
                    ps.sort_by_key(|p| std::cmp::Reverse(priority_rank(&p.name)));
                    ps.into_iter()
                        .map(|p| {
                            let selected = p.id == pid.get();
                            let pid2 = p.id.clone();
                            view! {
                                <MenuItem on_select=Callback::new(move |_| cmd.set_priority(&id.get_value(), Some(pid2.clone()))) class="pl-menu-item--radio">
                                    <span class="pl-menu-item__text">{p.name.clone()}</span>
                                    <span class="pl-menu-item__indicator" style=if selected { "" } else { "visibility:hidden" }>
                                        <Icon icon=IconName::Check size=IconSize::Sm inherit=true />
                                    </span>
                                </MenuItem>
                            }
                        })
                        .collect_view()
                }}
            </Menu>
        </div>
    }
}
