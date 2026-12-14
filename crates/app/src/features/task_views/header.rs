//! The view header: the bar above a view (add task,
//! completed filter, sort, customize) plus the customize drawer and the delete
//! section dialog.

use leptos::prelude::*;

use super::{
    ctx::{completed, sort, use_view},
    dnd::{self, Dnd, DragGhost},
};
use crate::components::ui::{
    Button, ButtonSize, ButtonVariant, Dialog, DialogBody, DialogCloseButton, DialogFooter,
    DialogHeader, DialogTitle, Drawer, Icon, IconButton, IconName, IconSize, Menu, MenuItem,
    MenuSub, MenuTrigger, Palette, Placement, Switch,
};

/// "Add task" split button (`AddTaskButton`): adds to the first section; the chevron
/// menu has "Add section". `solid` on My Tasks, outlined on projects.
#[component]
pub fn AddTaskButton(#[prop(optional)] solid: bool) -> impl IntoView {
    let ctx = use_view();
    let add = move |_| {
        if let Some(first) = ctx.section_ids().first() {
            ctx.add_task(first);
        }
    };
    let (variant, palette, icon_color) = if solid {
        (ButtonVariant::Solid, Palette::Teal, "white")
    } else {
        (ButtonVariant::Outline, Palette::Gray, "fg.muted")
    };
    view! {
        <div class="pl-button-group" data-attached="">
            <Button variant=variant palette=palette size=ButtonSize::Xs on:click=add attr:data-shortcut="add-task">
                <Icon icon=IconName::Plus color=icon_color />
                "Add task"
            </Button>
            <Menu placement=Placement::BottomStart>
                <MenuTrigger slot>
                    <IconButton label="Add to task" variant=variant palette=palette size=ButtonSize::Xs>
                        <Icon icon=IconName::ChevronDown color=icon_color />
                    </IconButton>
                </MenuTrigger>
                <MenuItem on_select=move || ctx.add_section()>"Add section"</MenuItem>
            </Menu>
        </div>
    }
}

fn radio_item(
    label: &'static str,
    selected: Signal<bool>,
    on_select: impl Fn() + Send + Sync + 'static,
) -> impl IntoView {
    view! {
        <MenuItem on_select=Callback::new(move |_| on_select()) class="pl-menu-item--radio">
            <span class="pl-menu-item__text">{label}</span>
            <span class="pl-menu-item__indicator" style=move || if selected.get() { "" } else { "visibility:hidden" }>
                <Icon icon=IconName::Check size=IconSize::Sm inherit=true />
            </span>
        </MenuItem>
    }
}

/// `IncompleteTasksMenu`: Incomplete / Completed (Today, Yesterday, 1–3 weeks) / All.
#[component]
pub fn IncompleteTasksMenu() -> impl IntoView {
    let ctx = use_view();
    let text = move || match ctx.completed_code().as_str() {
        completed::INCOMPLETE => "Incomplete tasks",
        completed::ALL => "All tasks",
        _ => "Completed tasks",
    };
    let is = move |code: &'static str| Signal::derive(move || ctx.completed_code() == code);
    let set = move |code: &'static str| move || ctx.set_completed_filter(code);
    view! {
        <Menu placement=Placement::BottomEnd>
            <MenuTrigger slot>
                <Button variant=ButtonVariant::Ghost size=ButtonSize::Xs attr:aria-label="Task list status">
                    <Icon icon=IconName::CheckCircle />
                    {text}
                </Button>
            </MenuTrigger>
            {radio_item("Incomplete tasks", is(completed::INCOMPLETE), set(completed::INCOMPLETE))}
            <MenuSub label="Completed tasks">
                {radio_item("All Completed Tasks", is(completed::COMPLETED), set(completed::COMPLETED))}
                {radio_item("Today", is(completed::TODAY), set(completed::TODAY))}
                {radio_item("Yesterday", is(completed::YESTERDAY), set(completed::YESTERDAY))}
                {radio_item("1 week", is(completed::WEEK1), set(completed::WEEK1))}
                {radio_item("2 weeks", is(completed::WEEKS2), set(completed::WEEKS2))}
                {radio_item("3 weeks", is(completed::WEEKS3), set(completed::WEEKS3))}
            </MenuSub>
            {radio_item("All tasks", is(completed::ALL), set(completed::ALL))}
        </Menu>
    }
}

/// `SortMenu`: My Tasks (None, Due Date, Likes, Alphabetical, Project — no Project on
/// the board) and projects (… Assignee, Creation Time, Priority).
#[component]
pub fn SortMenu(#[prop(optional)] project_sortable: Option<bool>) -> impl IntoView {
    let ctx = use_view();
    let items = move || -> Vec<(&'static str, &'static str)> {
        if ctx.is_my_tasks() {
            let mut v = vec![
                (sort::NONE, "None"),
                (sort::DUE_DATE, "Due Date"),
                (sort::LIKES, "Likes"),
                (sort::ALPHABETICAL, "Alphabetical"),
            ];
            if project_sortable.unwrap_or(true) {
                v.push((sort::PROJECT, "Project"));
            }
            v
        } else {
            vec![
                (sort::NONE, "None"),
                (sort::DUE_DATE, "Due Date"),
                (sort::LIKES, "Likes"),
                (sort::ALPHABETICAL, "Alphabetical"),
                (sort::ASSIGNEE, "Assignee"),
                (sort::CREATION_TIME, "Creation Time"),
                (sort::PRIORITY, "Priority"),
            ]
        }
    };
    let text = move || {
        if let Some(name) = ctx
            .field_sort
            .get()
            .and_then(|s| ctx.fx.def(&s.field_id))
            .map(|d| d.name)
        {
            return format!(": {name}");
        }
        let code = ctx.sort_code();
        if code == sort::NONE {
            return String::new();
        }
        items()
            .into_iter()
            .find(|(c, _)| *c == code)
            .map(|(_, t)| format!(": {t}"))
            .unwrap_or_default()
    };
    view! {
        <Menu placement=Placement::BottomEnd>
            <MenuTrigger slot>
                <Button variant=ButtonVariant::Ghost size=ButtonSize::Xs attr:aria-label="Sort tasks">
                    <Icon icon=IconName::Sort />
                    "Sort"
                    {text}
                </Button>
            </MenuTrigger>
            {move || {
                items()
                    .into_iter()
                    .map(|(code, label)| {
                        radio_item(label, Signal::derive(move || ctx.is_sorted(code) && ctx.field_sort.with(Option::is_none)), move || {
                            ctx.field_sort.set(None);
                            ctx.sort_by(code)
                        })
                    })
                    .collect_view()
            }}
            {move || {
                let defs = ctx.scope_field_defs();
                (!defs.is_empty()).then(|| view! {
                    <crate::components::ui::MenuSeparator />
                    <crate::components::ui::MenuGroupLabel>"Custom fields"</crate::components::ui::MenuGroupLabel>
                    {defs.into_iter().map(|d| {
                        let id = d.id.clone();
                        let id2 = d.id.clone();
                        let state = move || ctx.field_sort.get().filter(|s| s.field_id == id2).map(|s| s.desc);
                        view! {
                            <MenuItem keep_open=true on_select=Callback::new(move |_| crate::features::fields::filters::cycle_field_sort(&ctx, &id)) class="pl-menu-item--radio">
                                <span class="pl-menu-item__text">{d.name.clone()}</span>
                                <span class="pl-field-sort-dir">{move || match state() { Some(false) => "↑", Some(true) => "↓", None => "" }}</span>
                            </MenuItem>
                        }
                    }).collect_view()}
                })
            }}
        </Menu>
    }
}

#[component]
pub fn CustomizeButton() -> impl IntoView {
    let ctx = use_view();
    view! {
        <Button
            variant=ButtonVariant::Ghost
            size=ButtonSize::Xs
            attr:aria-label="Customize"
            on:click=move |_| ctx.customize_open.set(true)
        >
            <Icon icon=IconName::Customize />
            "Customize"
        </Button>
    }
}

/// The list's "…" menu (`MoreActionMenu`): save the layout (columns, sort,
/// filter) as the default for new views, or apply the saved default here.
#[component]
pub fn MoreActionMenu() -> impl IntoView {
    use crate::features::settings::layout::{apply_default_layout, save_default_layout};
    let ctx = use_view();
    let prefs = crate::features::settings::use_prefs();
    let toasts = use_context::<crate::components::ui::Toasts>();
    let has_default = Signal::derive(move || prefs.prefs.with(|p| p.default_layout.is_some()));
    view! {
        <Menu placement=Placement::BottomStart>
            <MenuTrigger slot>
                <IconButton label="More actions" variant=ButtonVariant::Ghost size=ButtonSize::Sm>
                    <Icon icon=IconName::DotsHorizontalRounded color="fg.muted" />
                </IconButton>
            </MenuTrigger>
            <MenuItem on_select=move || save_default_layout(ctx, prefs, toasts)>"Save layout as default"</MenuItem>
            <MenuItem disabled=Signal::derive(move || !has_default.get()) on_select=move || apply_default_layout(ctx, prefs, toasts)>
                "Apply default layout"
            </MenuItem>
        </Menu>
    }
}

/// `CustomizeMenu`: the right drawer listing the customizable fields; drag to
/// reorder, switch to show/hide.
#[component]
pub fn CustomizeDrawer(#[prop(optional)] board: bool) -> impl IntoView {
    let ctx = use_view();
    let dnd = Dnd::new();
    let top = if board { 72 + 40 } else { 72 + 60 };
    // Created at component scope so it outlives the re-rendered rows.
    let on_drop = Callback::new(move |d: dnd::Drop| {
        let mut ids: Vec<String> = ctx
            .all_columns()
            .into_iter()
            .filter(|c| c.customizable)
            .map(|c| c.id)
            .filter(|i| *i != d.id)
            .collect();
        ids.insert(d.index.min(ids.len()), d.id.clone());
        // Non-customizable columns (task name) stay first.
        let mut all: Vec<String> = ctx
            .all_columns()
            .into_iter()
            .filter(|c| !c.customizable)
            .map(|c| c.id)
            .collect();
        all.extend(ids);
        ctx.set_column_order(all);
    });
    view! {
        <Drawer open=ctx.customize_open size="xs" class="pl-customize-drawer" style=format!("top:{top}px")>
            <IconButton
                label="Close button"
                variant=ButtonVariant::Ghost
                class="pl-customize-drawer__close"
                on:click=move |_| ctx.customize_open.set(false)
            >
                <Icon icon=IconName::ArrowToRight />
            </IconButton>
            <div class="pl-customize-drawer__header">
                <h2 class="pl-drawer__title">"Customize"</h2>
            </div>
            <div class="pl-separator"></div>
            <div class="pl-customize-drawer__body">
                <crate::features::onboarding::BundleGate bundle=planio_core::models::features::Bundle::Fields><crate::features::fields::CustomizeFields scope=Signal::derive(move || ctx.scope_key()) board=board /></crate::features::onboarding::BundleGate>
                <h4 class="pl-heading pl-heading--xs">{if board { "Card fields" } else { "Columns" }}</h4>
                <div class="pl-customize-drawer__list" data-dnd-container="column" data-dnd-id="columns">
                    {move || {
                        let cols: Vec<_> = ctx.all_columns().into_iter().filter(|c| c.customizable).collect();
                        let placeholder = dnd.placeholder_in("column", "columns");
                        let dragged = dnd.active.with(|a| a.as_ref().map(|a| a.id.clone()));
                        let mut out = Vec::new();
                        let mut visible_index = 0;
                        for c in cols {
                            let is_src = dragged.as_deref() == Some(c.id.as_str());
                            if !is_src {
                                if placeholder == Some(visible_index) {
                                    out.push(view! { <div class="pl-dnd-placeholder pl-dnd-placeholder--field"></div> }.into_any());
                                }
                                visible_index += 1;
                            }
                            let id = c.id.clone();
                            let id2 = c.id.clone();
                            let name = c.task_column.name.clone();
                            let disabled = c.disabled;
                            out.push(
                                view! {
                                    <div
                                        class="pl-custom-field"
                                        class:pl-dnd-source=is_src
                                        data-dnd-item="column"
                                        data-dnd-id=c.id.clone()
                                        on:pointerdown=move |e| {
                                            let Some(el) = leptos::prelude::event_target::<web_sys::Element>(&e).closest(".pl-custom-field").ok().flatten() else { return };
                                            let label = name.clone();
                                            dnd.start(&e, "column", id.clone(), label, el, on_drop);
                                        }
                                    >
                                        <Icon icon=IconName::GridVertical color="fg.muted" size=IconSize::Sm />
                                        <span class="pl-custom-field__label">{c.task_column.name.clone()}</span>
                                        <Switch
                                            palette=Palette::Teal
                                            label=c.task_column.name.clone()
                                            checked=!disabled
                                            on_change=Callback::new(move |on: bool| ctx.set_column_disabled(&id2, !on))
                                        />
                                    </div>
                                }
                                .into_any(),
                            );
                        }
                        if let Some(p) = placeholder
                            && p >= visible_index
                        {
                            out.push(view! { <div class="pl-dnd-placeholder pl-dnd-placeholder--field"></div> }.into_any());
                        }
                        out
                    }}
                </div>
                <crate::features::onboarding::BundleGate bundle=planio_core::models::features::Bundle::Automation><crate::features::automation::TimeColumnToggle /></crate::features::onboarding::BundleGate>
            </div>
            <DragGhost dnd=dnd />
        </Drawer>
        <crate::features::fields::FieldDialog />
    }
}

/// `DeleteTaskSectionModal`: keep or delete the section's tasks.
#[component]
pub fn DeleteSectionDialog() -> impl IntoView {
    let ctx = use_view();
    let open = RwSignal::new(false);
    let choice = RwSignal::new(1u8);
    Effect::new(move |_| {
        let o = ctx.delete_modal.with(Option::is_some);
        if o {
            choice.set(1);
        }
        if open.get_untracked() != o {
            open.set(o);
        }
    });
    Effect::new(move |_| {
        if !open.get() && ctx.delete_modal.with_untracked(Option::is_some) {
            ctx.delete_modal.set(None);
        }
    });
    let section = move || ctx.delete_modal.get().and_then(|id| ctx.section(&id));
    let counts = move || {
        ctx.delete_modal
            .get()
            .map(|id| ctx.section_task_counts(&id))
            .unwrap_or_default()
    };
    let delete = move |_| {
        let Some(id) = ctx.delete_modal.get_untracked() else {
            return;
        };
        open.set(false);
        if choice.get_untracked() == 1 {
            ctx.delete_section_keep_tasks(&id);
        } else {
            ctx.delete_section_delete_tasks(&id);
        }
    };
    view! {
        <Dialog open=open size="lg">
            <DialogHeader>
                <DialogTitle>"Are you sure you want to delete this section?"</DialogTitle>
            </DialogHeader>
            <DialogCloseButton />
            <DialogBody>
                <div class="pl-delete-section">
                    <p>
                        "This section "
                        <strong>{move || section().map(|s| s.name).unwrap_or_default()}</strong>
                        {move || {
                            let (done, todo) = counts();
                            format!(" includes {done} completed tasks and {todo} incomplete tasks.")
                        }}
                    </p>
                    <div class="pl-radio-group pl-palette-teal" role="radiogroup">
                        {[1u8, 2u8]
                            .into_iter()
                            .map(|v| {
                                view! {
                                    <label class="pl-radio" data-state=move || if choice.get() == v { "checked" } else { "unchecked" }>
                                        <input
                                            type="radio"
                                            name="delete-section"
                                            class="pl-radio__input"
                                            prop:checked=move || choice.get() == v
                                            on:change=move |_| choice.set(v)
                                        />
                                        <span class="pl-radio__control"></span>
                                        <span class="pl-radio__label">
                                            {move || {
                                                let (d, t) = counts();
                                                let n = d + t;
                                                if v == 1 {
                                                    format!("Delete this section and keep this {n} task")
                                                } else {
                                                    format!("Delete this section and delete this {n} task")
                                                }
                                            }}
                                        </span>
                                    </label>
                                }
                            })
                            .collect_view()}
                    </div>
                </div>
            </DialogBody>
            <div class="pl-separator"></div>
            <DialogFooter>
                <Button variant=ButtonVariant::Outline on:click=move |_| open.set(false)>
                    "Cancel"
                </Button>
                <Button palette=Palette::Red style="margin-left:var(--spacing-2)" on:click=delete>
                    "Delete section"
                </Button>
            </DialogFooter>
        </Dialog>
    }
}
