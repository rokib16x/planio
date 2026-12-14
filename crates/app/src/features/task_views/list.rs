//! The list view (header row with resizable
//! columns, sections, rows, subtasks and the sort layouts).

use leptos::{ev, html, prelude::*};
use leptos_router::hooks::use_location;

use super::{
    cells::{Cell, RowDnd, px},
    ctx::{ViewCtx, col, sort, use_view},
    dnd::{self, Dnd, DragGhost},
    header::{
        AddTaskButton, CustomizeButton, CustomizeDrawer, DeleteSectionDialog, IncompleteTasksMenu,
        MoreActionMenu, SortMenu,
    },
};
use crate::{
    components::ui::{
        Button, ButtonSize, ButtonVariant, Icon, IconButton, IconName, IconSize, Menu, MenuItem,
        MenuTrigger, Palette, Placement, Skeleton, Tooltip, TooltipSize,
    },
    features::task::{commands::is_temp, components::subtask_ids},
};

/// The task id in `…/task/:taskId` (selected row).
pub fn use_selected_task() -> Memo<Option<String>> {
    let location = use_location();
    Memo::new(move |_| {
        let p = location.pathname.get();
        let rest = p.split("/task/").nth(1)?;
        Some(rest.split('/').next().unwrap_or_default().to_owned())
    })
}

#[component]
pub fn ListView() -> impl IntoView {
    let ctx = use_view();
    let dnd = Dnd::new();
    // Drops of task rows and sections (component scope: outlives the rows).
    let on_task_drop =
        Callback::new(move |d: dnd::Drop| ctx.move_task_to(&d.id, &d.container, d.index));
    let on_section_drop = Callback::new(move |d: dnd::Drop| ctx.move_section_to(&d.id, d.index));
    let row_dnd = RowDnd {
        dnd,
        on_drop: on_task_drop,
        enabled: Signal::derive(move || {
            let s = ctx.sort_code();
            s == sort::NONE
        }),
    };
    provide_context(row_dnd);
    provide_context(SectionDnd {
        dnd,
        on_drop: on_section_drop,
    });
    let scrolled = RwSignal::new(false);
    view! {
        <div class="pl-tasks-list" data-testid="TasksList">
            <div class="pl-tasks-header">
                <div class="pl-tasks-header__left">
                    <AddTaskButton solid=true />
                </div>
                <div class="pl-tasks-header__right">
                                        <crate::features::onboarding::BundleGate bundle=planio_core::models::features::Bundle::Fields><crate::features::fields::SavedViewsSwitcher project_id=Signal::derive(move || ctx.project_id().unwrap_or_default()) /></crate::features::onboarding::BundleGate>
                    <IncompleteTasksMenu />
                    <crate::features::onboarding::BundleGate bundle=planio_core::models::features::Bundle::Fields><crate::features::fields::FilterMenu /></crate::features::onboarding::BundleGate>
                    <SortMenu />
                    <crate::features::onboarding::BundleGate bundle=planio_core::models::features::Bundle::Fields><crate::features::fields::GroupMenu /></crate::features::onboarding::BundleGate>
                    <CustomizeButton />
                    <MoreActionMenu />
                </div>
            </div>
            {move || {
                if !ctx.loaded.get() {
                    return view! { <ListSkeleton header=true /> }.into_any();
                }
                if ctx.content_loading.get() {
                    return view! { <ListSkeleton header=false /> }.into_any();
                }
                view! {
                    <div
                        class="pl-tasks-list__content"
                        data-dnd-scroll=""
                        on:scroll=move |e: ev::Event| {
                            let top = event_target::<web_sys::Element>(&e).scroll_top();
                            scrolled.set(top > 0);
                        }
                    >
                        <div class="pl-tasks-list__inner">
                            <ListHeaderRow scrolled=scrolled />
                            <div class="pl-tasks-list__body" id="tasksListBody">
                                <ListLayout />
                            </div>
                        </div>
                    </div>
                }
                .into_any()
            }}
        </div>
        <CustomizeDrawer />
        <DeleteSectionDialog />
        <DragGhost dnd=dnd />
        <crate::features::onboarding::BundleGate bundle=planio_core::models::features::Bundle::Fields><crate::features::fields::BulkActionBar /></crate::features::onboarding::BundleGate>
    }
}

#[derive(Clone, Copy)]
struct SectionDnd {
    dnd: Dnd,
    on_drop: Callback<dnd::Drop>,
}

#[component]
fn ListSkeleton(header: bool) -> impl IntoView {
    view! {
        <div class="pl-tasks-list__skeleton">
            {header.then(|| view! {
                <div class="pl-task-row pl-task-row--header">
                    <Skeleton h="16px" w="120px" style="margin-left:24px" />
                </div>
            })}
            {["40%", "32%", "38%", "25%", "36%", "30%"]
                .into_iter()
                .map(|w| view! {
                    <div class="pl-task-row pl-task-row--skeleton">
                        <Skeleton h="16px" w="16px" circle=true style="margin-left:48px" />
                        <Skeleton h="16px" w=w style="margin-left:8px;border-radius:9999px" />
                    </div>
                })
                .collect_view()}
        </div>
    }
}

/// The list header: sticky column titles; click sorts, chevron menu, resizer.
#[component]
fn ListHeaderRow(scrolled: RwSignal<bool>) -> impl IntoView {
    let ctx = use_view();
    view! {
        <div class="pl-task-row pl-task-row--header" data-scrolled=move || scrolled.get().then_some("")>
            <For each=move || ctx.visible_columns() key=|c| (c.id.clone(), c.order, c.width.clone()) let:c>
                <ColumnHeader column_id=c.id.clone() />
            </For>
            <crate::features::automation::TimeHeaderCell />
            <div class="pl-cell pl-cell--rest"></div>
        </div>
    }
}

#[component]
fn ColumnHeader(column_id: String) -> impl IntoView {
    let ctx = use_view();
    let id = StoredValue::new(column_id);
    let column = Memo::new(move |_| ctx.column(&id.get_value()).unwrap_or_default());
    let kind = move || column.with(|c| c.task_column.kind.clone());
    let is_first = move || kind() == col::TASK_NAME;
    let (min, max) = (
        Signal::derive(move || if is_first() { 400.0 } else { 120.0 }),
        Signal::derive(move || if is_first() { 800.0 } else { 280.0 }),
    );
    let field_id =
        move || column.with(|c| (c.task_column.kind == "CUSTOM").then(|| c.task_column.id.clone()));
    let field_sorted = move || {
        let f = field_id()?;
        ctx.field_sort
            .get()
            .filter(|s| s.field_id == f)
            .map(|s| s.desc)
    };
    let sort_code = move || match kind().as_str() {
        "CUSTOM" => Some("CUSTOM"),
        col::DUE_DATE => Some(sort::DUE_DATE),
        col::ASSIGNEE => Some(sort::ASSIGNEE),
        col::PRIORITY => Some(sort::PRIORITY),
        col::PROJECT | col::PROJECTS if ctx.is_my_tasks() => Some(sort::PROJECT),
        _ => None,
    };
    let menu_open = RwSignal::new(false);
    let hover = RwSignal::new(false);
    let on_sort = move || {
        if let Some(f) = field_id() {
            crate::features::fields::filters::cycle_field_sort(&ctx, &f);
            return;
        }
        if let Some(code) = sort_code() {
            ctx.toggle_sort(code);
        }
    };
    let cell_ref = NodeRef::<html::Div>::new();
    let resizing = RwSignal::new(None::<f64>); // guide x
    // Column resizer: drag the right edge; width is clamped to the column's range.
    let start_resize = move |e: ev::PointerEvent| {
        e.stop_propagation();
        e.prevent_default();
        let start_x = e.client_x() as f64;
        let start_w = px(&column.get_untracked().width, min.get_untracked());
        let handles = StoredValue::new_local(Vec::<WindowListenerHandle>::new());
        resizing.set(Some(start_x));
        let mv = window_event_listener(ev::pointermove, move |e: ev::PointerEvent| {
            let x = e.client_x() as f64;
            let w = (start_w + x - start_x).clamp(min.get_untracked(), max.get_untracked());
            resizing.set(Some(start_x + (w - start_w)));
        });
        let up = window_event_listener(ev::pointerup, move |e: ev::PointerEvent| {
            let x = e.client_x() as f64;
            let w = (start_w + x - start_x).clamp(min.get_untracked(), max.get_untracked());
            resizing.set(None);
            if (w - start_w).abs() >= 1.0 {
                ctx.set_column_width(&id.get_value(), format!("{}px", w.round()));
            }
            for h in handles.try_update_value(std::mem::take).unwrap_or_default() {
                h.remove();
            }
        });
        handles.update_value(|v| {
            v.push(mv);
            v.push(up);
        });
    };
    let visible_ids = move || {
        ctx.visible_columns()
            .into_iter()
            .map(|c| c.id)
            .collect::<Vec<_>>()
    };
    view! {
        <div
            node_ref=cell_ref
            class="pl-cell pl-cell--header"
            class:pl-cell--name=is_first
            class:pl-cell--clickable=move || sort_code().is_some()
            data-focused=move || menu_open.get().then_some("")
            style=move || {
                let w = px(&column.with(|c| c.width.clone()), min.get()).clamp(min.get(), max.get());
                format!("width:{w}px;min-width:{w}px")
            }
            on:pointerenter=move |_| hover.set(true)
            on:pointerleave=move |_| hover.set(false)
            on:click=move |_| on_sort()
        >
            <span class="pl-truncate">{move || column.with(|c| c.task_column.name.clone())}</span>
            {move || sort_code().filter(|c| ctx.is_sorted(c)).map(|_| view! { <Icon icon=IconName::ArrowDownAlt color="fg.muted" size=IconSize::Sm /> })}
            {move || field_sorted().map(|desc| view! {
                <Icon icon=IconName::ArrowDownAlt color="fg.muted" size=IconSize::Sm style=if desc { "" } else { "transform:rotate(180deg)" } />
            })}
            {move || (!is_first()).then(|| view! {
                <span
                    class="pl-cell__header-menu"
                    style=move || if hover.get() || menu_open.get() { "" } else { "visibility:hidden" }
                    on:click=|e| e.stop_propagation()
                >
                    <Menu placement=Placement::BottomStart open=menu_open>
                        <MenuTrigger slot>
                            <IconButton label="More actions" variant=ButtonVariant::Ghost size=ButtonSize::Xs>
                                <Icon icon=IconName::ChevronDown color="fg.muted" />
                            </IconButton>
                        </MenuTrigger>
                        {sort_code().map(|_| view! { <MenuItem on_select=Callback::new(move |_| on_sort())>"Sort by"</MenuItem> })}
                        <MenuItem
                            disabled=Signal::derive(move || visible_ids().iter().position(|x| *x == id.get_value()).is_none_or(|i| i <= 1))
                            on_select=Callback::new(move |_| ctx.move_column(&id.get_value(), -1))
                        >
                            "Move left"
                        </MenuItem>
                        <MenuItem
                            disabled=Signal::derive(move || {
                                let v = visible_ids();
                                v.iter().position(|x| *x == id.get_value()).is_none_or(|i| i + 1 >= v.len())
                            })
                            on_select=Callback::new(move |_| ctx.move_column(&id.get_value(), 1))
                        >
                            "Move right"
                        </MenuItem>
                        <MenuItem on_select=Callback::new(move |_| ctx.set_column_disabled(&id.get_value(), true))>"Hide column"</MenuItem>
                    </Menu>
                </span>
            })}
            <span class="pl-col-resizer" on:pointerdown=start_resize on:click=|e| e.stop_propagation()></span>
            {move || resizing.get().map(|x| view! { <div class="pl-col-resizer__guide" style=format!("left:{x}px")></div> })}
        </div>
    }
}

/// `TasksListLayout`: picks the layout for the sort status.
#[component]
fn ListLayout() -> impl IntoView {
    let ctx = use_view();
    move || match ctx.sort_code().as_str() {
        _ if ctx.group_by.with(Option::is_some) => view! { <ListByField /> }.into_any(),
        sort::DUE_DATE => view! { <ListByDueDate /> }.into_any(),
        sort::LIKES | sort::ALPHABETICAL => view! { <FlatRows /> }.into_any(),
        sort::PROJECT if ctx.is_my_tasks() => view! { <ListByProject /> }.into_any(),
        _ => view! { <Sections indented=false /> }.into_any(),
    }
}

#[component]
fn FlatRows() -> impl IntoView {
    let ctx = use_view();
    view! {
        <div class="pl-flex-col">
            <For each=move || ctx.flat_task_ids() key=|id| id.clone() let:id>
                <TaskItem task_id=id />
            </For>
        </div>
    }
}

#[component]
fn GroupHeader(#[prop(into)] title: Signal<String>, expanded: RwSignal<bool>) -> impl IntoView {
    view! {
        <div class="pl-task-section__header pl-task-section__header--group">
            <IconButton label="Task list expand button" variant=ButtonVariant::Ghost on:click=move |_| expanded.update(|v| *v = !*v)>
                {move || view! { <Icon icon=if expanded.get() { IconName::ChevronDown } else { IconName::ChevronRight } /> }}
            </IconButton>
            <span class="pl-task-section__name">{move || title.get()}</span>
        </div>
    }
}

#[component]
fn ListByDueDate() -> impl IntoView {
    let ctx = use_view();
    let expanded = RwSignal::new(true);
    view! {
        <div class="pl-flex-col">
            <For each=move || ctx.flat_task_ids() key=|id| id.clone() let:id>
                <TaskItem task_id=id />
            </For>
            <Show when=move || !ctx.list_section_ids().is_empty()>
                <div style="margin-top:var(--spacing-6)">
                    <GroupHeader title="No Due Date" expanded=expanded />
                </div>
                <Show when=move || expanded.get()>
                    <Sections indented=true />
                </Show>
            </Show>
        </div>
    }
}

/// Grouped by a custom field: one group per option / person, "No value" last.
#[component]
fn ListByField() -> impl IntoView {
    let ctx = use_view();
    view! {
        <div class="pl-flex-col">
            <For each=move || ctx.field_groups() key=|g| (g.key.clone(), g.label.clone()) let:group>
                <FieldGroupBlock group=group />
            </For>
        </div>
    }
}

#[component]
fn FieldGroupBlock(group: super::FieldGroup) -> impl IntoView {
    let ctx = use_view();
    let expanded = RwSignal::new(true);
    let key = StoredValue::new(group.key.clone());
    let ids = Memo::new(move |_| ctx.task_ids_in_group(&key.get_value()));
    view! {
        <div class="pl-flex-col pl-field-group" style="margin-top:var(--spacing-1)">
            <div class="pl-task-section__header pl-task-section__header--group pl-sticky-left">
                <IconButton label="Task list expand button" variant=ButtonVariant::Ghost on:click=move |_| expanded.update(|v| *v = !*v)>
                    {move || view! { <Icon icon=if expanded.get() { IconName::ChevronDown } else { IconName::ChevronRight } /> }}
                </IconButton>
                {match group.color.clone() {
                    Some(c) => view! { <span class="pl-field-chip" data-color=c>{group.label.clone()}</span> }.into_any(),
                    None => view! { <span class="pl-task-section__name">{group.label.clone()}</span> }.into_any(),
                }}
                <span class="pl-field-group__count">{move || ids.with(Vec::len)}</span>
                <button
                    type="button"
                    class="pl-icon-button--unstyled pl-clickable-light pl-field-group__select"
                    on:click=move |_| ctx.toggle_select_all(ids.get_untracked())
                >
                    "Select all"
                </button>
            </div>
            <Show when=move || expanded.get()>
                <For each=move || ids.get() key=|id| id.clone() let:id>
                    <TaskItem task_id=id />
                </For>
            </Show>
        </div>
    }
}

#[component]
fn ListByProject() -> impl IntoView {
    let ctx = use_view();
    let expanded = RwSignal::new(true);
    view! {
        <div class="pl-flex-col">
            <For each=move || ctx.my_task_project_ids() key=|id| id.clone() let:pid>
                <ProjectGroup project_id=pid />
            </For>
            <div style="margin-top:var(--spacing-6)">
                <GroupHeader title="No Project" expanded=expanded />
            </div>
            <Show when=move || expanded.get()>
                <For each=move || ctx.task_ids_by_project(None) key=|id| id.clone() let:id>
                    <TaskItem task_id=id />
                </For>
            </Show>
        </div>
    }
}

#[component]
fn ProjectGroup(project_id: String) -> impl IntoView {
    let ctx = use_view();
    let expanded = RwSignal::new(true);
    let pid = StoredValue::new(project_id);
    let name = Signal::derive(move || {
        ctx.g
            .projects
            .with(&pid.get_value(), |p| p.map(|p| p.name.clone()))
            .unwrap_or_default()
    });
    view! {
        <div class="pl-flex-col" style="margin-top:var(--spacing-1)">
            <GroupHeader title=name expanded=expanded />
            <Show when=move || expanded.get()>
                <For each=move || ctx.task_ids_by_project(Some(&pid.get_value())) key=|id| id.clone() let:id>
                    <TaskItem task_id=id />
                </For>
            </Show>
        </div>
    }
}

#[derive(Clone, PartialEq)]
enum Entry {
    Item(String),
    Placeholder,
}

impl Entry {
    fn key(&self) -> String {
        match self {
            Entry::Item(id) => id.clone(),
            Entry::Placeholder => "__placeholder".into(),
        }
    }
}

/// Ids with a placeholder at the drag target; the dragged item moves last (hidden).
fn with_placeholder(
    ids: Vec<String>,
    placeholder: Option<usize>,
    dragged: Option<String>,
) -> Vec<Entry> {
    let Some(p) = placeholder else {
        return ids.into_iter().map(Entry::Item).collect();
    };
    let mut others: Vec<Entry> = ids
        .iter()
        .filter(|i| Some(*i) != dragged.as_ref())
        .cloned()
        .map(Entry::Item)
        .collect();
    others.insert(p.min(others.len()), Entry::Placeholder);
    if let Some(d) = dragged
        && ids.contains(&d)
    {
        others.push(Entry::Item(d));
    }
    others
}

/// `ListBasic`: every section, then "Add section".
#[component]
fn Sections(indented: bool) -> impl IntoView {
    let ctx = use_view();
    let sd = expect_context::<SectionDnd>();
    let entries = move || {
        let ids = ctx.list_section_ids();
        let dragged = sd.dnd.active.with(|a| {
            a.as_ref()
                .filter(|a| a.kind == dnd::SECTION)
                .map(|a| a.id.clone())
        });
        with_placeholder(
            ids,
            sd.dnd.placeholder_in(dnd::SECTION, "sections"),
            dragged,
        )
    };
    view! {
        <div class="pl-task-sections" data-dnd-container=dnd::SECTION data-dnd-id="sections">
            <For each=entries key=Entry::key let:e>
                {match e {
                    Entry::Item(id) => view! { <SectionBlock section_id=id indented=indented /> }.into_any(),
                    Entry::Placeholder => view! { <div class="pl-dnd-placeholder pl-dnd-placeholder--section"></div> }.into_any(),
                }}
            </For>
        </div>
        <div class="pl-task-sections__add pl-sticky-left">
            <Button variant=ButtonVariant::Ghost palette=Palette::Teal size=ButtonSize::Sm on:click=move |_| ctx.add_section()>
                <Icon icon=IconName::Plus />
                "Add section"
            </Button>
        </div>
    }
}

/// `TasksListSection`: collapsible header + rows + "Add task...".
#[component]
fn SectionBlock(section_id: String, indented: bool) -> impl IntoView {
    let ctx = use_view();
    let sd = expect_context::<SectionDnd>();
    let row_dnd = expect_context::<RowDnd>();
    let sid = StoredValue::new(section_id.clone());
    let expanded = RwSignal::new(true);
    let entries = move || {
        let ids = ctx.task_ids_in_section(&sid.get_value());
        let dragged = row_dnd.dnd.active.with(|a| {
            a.as_ref()
                .filter(|a| a.kind == dnd::TASK)
                .map(|a| a.id.clone())
        });
        with_placeholder(
            ids,
            row_dnd.dnd.placeholder_in(dnd::TASK, &sid.get_value()),
            dragged,
        )
    };
    let dragging_me = move || sd.dnd.is_dragging(dnd::SECTION, &sid.get_value());
    view! {
        <div
            class="pl-task-section"
            class:pl-task-section--indented=indented
            class:pl-dnd-source=dragging_me
            data-dnd-item=dnd::SECTION
            data-dnd-id=section_id.clone()
        >
            <SectionHeader section_id=section_id.clone() expanded=expanded />
            <div
                class="pl-task-section__tasks"
                class:pl-hidden=move || !expanded.get()
                data-dnd-container=dnd::TASK
                data-dnd-id=section_id.clone()
            >
                <For each=entries key=Entry::key let:e>
                    {match e {
                        Entry::Item(id) => view! { <TaskItem task_id=id /> }.into_any(),
                        Entry::Placeholder => view! { <div class="pl-dnd-placeholder pl-dnd-placeholder--row"></div> }.into_any(),
                    }}
                </For>
            </div>
            <Show when=move || expanded.get()>
                <div class="pl-task-add-row" on:click=move |_| { ctx.add_task(&sid.get_value()); }>
                    <span class="pl-sticky-left pl-task-add-row__label">"Add task..."</span>
                </div>
            </Show>
        </div>
    }
}

#[component]
fn SectionHeader(section_id: String, expanded: RwSignal<bool>) -> impl IntoView {
    let ctx = use_view();
    let sd = expect_context::<SectionDnd>();
    let sid = StoredValue::new(section_id);
    let section = Memo::new(move |_| ctx.section(&sid.get_value()));
    let name = move || section.with(|s| s.as_ref().map(|s| s.name.clone()).unwrap_or_default());
    let editing = Signal::derive(move || ctx.new_sections.with(|s| s.contains(&sid.get_value())));
    let menu_open = RwSignal::new(false);
    let hover = RwSignal::new(false);
    let start_drag = move |e: ev::PointerEvent| {
        if !untrack(|| ctx.is_sorted(sort::NONE)) {
            return;
        }
        let Some(el) = event_target::<web_sys::Element>(&e)
            .closest(".pl-task-section")
            .ok()
            .flatten()
        else {
            return;
        };
        sd.dnd
            .start(&e, dnd::SECTION, sid.get_value(), name(), el, sd.on_drop);
    };
    let can_delete = Memo::new(move |_| ctx.can_delete_section(&sid.get_value()));
    view! {
        <div
            class="pl-task-section__header pl-sticky-left"
            on:pointerenter=move |_| hover.set(true)
            on:pointerleave=move |_| hover.set(false)
        >
            <span class="pl-task-section__grab" aria-label="Drag section" on:pointerdown=start_drag>
                <Icon icon=IconName::GridVertical size=IconSize::Sm color="fg.muted" />
            </span>
            <IconButton label="Task list expand button" variant=ButtonVariant::Ghost on:click=move |_| expanded.update(|v| *v = !*v)>
                {move || view! { <Icon icon=if expanded.get() { IconName::ChevronDown } else { IconName::ChevronRight } /> }}
            </IconButton>
            <SectionName section_id=sid.get_value() editing=editing />
            {view! {
                <div class="pl-task-section__actions" style=move || if hover.get() || menu_open.get() { "" } else { "visibility:hidden" }>
                    <Tooltip content="Add a task to this section" size=TooltipSize::Sm open_delay=500>
                        <IconButton
                            label="Add task button"
                            variant=ButtonVariant::Ghost
                            size=ButtonSize::Sm
                            on:click=move |_| {
                                expanded.set(true);
                                ctx.add_task(&sid.get_value());
                            }
                        >
                            <Icon icon=IconName::Plus color="fg.muted" />
                        </IconButton>
                    </Tooltip>
                    <Menu placement=Placement::BottomStart open=menu_open>
                        <MenuTrigger slot>
                            <IconButton label="More actions" variant=ButtonVariant::Ghost size=ButtonSize::Sm>
                                <Icon icon=IconName::DotsHorizontalRounded color="fg.muted" />
                            </IconButton>
                        </MenuTrigger>
                        <MenuItem on_select=Callback::new(move |_| ctx.new_sections.update(|s| { s.insert(sid.get_value()); }))>
                            "Rename section"
                        </MenuItem>
                        <MenuItem on_select=Callback::new(move |_| ctx.toggle_select_all(untrack(|| ctx.task_ids_in_section(&sid.get_value()))))>
                            "Select all tasks"
                        </MenuItem>
                        {move || {
                            let (ok, msg) = can_delete.get();
                            if ok {
                                view! {
                                    <MenuItem class="pl-menu-item--alert" on_select=Callback::new(move |_| ctx.request_delete_section(&sid.get_value()))>
                                        "Delete section"
                                    </MenuItem>
                                }
                                .into_any()
                            } else {
                                view! {
                                    <Tooltip content=msg size=TooltipSize::Md open_delay=0>
                                        <MenuItem disabled=true>"Delete section"</MenuItem>
                                    </Tooltip>
                                }
                                .into_any()
                            }
                        }}
                    </Menu>
                </div>
            }}
        </div>
    }
}

/// `TaskSectionName`: the name, or an input while new/renaming (saves on outside click/Enter).
#[component]
pub fn SectionName(
    section_id: String,
    #[prop(into)] editing: Signal<bool>,
    #[prop(optional)] board: bool,
) -> impl IntoView {
    let ctx = use_view();
    let sid = StoredValue::new(section_id);
    let name = Memo::new(move |_| {
        ctx.section(&sid.get_value())
            .map(|s| s.name)
            .unwrap_or_default()
    });
    move || {
        if editing.get() {
            let value = RwSignal::new(name.get_untracked());
            let input_ref = NodeRef::<html::Input>::new();
            let root = NodeRef::<html::Div>::new();
            let save = move || ctx.rename_section(&sid.get_value(), value.get_untracked());
            Effect::new(move |_| {
                if let Some(el) = input_ref.get() {
                    let _ = el.focus();
                    el.select();
                }
            });
            super::cells::use_click_outside(root, Signal::derive(|| true), save);
            view! {
                <div node_ref=root class="pl-task-section__input-wrap">
                    <input
                        node_ref=input_ref
                        class="pl-task-section__input"
                        class:pl-task-section__input--board=board
                        placeholder="New section"
                        prop:value=move || value.get()
                        on:input=move |e| value.set(event_target_value(&e))
                        on:keydown=move |e: ev::KeyboardEvent| {
                            if e.key() == "Enter" {
                                save();
                            }
                        }
                    />
                </div>
            }
            .into_any()
        } else {
            view! {
                <span
                    class="pl-task-section__name"
                    on:click=move |_| {
                        if !is_temp(&sid.get_value()) {
                            ctx.new_sections.update(|s| { s.insert(sid.get_value()); });
                        }
                    }
                >
                    {move || name.get()}
                </span>
            }
            .into_any()
        }
    }
}

/// `TasksListItem`: a row (+ its expanded subtasks on projects).
#[component]
fn TaskItem(task_id: String) -> impl IntoView {
    let ctx = use_view();
    let es = ctx.es;
    let selected = use_selected_task();
    let row_dnd = expect_context::<RowDnd>();
    let id = StoredValue::new(task_id.clone());
    let expanded = RwSignal::new(false);
    provide_context(expanded);
    let loading_subtasks = RwSignal::new(false);
    Effect::new(move |prev: Option<bool>| {
        let e = expanded.get();
        if e && prev != Some(true) {
            let ids = untrack(|| subtask_ids(&es, &id.get_value()));
            loading_subtasks.set(true);
            ctx.cmd.load_subtasks(ids, move || {
                loading_subtasks.try_set(false);
            });
        }
        e
    });
    let dragging = move || row_dnd.dnd.is_dragging(dnd::TASK, &id.get_value());
    view! {
        <TaskRow task_id=task_id.clone() selected=Signal::derive(move || selected.get().as_deref() == Some(id.get_value().as_str())) dragging=Signal::derive(dragging) subtask=false />
        <Show when=move || expanded.get() && !dragging()>
            {move || {
                if loading_subtasks.get() {
                    return view! {
                        <div class="pl-task-row pl-task-row--skeleton">
                            <Skeleton h="16px" w="16px" circle=true style="margin-left:72px" />
                            <Skeleton h="16px" w="30%" style="margin-left:8px;border-radius:9999px" />
                        </div>
                    }
                    .into_any();
                }
                view! {
                    <For each=move || subtask_ids(&es, &id.get_value()) key=|id| id.clone() let:sid>
                        <TaskRow task_id=sid selected=Signal::derive(|| false) dragging=Signal::derive(|| false) subtask=true />
                    </For>
                }
                .into_any()
            }}
        </Show>
    }
}

#[component]
fn TaskRow(
    task_id: String,
    selected: Signal<bool>,
    dragging: Signal<bool>,
    subtask: bool,
) -> impl IntoView {
    let ctx: ViewCtx = use_view();
    let tid = task_id.clone();
    let time_tid = task_id.clone();
    // Files dropped on the row are attached to its task.
    let file_drop = crate::features::media::drop::DropTarget::new();
    let drop_id = StoredValue::new(task_id.clone());
    view! {
        <div
            class="pl-task-row"
            class:pl-dnd-source=move || dragging.get()
            data-selected=move || selected.get().then_some("")
            data-bulk-selected=move || (!subtask && ctx.is_selected(&drop_id.get_value())).then_some("")
            data-dnd-item=(!subtask).then_some(dnd::TASK)
            data-dnd-id=tid
            data-file-drop=move || file_drop.active.get().then_some("")
            on:dragenter=move |ev| file_drop.enter(&ev)
            on:dragover=move |ev| file_drop.over(&ev)
            on:dragleave=move |ev| file_drop.leave(&ev)
            on:drop=move |ev| {
                let files = file_drop.drop(&ev);
                if !files.is_empty() {
                    crate::features::media::uploads::attach_files_to_task(drop_id.get_value(), files, |_, _| {});
                }
            }
        >
            <crate::features::media::drop::DropOverlay target=file_drop label="Drop to attach" compact=true />
            <For each=move || ctx.visible_columns() key=|c| (c.id.clone(), c.task_column.kind.clone()) let:c>
                {
                    let cid = c.id.clone();
                    let width = Signal::derive(move || ctx.column(&cid).map(|c| c.width).unwrap_or_default());
                    view! { <Cell task_id=task_id.clone() kind=c.task_column.kind.clone() field_id=c.task_column.id.clone() width=width subtask=subtask /> }
                }
            </For>
            <crate::features::automation::TimeCell task_id=time_tid />
            <div class="pl-cell pl-cell--rest"></div>
        </div>
    }
}
