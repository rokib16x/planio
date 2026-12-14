//! Board view: one column per section with task cards.
//! Cards can be dragged within and between columns (sections).

use std::time::Duration;

use leptos::{ev, prelude::*};
use leptos_router::hooks::use_navigate;
use wasm_bindgen::JsCast;

use super::{
    cells::NameField,
    ctx::{completed, use_view},
    dnd::{self, Dnd, DragGhost},
    header::{
        CustomizeButton, CustomizeDrawer, DeleteSectionDialog, IncompleteTasksMenu, SortMenu,
    },
    list::{SectionName, use_selected_task},
};
use crate::{
    components::ui::{
        Button, ButtonSize, ButtonVariant, Icon, IconButton, IconName, IconSize, Menu, MenuItem,
        MenuSeparator, MenuSub, MenuTrigger, Placement, Popover, PopoverTrigger, Skeleton, Tooltip,
        TooltipSize,
    },
    features::task::components::*,
};

#[derive(Clone, Copy)]
struct BoardDnd {
    dnd: Dnd,
    on_drop: Callback<dnd::Drop>,
}

#[component]
pub fn BoardView() -> impl IntoView {
    let ctx = use_view();
    let dnd = Dnd::new();
    // Grouped by a field, a drop sets the field; else it moves between sections.
    let on_drop = Callback::new(move |d: dnd::Drop| {
        if ctx.group_by.with_untracked(Option::is_some) {
            let key = if d.container == NO_VALUE {
                String::new()
            } else {
                d.container.clone()
            };
            ctx.set_task_group(&d.id, &key);
        } else {
            ctx.move_task_to(&d.id, &d.container, d.index)
        }
    });
    provide_context(BoardDnd { dnd, on_drop });
    view! {
        <div class="pl-tasks-board" data-testid="TasksBoard">
            <div class="pl-tasks-header pl-tasks-header--board">
                <div class="pl-tasks-header__right" style="margin-left:auto">
                                        <crate::features::onboarding::BundleGate bundle=planio_core::models::features::Bundle::Fields><crate::features::fields::SavedViewsSwitcher project_id=Signal::derive(move || ctx.project_id().unwrap_or_default()) /></crate::features::onboarding::BundleGate>
                    <IncompleteTasksMenu />
                    <crate::features::onboarding::BundleGate bundle=planio_core::models::features::Bundle::Fields><crate::features::fields::FilterMenu /></crate::features::onboarding::BundleGate>
                    <SortMenu project_sortable=false />
                    <crate::features::onboarding::BundleGate bundle=planio_core::models::features::Bundle::Fields><crate::features::fields::GroupMenu /></crate::features::onboarding::BundleGate>
                    <CustomizeButton />
                </div>
            </div>
            {move || {
                if !ctx.loaded.get() || ctx.content_loading.get() {
                    return view! { <BoardSkeleton /> }.into_any();
                }
                if ctx.group_by.with(Option::is_some) {
                    return view! {
                        <div class="pl-tasks-board__content" data-dnd-scroll="x">
                            <div class="pl-tasks-board__list">
                                <For each=move || ctx.field_groups() key=|g| (g.key.clone(), g.label.clone()) let:group>
                                    <FieldColumn group=group />
                                </For>
                            </div>
                        </div>
                    }
                    .into_any();
                }
                view! {
                    <div class="pl-tasks-board__content" data-dnd-scroll="x">
                        <div class="pl-tasks-board__list">
                            <For each=move || ctx.section_ids() key=|id| id.clone() let:id>
                                <BoardColumn section_id=id />
                            </For>
                            <div class="pl-board-add-section">
                                <Button variant=ButtonVariant::Ghost size=ButtonSize::Sm on:click=move |_| ctx.add_section()>
                                    <Icon icon=IconName::Plus />
                                    "Add section"
                                </Button>
                            </div>
                        </div>
                    </div>
                }
                .into_any()
            }}
        </div>
        <CustomizeDrawer board=true />
        <DeleteSectionDialog />
        <DragGhost dnd=dnd />
        <crate::features::onboarding::BundleGate bundle=planio_core::models::features::Bundle::Fields><crate::features::fields::BulkActionBar /></crate::features::onboarding::BundleGate>
    }
}

/// The dnd container id of the "No value" column.
const NO_VALUE: &str = "__none";

/// A board column of a group-by field value; dropping a card sets the value.
#[component]
fn FieldColumn(group: super::FieldGroup) -> impl IntoView {
    let ctx = use_view();
    let bd = expect_context::<BoardDnd>();
    let key = StoredValue::new(group.key.clone());
    let container = if group.key.is_empty() {
        NO_VALUE.to_owned()
    } else {
        group.key.clone()
    };
    let cid = StoredValue::new(container.clone());
    let ids = Memo::new(move |_| ctx.task_ids_in_group(&key.get_value()));
    let entries = move || {
        let ids = ids.get();
        let dragged = bd.dnd.active.with(|a| {
            a.as_ref()
                .filter(|a| a.kind == dnd::CARD)
                .map(|a| a.id.clone())
        });
        match bd.dnd.placeholder_in(dnd::CARD, &cid.get_value()) {
            None => ids.into_iter().map(Entry::Card).collect::<Vec<_>>(),
            Some(p) => {
                let mut v: Vec<Entry> = ids
                    .iter()
                    .filter(|i| Some(*i) != dragged.as_ref())
                    .cloned()
                    .map(Entry::Card)
                    .collect();
                v.insert(p.min(v.len()), Entry::Placeholder);
                if let Some(d) = dragged
                    && ids.contains(&d)
                {
                    v.push(Entry::Card(d));
                }
                v
            }
        }
    };
    view! {
        <div class="pl-board-column pl-board-column--field">
            <div class="pl-board-column__header">
                {match group.color.clone() {
                    Some(c) => view! { <span class="pl-field-chip" data-color=c>{group.label.clone()}</span> }.into_any(),
                    None => view! { <span class="pl-task-section__name">{group.label.clone()}</span> }.into_any(),
                }}
                <span class="pl-field-group__count">{move || ids.with(Vec::len)}</span>
            </div>
            <div class="pl-board-column__cards" data-dnd-container=dnd::CARD data-dnd-id=container data-dnd-scroll="">
                <For
                    each=entries
                    key=|e| match e {
                        Entry::Card(id) => id.clone(),
                        Entry::Placeholder => "__placeholder".into(),
                    }
                    let:e
                >
                    {match e {
                        Entry::Card(id) => view! { <BoardCard task_id=id /> }.into_any(),
                        Entry::Placeholder => view! { <div class="pl-dnd-placeholder pl-dnd-placeholder--card"></div> }.into_any(),
                    }}
                </For>
            </div>
        </div>
    }
}

/// The fields chosen for cards ("Card fields" in Customize), with values.
#[component]
fn CardFields(task_id: String) -> impl IntoView {
    let ctx = use_view();
    let tid = StoredValue::new(task_id);
    let shown = move || {
        let key = ctx.scope_key();
        ctx.fx
            .scope_fields(&key)
            .into_iter()
            .filter(|s| s.board_visible)
            .filter_map(|s| {
                let def = ctx.fx.def(&s.field_id).filter(|d| !d.archived)?;
                let v = ctx
                    .fx
                    .value(&tid.get_value(), &s.field_id)
                    .filter(|v| !v.is_empty())?;
                Some((def, v))
            })
            .collect::<Vec<_>>()
    };
    move || {
        let list = shown();
        (!list.is_empty()).then(|| {
            view! {
                <div class="pl-board-card__fields">
                    {list.into_iter().map(|(def, v)| {
                        let (name, title) = (def.name.clone(), def.name.clone());
                        view! {
                        <span class="pl-board-card__field" title=title>
                            <span class="pl-board-card__field-name">{name}</span>
                            <crate::features::fields::FieldValueView def=def value=v />
                        </span>
                    }}).collect_view()}
                </div>
            }
        })
    }
}

#[component]
fn BoardSkeleton() -> impl IntoView {
    view! {
        <div class="pl-tasks-board__content">
            <div class="pl-tasks-board__list">
                {(0..3)
                    .map(|_| view! {
                        <div class="pl-board-column">
                            <div class="pl-board-column__header"><Skeleton h="16px" w="120px" /></div>
                            {(0..3).map(|_| view! { <div class="pl-board-card pl-board-card--skeleton"><Skeleton h="16px" w="70%" /></div> }).collect_view()}
                        </div>
                    })
                    .collect_view()}
            </div>
        </div>
    }
}

#[derive(Clone, PartialEq)]
enum Entry {
    Card(String),
    Placeholder,
}

#[component]
fn BoardColumn(section_id: String) -> impl IntoView {
    let ctx = use_view();
    let bd = expect_context::<BoardDnd>();
    let sid = StoredValue::new(section_id.clone());
    let editing = Signal::derive(move || ctx.new_sections.with(|s| s.contains(&sid.get_value())));
    let can_delete = Memo::new(move |_| ctx.can_delete_section(&sid.get_value()));
    let ids = Memo::new(move |_| ctx.task_ids_in_section(&sid.get_value()));
    let entries = move || {
        let ids = ids.get();
        let dragged = bd.dnd.active.with(|a| {
            a.as_ref()
                .filter(|a| a.kind == dnd::CARD)
                .map(|a| a.id.clone())
        });
        match bd.dnd.placeholder_in(dnd::CARD, &sid.get_value()) {
            None => ids.into_iter().map(Entry::Card).collect::<Vec<_>>(),
            Some(p) => {
                let mut v: Vec<Entry> = ids
                    .iter()
                    .filter(|i| Some(*i) != dragged.as_ref())
                    .cloned()
                    .map(Entry::Card)
                    .collect();
                v.insert(p.min(v.len()), Entry::Placeholder);
                if let Some(d) = dragged
                    && ids.contains(&d)
                {
                    v.push(Entry::Card(d));
                }
                v
            }
        }
    };
    let add = move || {
        ctx.add_task(&sid.get_value());
    };
    view! {
        <div class="pl-board-column tasks-board-list-section">
            <div class="pl-board-column__header">
                <SectionName section_id=section_id.clone() editing=editing board=true />
                <div class="pl-board-column__actions">
                    <Tooltip content="Add task" size=TooltipSize::Sm open_delay=500>
                        <IconButton label="Add task button" variant=ButtonVariant::Ghost size=ButtonSize::Sm on:click=move |_| add()>
                            <Icon icon=IconName::Plus color="fg.muted" />
                        </IconButton>
                    </Tooltip>
                    <Menu placement=Placement::BottomStart>
                        <MenuTrigger slot>
                            <IconButton label="More actions" variant=ButtonVariant::Ghost size=ButtonSize::Sm>
                                <Icon icon=IconName::DotsHorizontalRounded color="fg.muted" />
                            </IconButton>
                        </MenuTrigger>
                        <MenuItem on_select=Callback::new(move |_| ctx.new_sections.update(|s| { s.insert(sid.get_value()); }))>
                            "Rename section"
                        </MenuItem>
                        <MenuItem
                            class="pl-menu-item--alert"
                            disabled=Signal::derive(move || !can_delete.get().0)
                            on_select=Callback::new(move |_| ctx.request_delete_section(&sid.get_value()))
                        >
                            "Delete section"
                        </MenuItem>
                    </Menu>
                </div>
            </div>
            <div
                class="pl-board-column__cards"
                data-dnd-container=dnd::CARD
                data-dnd-id=section_id.clone()
                data-dnd-scroll=""
            >
                <For
                    each=entries
                    key=|e| match e {
                        Entry::Card(id) => id.clone(),
                        Entry::Placeholder => "__placeholder".into(),
                    }
                    let:e
                >
                    {match e {
                        Entry::Card(id) => view! { <BoardCard task_id=id /> }.into_any(),
                        Entry::Placeholder => view! { <div class="pl-dnd-placeholder pl-dnd-placeholder--card"></div> }.into_any(),
                    }}
                </For>
                {move || {
                    if ids.with(Vec::is_empty) {
                        view! {
                            <div class="pl-board-column__empty">
                                <Button variant=ButtonVariant::Ghost full_width=true class="pl-board-add-task" on:click=move |_| add()>
                                    <Icon icon=IconName::Plus />
                                    "Add task"
                                </Button>
                            </div>
                        }
                        .into_any()
                    } else {
                        view! {
                            <Button variant=ButtonVariant::Ghost class="pl-board-add-task" on:click=move |_| add()>
                                <Icon icon=IconName::Plus />
                                "Add task"
                            </Button>
                        }
                        .into_any()
                    }
                }}
            </div>
        </div>
    }
}

/// A task card on the board.
#[component]
fn BoardCard(task_id: String) -> impl IntoView {
    let ctx = use_view();
    let (es, g, cmd) = (ctx.es, ctx.g, ctx.cmd);
    let bd = expect_context::<BoardDnd>();
    let navigate = use_navigate();
    let selected = use_selected_task();
    let id = StoredValue::new(task_id.clone());
    let task = Memo::new(move |_| {
        es.tasks
            .with(&id.get_value(), |t| t.cloned())
            .unwrap_or_default()
    });
    let hover = RwSignal::new(false);
    let input_focused = RwSignal::new(false);
    let menu_open = RwSignal::new(false);
    let closing = RwSignal::new(false);
    let is_selected = move || selected.get().as_deref() == Some(id.get_value().as_str());
    // Other projects of the task (colored bars on top).
    let projects = Memo::new(move |_| {
        let current = ctx.project_id();
        let tid = id.get_value();
        es.project_tasks
            .all()
            .into_iter()
            .filter(|p| p.task_id == tid && Some(&p.project_id) != current.as_ref())
            .map(|p| p.project_id)
            .collect::<Vec<_>>()
    });
    let tags = Memo::new(move |_| {
        let tid = id.get_value();
        es.task_tags
            .all()
            .into_iter()
            .filter(|t| t.task_id == tid)
            .map(|t| t.id)
            .collect::<Vec<_>>()
    });
    let subtasks = Memo::new(move |_| subtask_ids(&es, &id.get_value()));
    let feeds = Signal::derive(move || feed_count(&es, &id.get_value()));
    let nav = navigate.clone();
    let open = Callback::new(move |_| nav(&ctx.task_path(&id.get_value()), Default::default()));

    // `onToggleDone`: collapse first when the task leaves the current filter.
    let toggle_done = move || {
        let t = task.get_untracked();
        let code = untrack(|| ctx.completed_code());
        let leaves = (code == completed::INCOMPLETE && !t.completed)
            || (code != completed::INCOMPLETE && code != completed::ALL && t.completed);
        if leaves {
            closing.set(true);
            set_timeout(
                move || {
                    cmd.set_completed(&id.get_value(), !t.completed);
                },
                Duration::from_millis(3000),
            );
        } else {
            cmd.set_completed(&id.get_value(), !t.completed);
        }
    };
    let on_pointer_down = move |e: ev::PointerEvent| {
        if target_within(
            e.as_ref(),
            "button, input, textarea, [role=button], [role=checkbox], .pl-menu-trigger, .pl-popover-trigger",
        ) {
            return;
        }
        let Some(el) = event_target::<web_sys::Element>(&e)
            .closest(".pl-board-card")
            .ok()
            .flatten()
        else {
            return;
        };
        bd.dnd.start(
            &e,
            dnd::CARD,
            id.get_value(),
            task.get_untracked().name,
            el,
            bd.on_drop,
        );
    };
    let nav = navigate.clone();
    let on_click = move |e: ev::MouseEvent| {
        e.stop_propagation();
        if bd.dnd.click_suppressed() || crate::features::task::commands::is_temp(&id.get_value()) {
            return;
        }
        // Cmd/Ctrl-click selects cards (bulk actions), Shift-click a range.
        if e.meta_key() || e.ctrl_key() {
            ctx.toggle_select(&id.get_value());
            return;
        }
        if e.shift_key() && ctx.selection.with_untracked(|s| !s.is_empty()) {
            ctx.select_range(&id.get_value());
            return;
        }
        nav(&ctx.task_path(&id.get_value()), Default::default());
    };
    let nav = navigate.clone();
    // Files dropped on the card are attached to its task; covers come from the media store.
    let file_drop = crate::features::media::drop::DropTarget::new();
    let media = crate::features::media::use_media();
    let cover = Signal::derive(move || media.and_then(|m| m.task_cover(&id.get_value())));
    // The picker's and the upload's callbacks run outside the reactive owner:
    // re-enter it (the attach flow and the cover reads context).
    // The card's owner (menu items are disposed when the menu closes).
    let card_owner = StoredValue::new(Owner::current());
    let set_cover_from_computer = move || {
        #[cfg(feature = "hydrate")]
        {
            let owner = card_owner.get_value();
            crate::features::media::js::pick_files(
                "image/png,image/jpeg,image/gif,image/webp",
                false,
                move |files| {
                    if files.is_empty() {
                        return;
                    }
                    let task_id = id.get_value();
                    let tid = task_id.clone();
                    let inner = owner.clone();
                    let run = move || {
                        crate::features::media::uploads::attach_files_to_task(
                            task_id,
                            files,
                            move |_, r| {
                                if let Ok(f) = r {
                                    let set = || {
                                        crate::features::media::links::set_task_cover(
                                            tid.clone(),
                                            Some(f.src.clone()),
                                        )
                                    };
                                    match &inner {
                                        Some(o) => o.with(set),
                                        None => set(),
                                    }
                                }
                            },
                        )
                    };
                    match &owner {
                        Some(o) => o.with(run),
                        None => run(),
                    }
                },
            );
        }
    };
    let set_cover_from_cloud = Callback::new(
        move |p: crate::features::media::store::AttachmentProvider| {
            let owner = card_owner.get_value();
            let run = move || {
                let toasts = crate::components::ui::use_toasts();
                crate::features::media::links::attach_from_picker(&p, id.get_value(), move |l| {
                    match l.image_src.clone() {
                        Some(src) => crate::features::media::links::set_task_cover(
                            l.task_id.clone(),
                            Some(src),
                        ),
                        None => {
                            toasts.info(
                                "The file is attached",
                                "It has no preview image to use as a cover.",
                            );
                        }
                    }
                });
            };
            match owner {
                Some(o) => o.with(run),
                None => run(),
            }
        },
    );
    view! {
        <div
            class="pl-board-card tasks-board-list-item"
            data-file-drop=move || file_drop.active.get().then_some("")
            on:dragenter=move |ev| file_drop.enter(&ev)
            on:dragover=move |ev| file_drop.over(&ev)
            on:dragleave=move |ev| file_drop.leave(&ev)
            on:drop=move |ev| {
                let files = file_drop.drop(&ev);
                if !files.is_empty() {
                    crate::features::media::uploads::attach_files_to_task(id.get_value(), files, |_, _| {});
                }
            }
            id=format!("{task_id}-tasks-board-list-item")
            class:pl-dnd-source=move || bd.dnd.is_dragging(dnd::CARD, &id.get_value())
            class:pl-board-card--closing=move || closing.get()
            data-completed=move || task.with(|t| t.completed).then_some("")
            data-selected=move || is_selected().then_some("")
            data-bulk-selected=move || ctx.is_selected(&id.get_value()).then_some("")
            data-dnd-item=dnd::CARD
            data-dnd-id=task_id.clone()
            on:pointerenter=move |_| hover.set(true)
            on:pointerleave=move |_| hover.set(false)
            on:pointerdown=on_pointer_down
            on:click=on_click
        >
            <crate::features::media::drop::DropOverlay target=file_drop label="Drop to attach" compact=true />
            {move || cover.get().map(|src| view! {
                <img class="pl-board-card__cover" src=crate::features::media::thumb(&src, 256) alt="" loading="lazy" draggable="false" />
            })}
            {move || (!projects.with(Vec::is_empty)).then(|| view! {
                <div class="pl-board-card__projects">
                    {projects.get().into_iter().map(|p| {
                        let c = crate::components::ui::token(&g.project_color(&p));
                        view! { <span class="pl-board-card__project-bar" style=format!("background:{c}")></span> }
                    }).collect_view()}
                </div>
            })}
            <div class="pl-flex">
                <CheckIcon
                    completed=Signal::derive(move || task.with(|t| t.completed))
                    on_toggle=Callback::new(move |e: ev::MouseEvent| {
                        e.stop_propagation();
                        toggle_done();
                    })
                    class="pl-board-card__check"
                />
                <NameField task_id=task_id.clone() focused=input_focused multiline=true />
            </div>
            {move || (!ctx.is_my_tasks()).then(|| view! {
                <div class="pl-board-card__chips">
                    <PriorityChip priority_id=Signal::derive(move || task.with(|t| t.task_priority_id.clone())) />
                    <For each=move || tags.get() key=|t| t.clone() let:tt>
                        <TagChip task_tag_id=tt icon_only=true />
                    </For>
                </div>
            })}
            <CardFields task_id=id.get_value() />
            <div class="pl-board-card__footer">
                <div class="pl-board-card__left">
                    {move || (!ctx.is_my_tasks()).then(|| view! { <CardAssignee task_id=id.get_value() show=Signal::derive(move || hover.get()) /> })}
                    <CardDueDate task_id=id.get_value() show=Signal::derive(move || hover.get()) />
                    <crate::features::automation::RepeatIcon task_id=id.get_value() />
                </div>
                <div class="pl-board-card__right">
                    <LikeButton task_id=task_id.clone() show=Signal::derive(move || hover.get()) />
                    <MetaCount count=feeds icon=IconName::MessageRounded label="The number of taskFeed" on_click=open />
                    <MetaCount count=Signal::derive(move || subtasks.with(Vec::len)) icon=IconName::FlowChildren label="The number of subtask" on_click=open />
                </div>
            </div>
            <div
                class="pl-board-card__more"
                style=move || if menu_open.get() || (hover.get() && !input_focused.get()) { "" } else { "visibility:hidden" }
                on:click=|e| e.stop_propagation()
            >
                <Menu placement=Placement::BottomStart open=menu_open>
                    <MenuTrigger slot>
                        <IconButton label="More actions" variant=ButtonVariant::Ghost size=ButtonSize::Sm>
                            <Icon icon=IconName::DotsHorizontalRounded color="fg.muted" />
                        </IconButton>
                    </MenuTrigger>
                    <MenuItem on_select=Callback::new(move |_| {
                        if let Ok(Some(el)) = document().query_selector(&format!("[id=\"{}-tasks-board-list-item\"] textarea", id.get_value())) {
                            let el: web_sys::HtmlTextAreaElement = el.unchecked_into();
                            let _ = el.focus();
                            el.select();
                        }
                    })>
                        <MenuIcon icon=IconName::EditAlt label="Edit task name" />
                    </MenuItem>
                    <MenuSub label="Add cover image">
                        <MenuItem on_select=Callback::new(move |_| set_cover_from_computer())>"Your computer"</MenuItem>
                        <crate::features::media::links::ProviderMenuItems on_pick=set_cover_from_cloud />
                        <Show when=move || cover.with(Option::is_some)>
                            <MenuSeparator />
                            <MenuItem class="pl-menu-item--alert" on_select=Callback::new(move |_| crate::features::media::links::set_task_cover(id.get_value(), None))>
                                "Remove cover image"
                            </MenuItem>
                        </Show>
                    </MenuSub>
                    <MenuSeparator />
                    <MenuItem on_select=Callback::new(move |_| toggle_done())>
                        <MenuIcon
                            icon=IconName::CheckCircle
                            label=if task.get_untracked().completed { "Mark Incomplete" } else { "Mark complete" }
                        />
                    </MenuItem>
                    <MenuItem on_select=Callback::new({
                        let nav = nav.clone();
                        move |_| {
                        if is_selected() {
                            nav(&ctx.scope.get_untracked().board_path(), Default::default());
                        } else {
                            nav(&ctx.task_path(&id.get_value()), Default::default());
                        }
                    }})>
                        <MenuIcon icon=IconName::Detail label=if untrack(is_selected) { "Close details" } else { "View details" } />
                    </MenuItem>
                    <MenuItem on_select=Callback::new(move |_| {
                        let origin = window().location().origin().unwrap_or_default();
                        crate::features::planning::api::open_in_new_tab(&format!("{origin}{}", ctx.task_path(&id.get_value())));
                    })>
                        <MenuIcon icon=IconName::LinkExternal label="Open in new tab" />
                    </MenuItem>
                    <MenuSeparator />
                    <MenuItem on_select=Callback::new(move |_| {
                        crate::features::planning::project_actions::use_planning_ui()
                            .tasks
                            .duplicate
                            .set(Some(id.get_value()));
                    })>
                        <MenuIcon icon=IconName::CopyAlt label="Duplicate task" />
                    </MenuItem>
                    <MenuItem on_select=Callback::new(move |_| {
                        let origin = window().location().origin().unwrap_or_default();
                        crate::features::project::commands::copy_with_toast(
                            format!("{origin}{}", ctx.task_path(&id.get_value())),
                            "The task link was copied to your clipboard.",
                        );
                    })>
                        <MenuIcon icon=IconName::Link label="Copy task link" />
                    </MenuItem>
                    <MenuSeparator />
                    <MenuItem class="pl-menu-item--alert" on_select=Callback::new(move |_| ctx.delete_task_with_undo(&id.get_value()))>
                        <span class="pl-menu-icon-text">
                            <Icon icon=IconName::Trash color="alert" />
                            <span>"Delete task"</span>
                        </span>
                    </MenuItem>
                </Menu>
            </div>
        </div>
    }
}

#[component]
fn MenuIcon(icon: IconName, #[prop(into)] label: String) -> impl IntoView {
    view! {
        <span class="pl-menu-icon-text">
            <Icon icon=icon color="fg.muted" />
            <span>{label}</span>
        </span>
    }
}

/// Card due date: calendar icon on hover, or the date as a small ghost button.
#[component]
fn CardDueDate(task_id: String, #[prop(into)] show: Signal<bool>) -> impl IntoView {
    let ctx = use_view();
    let (es, cmd) = (ctx.es, ctx.cmd);
    let id = StoredValue::new(task_id);
    let due = Memo::new(move |_| {
        es.tasks
            .with(&id.get_value(), |t| t.map(|t| t.due_date.clone()))
            .unwrap_or_default()
    });
    view! {
        <span on:click=|e| e.stop_propagation()>
            <DueDatePopover due=due on_change=Callback::new(move |d| cmd.set_due_date(&id.get_value(), d))>
                {move || {
                    if due.with(String::is_empty) {
                        view! {
                            <span class="pl-clickable-light" style=move || if show.get() { "" } else { "visibility:hidden" }>
                                <Icon icon=IconName::CalendarAlt color="fg.muted" />
                            </span>
                        }
                        .into_any()
                    } else {
                        view! {
                            <span class="pl-button pl-button--ghost pl-button--xs pl-board-card__due">
                                <DueDateText due=due />
                            </span>
                        }
                        .into_any()
                    }
                }}
            </DueDatePopover>
        </span>
    }
}

/// Assignee menu: avatar, or a user icon on hover; click to pick a teammate.
#[component]
fn CardAssignee(task_id: String, #[prop(into)] show: Signal<bool>) -> impl IntoView {
    let ctx = use_view();
    let (es, g, cmd) = (ctx.es, ctx.g, ctx.cmd);
    let id = StoredValue::new(task_id);
    let assignee = Memo::new(move |_| {
        es.tasks
            .with(&id.get_value(), |t| t.map(|t| t.assignee_id.clone()))
            .unwrap_or_default()
    });
    let open = RwSignal::new(false);
    let query = RwSignal::new(String::new());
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
            .collect::<Vec<_>>()
    });
    view! {
        <span on:click=|e| e.stop_propagation()>
            <Popover open=open placement=Placement::BottomStart auto_width=true>
                <PopoverTrigger slot>
                    {move || {
                        if assignee.with(String::is_empty) {
                            view! {
                                <Tooltip content="Assign this task" size=TooltipSize::Sm open_delay=500>
                                    <span class="pl-clickable-light" style=move || if show.get() || open.get() { "" } else { "visibility:hidden" }>
                                        <Icon icon=IconName::User color="fg.muted" />
                                    </span>
                                </Tooltip>
                            }
                            .into_any()
                        } else {
                            view! { <TeammateAvatar teammate_id=Signal::derive(move || assignee.get()) /> }.into_any()
                        }
                    }}
                </PopoverTrigger>
                <div class="pl-assignee-popover">
                    <input
                        class="pl-input pl-input--sm"
                        placeholder="Name or email"
                        prop:value=move || query.get()
                        on:input=move |e| query.set(event_target_value(&e))
                    />
                    <div class="pl-assignee-popover__list">
                        <For each=move || items.get() key=|t| t.id.clone() let:t>
                            {
                                let tid = t.id.clone();
                                view! {
                                    <div
                                        class="pl-search-list__item"
                                        on:click=move |_| {
                                            cmd.assign(&id.get_value(), tid.clone());
                                            open.set(false);
                                        }
                                    >
                                        <TeammateAvatar teammate_id=t.id.clone() />
                                        <span class="pl-search-list__label">{t.name.clone()}</span>
                                        <span class="pl-search-list__detail">{t.email.clone()}</span>
                                    </div>
                                }
                            }
                        </For>
                    </div>
                    {move || (!assignee.with(String::is_empty)).then(|| view! {
                        <div class="pl-separator"></div>
                        <div class="pl-search-list__item" on:click=move |_| {
                            cmd.unassign(&id.get_value());
                            open.set(false);
                        }>
                            <Icon icon=IconName::X size=IconSize::Sm color="fg.muted" />
                            <span class="pl-search-list__label">"Remove assignee"</span>
                        </div>
                    })}
                </div>
            </Popover>
        </span>
    }
}
