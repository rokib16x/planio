//! Small task components shared by the views: chips, check icon, due date and
//! like button.

use chrono::NaiveDate;
use leptos::{ev, html, leptos_dom::helpers::request_animation_frame, portal::Portal, prelude::*};
use wasm_bindgen::JsCast;

use super::{commands::TaskCommands, dates};
use crate::{
    components::ui::{
        Avatar, AvatarSize, Button, ButtonSize, ButtonVariant, ColorBox, ColorBoxSize, DatePicker,
        Icon, IconName, IconSize, Placement, Popover, PopoverTrigger, Tooltip, TooltipSize,
        popover::use_popover, token,
    },
    state::{
        entities::{EntityState, OrderKey},
        global::GlobalState,
    },
};

/// Check icon: circle check that turns teal when done.
#[component]
pub fn CheckIcon(
    #[prop(into)] completed: Signal<bool>,
    #[prop(into, optional)] transitioning: Signal<bool>,
    #[prop(into)] on_toggle: Callback<ev::MouseEvent>,
    #[prop(into, optional)] class: String,
    #[prop(into, optional)] style: String,
) -> impl IntoView {
    view! {
        <span
            class=format!("pl-check-icon {class}")
            style=style
            role="checkbox"
            tabindex="0"
            aria-label="Mark complete"
            aria-checked=move || completed.get().to_string()
            data-completed=move || completed.get().then_some("")
            data-transitioning=move || transitioning.get().then_some("")
            on:click=move |e| on_toggle.run(e)
            on:pointerdown=|e| e.stop_propagation()
            on:keydown=move |e: ev::KeyboardEvent| {
                if e.key() == "Enter" || e.key() == " " {
                    e.prevent_default();
                    if let Ok(m) = ev::MouseEvent::new("click") {
                        on_toggle.run(m);
                    }
                }
            }
        >
            {move || {
                let filled = completed.get() && !transitioning.get();
                view! {
                    <Icon icon=if filled { IconName::CheckCircleFilled } else { IconName::CheckCircle } inherit=true />
                }
            }}
        </span>
    }
}

/// Due date: formatted due date, red when overdue.
#[component]
pub fn DueDateText(
    #[prop(into)] due: Signal<String>,
    #[prop(into, optional)] class: String,
) -> impl IntoView {
    view! {
        <span
            class=format!("pl-due-date {class}")
            data-overdue=move || due.with(|d| dates::is_overdue(d)).then_some("")
        >
            {move || due.with(|d| dates::format_due_date(d))}
        </span>
    }
}

/// Priority sort rank (High first).
pub fn priority_rank(name: &str) -> u8 {
    match name.to_ascii_lowercase().as_str() {
        "high" => 0,
        "medium" => 1,
        "low" => 2,
        _ => 3,
    }
}

/// A color id from the shared `colors` store as CSS.
pub fn color_css(es: &EntityState, color_id: &str) -> String {
    let c = es
        .colors
        .with(color_id, |c| c.map(|c| c.color.clone()))
        .unwrap_or_default();
    if c.is_empty() {
        "var(--colors-gray-300)".into()
    } else {
        token(&c)
    }
}

/// Priority chip.
#[component]
pub fn PriorityChip(#[prop(into)] priority_id: Signal<String>) -> impl IntoView {
    let es = expect_context::<EntityState>();
    move || {
        let id = priority_id.get();
        if id.is_empty() {
            return None;
        }
        let (name, color_id) = es
            .task_priorities
            .with(&id, |p| p.map(|p| (p.name.clone(), p.color_id.clone())))?;
        Some(view! {
            <span class="pl-badge pl-badge--solid pl-badge--xs pl-priority-chip" style=format!("background:{}", color_css(&es, &color_id))>
                {name}
            </span>
        })
    }
}

/// Project chip (button variant).
#[component]
pub fn ProjectChip(
    #[prop(into)] project_id: String,
    #[prop(into, optional)] on_delete: Option<Callback<()>>,
) -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let pid = project_id.clone();
    let name = move || {
        g.projects
            .with(&pid, |p| p.map(|p| p.name.clone()))
            .unwrap_or_default()
    };
    let pid2 = project_id.clone();
    let color = Signal::derive(move || g.project_color(&pid2));
    view! {
        <span class="pl-project-chip">
            <ColorBox size=ColorBoxSize::Xs color=color />
            <span class="pl-project-chip__name">{name}</span>
            {on_delete.map(|cb| {
                view! {
                    <span
                        class="pl-chip-delete pl-clickable-light"
                        role="button"
                        aria-label="Remove"
                        on:click=move |e| {
                            e.stop_propagation();
                            cb.run(());
                        }
                    >
                        <Icon icon=IconName::X size=IconSize::Sm color="fg.muted" />
                    </span>
                }
            })}
        </span>
    }
}

/// Tag chip (`button` and `icon` variants).
#[component]
pub fn TagChip(
    #[prop(into)] task_tag_id: String,
    #[prop(optional)] icon_only: bool,
    #[prop(into, optional)] on_delete: Option<Callback<String>>,
) -> impl IntoView {
    let es = expect_context::<EntityState>();
    let id = task_tag_id.clone();
    let tag = Memo::new(move |_| {
        let tag_id = es
            .task_tags
            .with(&id, |t| t.map(|t| t.tag_id.clone()))
            .unwrap_or_default();
        es.tags
            .with(&tag_id, |t| t.map(|t| (t.name.clone(), t.color_id.clone())))
            .unwrap_or_default()
    });
    let bg = move || color_css(&es, &tag.get().1);
    if icon_only {
        return view! {
            <Tooltip content=Signal::derive(move || tag.get().0) open_delay=500>
                <span class="pl-tag-icon" style=move || format!("color:{}", bg())>
                    <Icon icon=IconName::Tag size=IconSize::Sm inherit=true />
                </span>
            </Tooltip>
        }
        .into_any();
    }
    view! {
        <span class="pl-tag-chip" style=move || format!("background:{}", bg())>
            <span class="pl-tag-chip__name">{move || tag.get().0}</span>
            {on_delete.map(|cb| {
                let id = task_tag_id.clone();
                view! {
                    <span
                        class="pl-chip-delete pl-clickable-light"
                        role="button"
                        aria-label="Remove tag"
                        on:click=move |e| {
                            e.stop_propagation();
                            cb.run(id.clone());
                        }
                    >
                        <Icon icon=IconName::X size=IconSize::Sm color="fg.muted" />
                    </span>
                }
            })}
        </span>
    }
    .into_any()
}

/// The teammate's avatar (empty person when unknown).
#[component]
pub fn TeammateAvatar(
    #[prop(into)] teammate_id: Signal<String>,
    #[prop(optional)] size: Option<AvatarSize>,
    #[prop(into, optional)] class: String,
) -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let es = expect_context::<EntityState>();
    let info = Memo::new(move |_| {
        let id = teammate_id.get();
        g.teammates
            .with(&id, |t| t.map(|t| (t.name.clone(), t.image.clone())))
            .or_else(|| {
                es.teammates
                    .with(&id, |t| t.map(|t| (t.name.clone(), t.image.clone())))
            })
            .unwrap_or_default()
    });
    view! {
        <Avatar
            name=Signal::derive(move || info.get().0)
            src=Signal::derive(move || info.get().1)
            size=size.unwrap_or(AvatarSize::Xs)
            class=class
        />
    }
}

/// Teammate name by id.
pub fn teammate_name(g: &GlobalState, es: &EntityState, id: &str) -> String {
    g.teammates
        .with(id, |t| t.map(|t| t.name.clone()))
        .or_else(|| es.teammates.with(id, |t| t.map(|t| t.name.clone())))
        .unwrap_or_default()
}

/// Like button: count + filled thumb when liked, outline otherwise.
#[component]
pub fn LikeButton(
    #[prop(into)] task_id: String,
    #[prop(into)] show: Signal<bool>,
) -> impl IntoView {
    let cmd = TaskCommands::new();
    let es = cmd.es;
    let g = cmd.g;
    let id = task_id.clone();
    let likes = Memo::new(move |_| {
        es.task_likes
            .all()
            .into_iter()
            .filter(|l| l.task_id == id)
            .map(|l| l.teammate_id)
            .collect::<Vec<_>>()
    });
    let label = Signal::derive(move || {
        let me = g.me_id().unwrap_or_default();
        let ids = likes.get();
        let mut names: Vec<String> = ids
            .iter()
            .filter(|i| **i == me)
            .map(|_| "You".to_owned())
            .collect();
        names.extend(
            ids.iter()
                .filter(|i| **i != me)
                .map(|i| teammate_name(&g, &es, i)),
        );
        if names.len() > 2 {
            names.truncate(2);
            names.push("others".into());
        }
        format!("{} liked this", names.join(" and "))
    });
    let id = task_id.clone();
    move || {
        (show.get() || !likes.with(Vec::is_empty)).then(|| {
            let id = id.clone();
            let n = likes.with(Vec::len);
            view! {
                <button
                    type="button"
                    class="pl-button pl-button--ghost pl-button--xs pl-icon-button pl-task-meta-button"
                    aria-label="Like this"
                    on:click=move |e| {
                        e.stop_propagation();
                        cmd.toggle_like(&id);
                    }
                >
                    {if n > 0 {
                        view! {
                            <Tooltip content=label size=TooltipSize::Sm open_delay=300>
                                <span class="pl-task-meta pl-task-meta--primary">
                                    <span>{n}</span>
                                    <Icon icon=IconName::FillLike inherit=true />
                                </span>
                            </Tooltip>
                        }
                        .into_any()
                    } else {
                        view! { <Icon icon=IconName::OutlineLike color="fg.muted" /> }.into_any()
                    }}
                </button>
            }
        })
    }
}

/// A "N + icon" counter that opens the task (feeds / subtasks).
#[component]
pub fn MetaCount(
    #[prop(into)] count: Signal<usize>,
    icon: IconName,
    #[prop(into)] label: String,
    #[prop(into)] on_click: Callback<()>,
) -> impl IntoView {
    let label = StoredValue::new(label);
    move || {
        (count.get() > 0).then(|| {
            view! {
                <button
                    type="button"
                    class="pl-button pl-button--ghost pl-button--xs pl-icon-button pl-task-meta-button"
                    aria-label=label.get_value()
                    on:click=move |e| {
                        e.stop_propagation();
                        on_click.run(());
                    }
                >
                    <span class="pl-task-meta pl-task-meta--primary">
                        <span>{count.get()}</span>
                        <Icon icon=icon inherit=true />
                    </span>
                </button>
            }
        })
    }
}

/// Number of feeds of a task except the first one (the description).
pub fn feed_count(es: &EntityState, task_id: &str) -> usize {
    es.task_feeds
        .all()
        .iter()
        .filter(|f| f.task_id == task_id && !f.is_first)
        .count()
}

/// Subtask ids of a task, in their manual order.
pub fn subtask_ids(es: &EntityState, task_id: &str) -> Vec<String> {
    let mut v: Vec<(OrderKey, String)> = es
        .tasks
        .all()
        .into_iter()
        .filter(|t| t.task_parent_id == task_id)
        .map(|t| (OrderKey::new(t.position, &t.created_at), t.id))
        .collect();
    v.sort_by(|a, b| a.0.order(&b.0).then_with(|| a.1.cmp(&b.1)));
    v.into_iter().map(|(_, id)| id).collect()
}

/// Due date popover: a date picker in a popover with a "Clear" button.
#[component]
pub fn DueDatePopover(
    #[prop(into)] due: Signal<String>,
    #[prop(into)] on_change: Callback<Option<NaiveDate>>,
    #[prop(optional)] open: Option<RwSignal<bool>>,
    #[prop(optional)] placement: Option<Placement>,
    #[prop(into, optional)] class: String,
    children: Children,
) -> impl IntoView {
    let open = open.unwrap_or_else(|| RwSignal::new(false));
    let value = Signal::derive(move || due.with(|d| dates::local_date(d)));
    view! {
        <Popover open=open placement=placement.unwrap_or(Placement::BottomStart) auto_width=true content_class="pl-due-popover">
            <PopoverTrigger slot>
                <span class=format!("pl-due-trigger {class}")>{children()}</span>
            </PopoverTrigger>
            {move || {
                let pop = use_popover();
                let close = move || {
                    if let Some(p) = pop {
                        p.open.set(false);
                    }
                };
                view! {
                    <div class="pl-due-popover__body" on:click=|e| e.stop_propagation()>
                        <DatePicker
                            value=value
                            on_change=Callback::new(move |d| {
                                on_change.run(d);
                                close();
                            })
                        />
                        <div class="pl-separator" style="margin-top:var(--spacing-3)"></div>
                        <div class="pl-flex" style="padding-top:var(--spacing-2)">
                            <Button
                                variant=ButtonVariant::Ghost
                                size=ButtonSize::Sm
                                style="margin-left:auto"
                                on:click=move |_| {
                                    on_change.run(None);
                                    close();
                                }
                            >
                                "Clear"
                            </Button>
                        </div>
                    </div>
                }
            }}
        </Popover>
    }
}

/// An item of a [`SearchList`].
#[derive(Clone, PartialEq)]
pub struct SearchItem {
    pub id: String,
    pub label: String,
    /// Avatar teammate id / color css, rendered at the left.
    pub leading: SearchLeading,
    pub detail: String,
}

#[derive(Clone, PartialEq)]
pub enum SearchLeading {
    None,
    Teammate(String),
    Color(String),
}

/// Search menu: a floating result list anchored under `anchor`,
/// navigable with ArrowUp/ArrowDown/Enter from the input that owns `key_events`.
#[component]
pub fn SearchList(
    anchor: NodeRef<html::Div>,
    #[prop(into)] open: Signal<bool>,
    #[prop(into)] items: Signal<Vec<SearchItem>>,
    #[prop(into)] on_select: Callback<String>,
    /// Footer text (e.g. "Invite teammates via email").
    #[prop(into, optional)]
    footer: Signal<String>,
    /// Highlighted index (shared with the input's key handler).
    active: RwSignal<usize>,
) -> impl IntoView {
    let pos = RwSignal::new(String::new());
    Effect::new(move |_| {
        if open.get()
            && let Some(el) = anchor.get()
        {
            let r = el.get_bounding_client_rect();
            pos.set(format!(
                "left:{}px;top:{}px;min-width:{}px",
                r.left(),
                r.bottom() + 4.0,
                r.width().max(240.0)
            ));
        }
    });
    view! {
        <Show when=move || open.get()>
            <Portal>
                <div class="pl-search-list" style=move || pos.get() data-pl-layer="search" on:pointerdown=|e| e.prevent_default()>
                    <For
                        each=move || items.get().into_iter().enumerate()
                        key=|(i, it)| (*i, it.id.clone())
                        let:entry
                    >
                        {
                            let (i, it) = entry;
                            let id = it.id.clone();
                            view! {
                                <div
                                    class="pl-search-list__item"
                                    data-active=move || (active.get() == i).then_some("")
                                    on:pointerenter=move |_| active.set(i)
                                    on:click=move |e| {
                                        e.stop_propagation();
                                        on_select.run(id.clone());
                                    }
                                >
                                    {match it.leading.clone() {
                                        SearchLeading::Teammate(t) => view! { <TeammateAvatar teammate_id=t /> }.into_any(),
                                        SearchLeading::Color(c) => view! { <span class="pl-search-list__swatch" style=format!("background:{c}")></span> }.into_any(),
                                        SearchLeading::None => ().into_any(),
                                    }}
                                    <span class="pl-search-list__label">{it.label.clone()}</span>
                                    <span class="pl-search-list__detail">{it.detail.clone()}</span>
                                </div>
                            }
                        }
                    </For>
                    <Show when=move || !footer.with(String::is_empty)>
                        <div class="pl-separator"></div>
                        <div class="pl-search-list__item pl-search-list__footer">
                            <Icon icon=IconName::Plus color="primary" />
                            <span>{move || footer.get()}</span>
                        </div>
                    </Show>
                </div>
            </Portal>
        </Show>
    }
}

/// Key handling for an input that drives a [`SearchList`]. Returns true when handled.
pub fn search_keydown(
    e: &ev::KeyboardEvent,
    len: usize,
    active: RwSignal<usize>,
    select: impl FnOnce(usize),
) -> bool {
    match e.key().as_str() {
        "ArrowDown" if len > 0 => {
            active.update(|a| *a = (*a + 1) % len);
            true
        }
        "ArrowUp" if len > 0 => {
            active.update(|a| *a = (*a + len - 1) % len);
            true
        }
        "Enter" if len > 0 => {
            select(active.get_untracked().min(len - 1));
            true
        }
        _ => false,
    }
}

/// Focus an element on the next frame.
pub fn focus_later(el: Option<web_sys::HtmlElement>) {
    if let Some(el) = el {
        request_animation_frame(move || {
            let _ = el.focus();
        });
    }
}

/// True when `ev`'s target is inside an element matching `selector`.
pub fn target_within(ev: &web_sys::Event, selector: &str) -> bool {
    ev.target()
        .and_then(|t| t.dyn_into::<web_sys::Element>().ok())
        .and_then(|el| el.closest(selector).ok().flatten())
        .is_some()
}
