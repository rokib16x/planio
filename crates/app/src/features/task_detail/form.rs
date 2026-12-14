//! Task detail form: parent task, task name, assignee, due date, projects,
//! priority, tags, description, subtasks and attachments.

use std::time::Duration;

use leptos::{html, prelude::*};
use serde_json::Value;

use super::{
    Ctx,
    attachments::{AttachMenu, NewBox, Thumbnail, UploadingBox},
    data::{Cmd, is_temp},
    header::attach_to_task,
    search::{Lead, SearchItem, SearchList, search_keydown},
    time, use_click_outside,
};
use crate::{
    components::ui::{
        Avatar, AvatarSize, Button, ButtonSize, ButtonVariant, DatePicker, Icon, IconButton,
        IconName, IconSize, Menu, MenuItem, MenuSeparator, MenuTrigger, Placement, Popover,
        PopoverTrigger, Tooltip, TooltipSize, popover::use_popover, token,
    },
    features::{
        editor::{DescriptionToolbar, Editor, EditorHandle, EditorPlaceholder, default_doc},
        file_viewer::use_file_viewer,
        task_views::dnd::{self, Dnd, DragGhost},
    },
    state::entities::{OrderKey, Task},
};

/// A labeled form row.
#[component]
pub fn Row(
    #[prop(into)] label: String,
    #[prop(into, optional)] class: String,
    children: Children,
) -> impl IntoView {
    view! {
        <div class=format!("pl-td-row {class}")>
            <div class="pl-td-row__label">
                <span>{label}</span>
            </div>
            <div class="pl-td-row__content">{children()}</div>
        </div>
    }
}

/// Teammate display data from the workspace (global) or task (entity) stores.
pub fn teammate_of(cmd: Cmd, id: &str) -> Option<(String, String, String)> {
    if id.is_empty() {
        return None;
    }
    cmd.g
        .teammates
        .get(id)
        .map(|t| (t.name, t.image, t.email))
        .or_else(|| cmd.e.teammates.get(id).map(|t| (t.name, t.image, t.email)))
}

/// Teammates you can pick (workspace teammates), filtered by name/email.
pub fn teammate_items(cmd: Cmd, query: &str, exclude: &[String]) -> Vec<SearchItem> {
    let q = query.trim().to_lowercase();
    cmd.g
        .teammates
        .all()
        .into_iter()
        .filter(|t| !exclude.contains(&t.id))
        .filter(|t| {
            q.is_empty()
                || t.name.to_lowercase().contains(&q)
                || t.email.to_lowercase().contains(&q)
        })
        .take(10)
        .map(|t| {
            SearchItem::new(t.id.clone(), t.name.clone())
                .lead(Lead::Avatar {
                    name: t.name.clone(),
                    image: t.image.clone(),
                })
                .subtitle(t.email.clone())
        })
        .collect()
}

#[component]
pub fn Form() -> impl IntoView {
    let ctx = expect_context::<Ctx>();
    let cmd = expect_context::<Cmd>();
    let is_subtask = Memo::new(move |_| {
        cmd.e.tasks.with(&ctx.task_id.get(), |t| {
            t.is_some_and(|t| !t.task_parent_id.is_empty())
        })
    });
    view! {
        <div class="pl-td-form">
            <ParentTask />
            <TaskName />
            <div class="pl-td-rows">
                <Assignee />
                <DueDate />
                <crate::features::onboarding::BundleGate bundle=planio_core::models::features::Bundle::Automation><crate::features::automation::TaskAutomationFields task_id=ctx.task_id /></crate::features::onboarding::BundleGate>
                <crate::features::planning::task_actions::TaskPlanningFields task_id=ctx.task_id />
                <Show when=move || !is_subtask.get()>
                    <Projects />
                </Show>
                <Priority />
                <Tags />
                <crate::features::onboarding::BundleGate bundle=planio_core::models::features::Bundle::Fields><crate::features::fields::TaskFieldsSection task_id=ctx.task_id /></crate::features::onboarding::BundleGate>
                <Description />
                <Subtasks />
                <Attachments />
            </div>
            <crate::features::notify::history::TaskActivity />
        </div>
    }
}

/// Link to the parent task (subtasks only).
#[component]
fn ParentTask() -> impl IntoView {
    let ctx = expect_context::<Ctx>();
    let cmd = expect_context::<Cmd>();
    let parent_id = Memo::new(move |_| {
        let id = ctx.task_id.get();
        cmd.e
            .tasks
            .with(&id, |t| t.map(|t| t.task_parent_id.clone()))
            .filter(|p| !p.is_empty())
    });
    view! {
        {move || {
            parent_id
                .get()
                .map(|pid| {
                    let name_id = pid.clone();
                    let name = move || cmd.e.tasks.with(&name_id, |t| t.map(|t| t.name.clone())).unwrap_or_default();
                    view! {
                        <div class="pl-td-parent">
                            <Tooltip content="Parent's notes and comments." size=TooltipSize::Sm>
                                <span class="pl-td-parent__link" on:click=move |_| ctx.open_task(&pid)>
                                    {name}
                                </span>
                                <Icon icon=IconName::ChevronRight color="fg.muted" size=IconSize::Sm />
                            </Tooltip>
                        </div>
                    }
                })
        }}
    }
}

/// Debounce `f` by `ms`: returns a function that (re)schedules it.
fn debounced<T: Clone + Send + Sync + 'static>(
    ms: u64,
    f: impl Fn(T) + Clone + Send + Sync + 'static,
) -> impl Fn(T) + Clone {
    let seq = StoredValue::new(0u64);
    move |v: T| {
        seq.update_value(|s| *s += 1);
        let mine = seq.get_value();
        let f = f.clone();
        set_timeout(
            move || {
                if seq.try_get_value() == Some(mine) {
                    f(v);
                }
            },
            Duration::from_millis(ms),
        );
    }
}

/// Task name: a borderless auto-growing textarea, saved 500 ms after typing.
#[component]
fn TaskName() -> impl IntoView {
    let ctx = expect_context::<Ctx>();
    let cmd = expect_context::<Cmd>();
    let value = RwSignal::new(String::new());
    let focused = RwSignal::new(false);
    let area = NodeRef::<html::Textarea>::new();
    // Follow the store unless the user is typing.
    Effect::new(move |_| {
        let name = cmd
            .e
            .tasks
            .with(&ctx.task_id.get(), |t| t.map(|t| t.name.clone()))
            .unwrap_or_default();
        if !focused.get_untracked() {
            value.set(name);
        }
    });
    let initial = cmd
        .e
        .tasks
        .with_untracked_name(&ctx.task_id.get_untracked());
    value.set(initial);
    let save = debounced(500, move |v: String| {
        cmd.set_name(&ctx.task_id.get_untracked(), v)
    });
    // Grow with the content.
    Effect::new(move |_| {
        value.track();
        if let Some(el) = area.get() {
            let el: &web_sys::HtmlElement = &el;
            let _ = el.style().set_property("height", "auto");
            let h = el.scroll_height();
            let _ = el.style().set_property("height", &format!("{h}px"));
        }
    });
    view! {
        <div class="pl-td-name">
            <textarea
                node_ref=area
                class="pl-td-name__input"
                rows="1"
                placeholder="Write a task name"
                prop:value=move || value.get()
                on:input=move |ev| {
                    let v = event_target_value(&ev).replace('\n', " ");
                    value.set(v.clone());
                    save(v);
                }
                on:keydown=move |ev| {
                    if ev.key() == "Enter" {
                        ev.prevent_default();
                    }
                }
                on:focus=move |_| focused.set(true)
                on:blur=move |_| focused.set(false)
            ></textarea>
        </div>
    }
}

trait NameLookup {
    fn with_untracked_name(&self, id: &str) -> String;
}
impl NameLookup for crate::state::EntityStore<Task> {
    fn with_untracked_name(&self, id: &str) -> String {
        untrack(|| self.with(id, |t| t.map(|t| t.name.clone()))).unwrap_or_default()
    }
}

/// Assignee row.
#[component]
fn Assignee() -> impl IntoView {
    let ctx = expect_context::<Ctx>();
    let cmd = expect_context::<Cmd>();
    let editing = RwSignal::new(false);
    let assignee_id = Memo::new(move |_| {
        cmd.e
            .tasks
            .with(&ctx.task_id.get(), |t| t.map(|t| t.assignee_id.clone()))
            .unwrap_or_default()
    });
    let who = move || teammate_of(cmd, &assignee_id.get());
    view! {
        <Row label="Assignee">
            {move || {
                if editing.get() {
                    view! {
                        <TeammatePicker
                            placeholder="Name or email"
                            on_pick=Callback::new(move |id: String| {
                                editing.set(false);
                                cmd.assign(&ctx.task_id.get_untracked(), &id);
                            })
                            on_close=Callback::new(move |_| editing.set(false))
                        />
                    }
                        .into_any()
                } else {
                    view! {
                        <Button
                            variant=ButtonVariant::Ghost
                            size=ButtonSize::Sm
                            class="pl-td-field-button pl-hover-reveal"
                            on:click=move |_| editing.set(true)
                        >
                            {move || match who() {
                                Some((name, image, _)) => {
                                    view! {
                                        <Avatar name=name.clone() src=image size=AvatarSize::Xs />
                                        <span class="pl-td-field-button__text">{name}</span>
                                        <span
                                            class="pl-td-clear pl-hover-reveal__target"
                                            role="button"
                                            aria-label="Remove assignee"
                                            on:click=move |ev| {
                                                ev.stop_propagation();
                                                cmd.unassign(&ctx.task_id.get_untracked());
                                            }
                                        >
                                            <Icon icon=IconName::X color="fg.muted" size=IconSize::Sm />
                                        </span>
                                    }
                                        .into_any()
                                }
                                None => {
                                    view! {
                                        <Avatar size=AvatarSize::Xs />
                                        <span class="pl-td-field-button__text pl-td-field-button__text--muted">
                                            "No assignee"
                                        </span>
                                    }
                                        .into_any()
                                }
                            }}
                        </Button>
                    }
                        .into_any()
                }
            }}
        </Row>
    }
}

/// An inline input with a teammate search list (assignee, subtask assignee).
#[component]
pub fn TeammatePicker(
    #[prop(into)] placeholder: String,
    on_pick: Callback<String>,
    on_close: Callback<()>,
    #[prop(into, optional)] exclude: Signal<Vec<String>>,
    #[prop(optional)] placement: Placement,
) -> impl IntoView {
    let cmd = expect_context::<Cmd>();
    let query = RwSignal::new(String::new());
    let index = RwSignal::new(0usize);
    let input = NodeRef::<html::Input>::new();
    let items = Signal::derive(move || teammate_items(cmd, &query.get(), &exclude.get()));
    Effect::new(move |_| {
        if let Some(el) = input.get() {
            let _ = el.focus();
        }
    });
    let select = Callback::new(move |id: String| {
        query.set(String::new());
        on_pick.run(id);
    });
    view! {
        <div class="pl-td-picker">
            <input
                node_ref=input
                class="pl-td-picker__input"
                placeholder=placeholder
                prop:value=move || query.get()
                on:input=move |ev| {
                    query.set(event_target_value(&ev));
                    index.set(0);
                }
                on:keydown=move |ev| {
                    search_keydown(&ev, &items.get_untracked(), index, select, move || on_close.run(()));
                }
                on:blur=move |_| {
                    let _ = on_close.try_run(());
                }
            />
            <SearchList
                anchor=input
                open=Signal::from(true)
                items=items
                index=index
                on_select=select
                placement=placement
                empty_text="No teammates found"
            />
        </div>
    }
}

/// The due date popover body (date picker with due time).
#[component]
pub fn DueDatePopoverBody(task_id: Signal<String>) -> impl IntoView {
    let cmd = expect_context::<Cmd>();
    let pop = use_popover();
    let due = Signal::derive(move || {
        cmd.e
            .tasks
            .with(&task_id.get(), |t| {
                t.map(|t| (t.due_date.clone(), t.due_time.clone()))
            })
            .unwrap_or_default()
    });
    let date = Signal::derive(move || time::local_date(&due.get().0));
    let editing_time = RwSignal::new(false);
    let show_time = Memo::new(move |_| editing_time.get() || !due.with(|d| d.1.is_empty()));
    let today = time::today();
    let close = move || {
        if let Some(p) = pop {
            p.open.set(false);
        }
    };
    view! {
        <div class="pl-due-popover" on:click=|ev| ev.stop_propagation()>
            <DatePicker
                value=date
                on_change=Callback::new(move |d: Option<chrono::NaiveDate>| {
                    cmd.set_due_date(&task_id.get_untracked(), d);
                    close();
                })
                min=today - chrono::Duration::days(365)
                max=today + chrono::Duration::days(365)
            />
            <div class="pl-due-popover__footer" data-column=move || editing_time.get().then_some("")>
                {move || {
                    if show_time.get() {
                        let current = due.get_untracked().1;
                        let current_label = time::format_due_time(&current);
                        view! {
                            <div class="pl-due-time">
                                <Icon icon=IconName::Time color="fg.muted" />
                                <span class="pl-due-time__label">"Due time"</span>
                                <select
                                    class="pl-due-time__select"
                                    on:change=move |ev| {
                                        let v = event_target_value(&ev);
                                        if let Some((_, t)) = time::time_choices().into_iter().find(|(l, _)| *l == v) {
                                            cmd.set_due_time(&task_id.get_untracked(), Some(t));
                                        }
                                    }
                                >
                                    <option value="" selected=current.is_empty()>"--"</option>
                                    {time::time_choices()
                                        .into_iter()
                                        .map(|(label, t)| {
                                            let sel = !current.is_empty() && time_label_matches(&current_label, t);
                                            view! { <option value=label.clone() selected=sel>{label.clone()}</option> }
                                        })
                                        .collect_view()}
                                </select>
                                <span
                                    class="pl-td-clear"
                                    role="button"
                                    aria-label="Remove due time"
                                    on:click=move |_| {
                                        editing_time.set(false);
                                        cmd.set_due_time(&task_id.get_untracked(), None);
                                    }
                                >
                                    <Icon icon=IconName::X color="fg.muted" />
                                </span>
                            </div>
                        }
                            .into_any()
                    } else {
                        view! {
                            <Tooltip content="Add due time" size=TooltipSize::Sm>
                                <IconButton
                                    label="due time"
                                    variant=ButtonVariant::Ghost
                                    on:mousedown=|ev: leptos::ev::MouseEvent| ev.prevent_default()
                                    on:click=move |_| editing_time.set(true)
                                >
                                    <Icon icon=IconName::Time color="fg.muted" />
                                </IconButton>
                            </Tooltip>
                        }
                            .into_any()
                    }
                }}
                <Button
                    variant=ButtonVariant::Ghost
                    size=ButtonSize::Sm
                    class="pl-due-popover__clear"
                    on:click=move |_| {
                        cmd.set_due_date(&task_id.get_untracked(), None);
                        close();
                    }
                >
                    "Clear"
                </Button>
            </div>
        </div>
    }
}

fn time_label_matches(formatted: &str, t: chrono::NaiveTime) -> bool {
    // Both are formatted with the clock preference.
    formatted == crate::components::ui::dates::date_prefs().time(t)
}

/// Due date row.
#[component]
fn DueDate() -> impl IntoView {
    let ctx = expect_context::<Ctx>();
    let cmd = expect_context::<Cmd>();
    let due = Memo::new(move |_| {
        cmd.e
            .tasks
            .with(&ctx.task_id.get(), |t| {
                t.map(|t| (t.due_date.clone(), t.due_time.clone()))
            })
            .unwrap_or_default()
    });
    view! {
        <Row label="Due date">
            <Popover placement=Placement::BottomStart auto_width=true>
                <PopoverTrigger slot>
                    <span class="pl-button pl-button--ghost pl-button--sm pl-td-field-button pl-hover-reveal" role="button">
                        <Icon icon=IconName::Calendar color="fg.muted" size=IconSize::Xl />
                        {move || {
                            let (d, t) = due.get();
                            if d.is_empty() {
                                view! { <span class="pl-td-due pl-td-due--empty">"No due date"</span> }.into_any()
                            } else {
                                let late = time::is_before_today(&d);
                                let text = if t.is_empty() {
                                    time::format_due_date(&d)
                                } else {
                                    format!("{}, {}", time::format_due_date(&d), time::format_due_time(&t))
                                };
                                view! {
                                    <span class="pl-td-due" data-late=late.then_some("")>{text}</span>
                                    <span
                                        class="pl-td-clear pl-hover-reveal__target"
                                        role="button"
                                        aria-label="Remove due date"
                                        on:click=move |ev| {
                                            ev.stop_propagation();
                                            cmd.set_due_date(&ctx.task_id.get_untracked(), None);
                                        }
                                    >
                                        <Icon icon=IconName::X color="fg.muted" size=IconSize::Sm />
                                    </span>
                                }
                                    .into_any()
                            }
                        }}
                    </span>
                </PopoverTrigger>
                <DueDatePopoverBody task_id=ctx.task_id />
            </Popover>
        </Row>
    }
}

/// Projects row (with each project's section).
#[component]
fn Projects() -> impl IntoView {
    let ctx = expect_context::<Ctx>();
    let cmd = expect_context::<Cmd>();
    let project_tasks = Memo::new(move |_| {
        let id = ctx.task_id.get();
        cmd.e
            .project_tasks
            .all()
            .into_iter()
            .filter(|p| p.task_id == id)
            .collect::<Vec<_>>()
    });
    // Sections for every project.
    Effect::new(move |_| {
        for pt in project_tasks.get() {
            cmd.load_sections(&pt.project_id);
        }
    });
    view! {
        <Row label="Projects">
            <div class="pl-td-projects">
                <For each=move || project_tasks.get() key=|p| (p.id.clone(), p.project_task_section_id.clone()) let:pt>
                    <ProjectRow project_task_id=pt.id.clone() project_id=pt.project_id.clone() />
                </For>
                {move || {
                    if ctx.projects_input.get() {
                        view! { <ProjectInput /> }.into_any()
                    } else if project_tasks.with(Vec::is_empty) {
                        view! {
                            <Button
                                variant=ButtonVariant::Ghost
                                size=ButtonSize::Sm
                                class="pl-td-field-button"
                                on:click=move |_| ctx.projects_input.set(true)
                            >
                                "Add to projects"
                            </Button>
                        }
                            .into_any()
                    } else {
                        ().into_any()
                    }
                }}
            </div>
        </Row>
    }
}

#[component]
fn ProjectRow(project_task_id: String, project_id: String) -> impl IntoView {
    let ctx = expect_context::<Ctx>();
    let cmd = expect_context::<Cmd>();
    let pid = StoredValue::new(project_id);
    let ptid = StoredValue::new(project_task_id);
    let name = move || {
        cmd.g
            .projects
            .with(&pid.get_value(), |p| p.map(|p| p.name.clone()))
            .unwrap_or_default()
    };
    let color = move || token(&cmd.g.project_color(&pid.get_value()));
    let section_id = move || {
        cmd.e
            .project_tasks
            .with(&ptid.get_value(), |p| {
                p.map(|p| p.project_task_section_id.clone())
            })
            .unwrap_or_default()
    };
    let sections = move || {
        let p = pid.get_value();
        let mut v: Vec<_> = cmd
            .e
            .project_task_sections
            .all()
            .into_iter()
            .filter(|s| s.project_id == p)
            .collect();
        v.sort_by(|a, b| {
            OrderKey::new(a.position, &a.created_at)
                .order(&OrderKey::new(b.position, &b.created_at))
        });
        v
    };
    let section_name = move || {
        let sid = section_id();
        cmd.e
            .project_task_sections
            .with(&sid, |s| s.map(|s| s.name.clone()))
            .unwrap_or_else(|| "Untitled section".into())
    };
    view! {
        <div class="pl-td-project">
            <a class="pl-button pl-button--ghost pl-button--sm pl-td-project__name" href=move || format!("/projects/{}/list", pid.get_value())>
                <span class="pl-td-project__swatch" style=move || format!("background:{}", color())></span>
                <span>{name}</span>
            </a>
            <Menu placement=Placement::BottomStart>
                <MenuTrigger slot>
                    <Button variant=ButtonVariant::Ghost size=ButtonSize::Xs class="pl-td-project__section">
                        {section_name}
                        <Icon icon=IconName::ChevronDown color="fg.muted" />
                    </Button>
                </MenuTrigger>
                {move || {
                    let current = section_id();
                    sections()
                        .into_iter()
                        .map(|s| {
                            let sid = s.id.clone();
                            let checked = s.id == current;
                            view! {
                                <MenuItem on_select=move || cmd.set_project_section(&ptid.get_value(), &sid)>
                                    <span class="pl-menu-item__text">{s.name.clone()}</span>
                                    {checked.then(|| view! { <Icon icon=IconName::Check color="fg.muted" size=IconSize::Sm /> })}
                                </MenuItem>
                            }
                        })
                        .collect_view()
                }}
            </Menu>
            <IconButton label="Remove from project" variant=ButtonVariant::Ghost size=ButtonSize::Xs on:click=move |_| cmd.remove_from_project(&ptid.get_value())>
                <Icon icon=IconName::X color="fg.muted" />
            </IconButton>
            <IconButton label="Add to another project" variant=ButtonVariant::Ghost size=ButtonSize::Xs on:click=move |_| ctx.projects_input.set(true)>
                <Icon icon=IconName::Plus color="fg.muted" />
            </IconButton>
        </div>
    }
}

/// "Add to a Project" with a project search list.
#[component]
fn ProjectInput() -> impl IntoView {
    let ctx = expect_context::<Ctx>();
    let cmd = expect_context::<Cmd>();
    let query = RwSignal::new(String::new());
    let index = RwSignal::new(0usize);
    let input = NodeRef::<html::Input>::new();
    let items = Signal::derive(move || {
        let q = query.get().trim().to_lowercase();
        let id = ctx.task_id.get();
        let taken: Vec<String> = cmd
            .e
            .project_tasks
            .all()
            .into_iter()
            .filter(|p| p.task_id == id)
            .map(|p| p.project_id)
            .collect();
        cmd.g
            .projects
            .all()
            .into_iter()
            .filter(|p| !taken.contains(&p.id))
            .filter(|p| q.is_empty() || p.name.to_lowercase().contains(&q))
            .take(10)
            .map(|p| {
                SearchItem::new(p.id.clone(), p.name.clone())
                    .lead(Lead::Color(token(&cmd.g.project_color(&p.id))))
            })
            .collect::<Vec<_>>()
    });
    Effect::new(move |_| {
        if let Some(el) = input.get() {
            let _ = el.focus();
        }
    });
    let close = move || ctx.projects_input.set(false);
    let select = Callback::new(move |pid: String| {
        close();
        cmd.add_to_project(&ctx.task_id.get_untracked(), &pid);
    });
    view! {
        <div class="pl-td-project-input">
            <input
                node_ref=input
                class="pl-input pl-input--sm pl-td-project-input__input"
                placeholder="Add to a Project"
                prop:value=move || query.get()
                on:input=move |ev| {
                    query.set(event_target_value(&ev));
                    index.set(0);
                }
                on:keydown=move |ev| {
                    search_keydown(&ev, &items.get_untracked(), index, select, close);
                }
                on:blur=move |_| close()
            />
            <SearchList anchor=input open=Signal::from(true) items=items index=index on_select=select empty_text="No projects found" />
        </div>
    }
}

/// Priority (the task's `taskPriority`, as shown in the task lists).
#[component]
fn Priority() -> impl IntoView {
    let ctx = expect_context::<Ctx>();
    let cmd = expect_context::<Cmd>();
    Effect::new(move |_| cmd.load_priorities());
    let current = Memo::new(move |_| {
        cmd.e
            .tasks
            .with(&ctx.task_id.get(), |t| {
                t.map(|t| t.task_priority_id.clone())
            })
            .unwrap_or_default()
    });
    let chip = move || {
        let id = current.get();
        if id.is_empty() {
            return None;
        }
        cmd.priorities
            .with(|ps| ps.iter().find(|p| p.id == id).cloned())
    };
    view! {
        <Row label="Priority">
            <Menu placement=Placement::BottomStart>
                <MenuTrigger slot>
                    <Button variant=ButtonVariant::Ghost size=ButtonSize::Sm class="pl-td-field-button">
                        {move || match chip() {
                            Some(p) => {
                                let bg = p.color.as_ref().map(|c| token(&c.color)).unwrap_or_default();
                                view! { <span class="pl-td-priority" style=format!("background:{bg}")>{p.name.clone()}</span> }.into_any()
                            }
                            None => view! { <span class="pl-td-field-button__text--muted">"No priority"</span> }.into_any(),
                        }}
                    </Button>
                </MenuTrigger>
                {move || {
                    cmd.priorities
                        .get()
                        .into_iter()
                        .map(|p| {
                            let id = p.id.clone();
                            let bg = p.color.as_ref().map(|c| token(&c.color)).unwrap_or_default();
                            view! {
                                <MenuItem on_select=move || cmd.set_priority(&ctx.task_id.get_untracked(), Some(id.clone()))>
                                    <span class="pl-td-priority" style=format!("background:{bg}")>{p.name.clone()}</span>
                                </MenuItem>
                            }
                        })
                        .collect_view()
                }}
                <MenuSeparator />
                <MenuItem on_select=move || cmd.set_priority(&ctx.task_id.get_untracked(), None)>"Clear"</MenuItem>
            </Menu>
        </Row>
    }
}

/// Tags: chips with ✕, "+" opens a search with "Create tag".
#[component]
fn Tags() -> impl IntoView {
    let ctx = expect_context::<Ctx>();
    let cmd = expect_context::<Cmd>();
    let task_tags = Memo::new(move |_| {
        let id = ctx.task_id.get();
        cmd.e
            .task_tags
            .all()
            .into_iter()
            .filter(|t| t.task_id == id)
            .collect::<Vec<_>>()
    });
    view! {
        <Row label="Tags">
            <div class="pl-td-tags">
                <For each=move || task_tags.get() key=|t| t.id.clone() let:tt>
                    {
                        let tag_id = StoredValue::new(tt.tag_id.clone());
                        let ttid = tt.id.clone();
                        let tag = move || cmd.e.tags.get(&tag_id.get_value());
                        let bg = move || {
                            tag()
                                .and_then(|t| cmd.e.colors.get(&t.color_id))
                                .map(|c| token(&c.color))
                                .unwrap_or_else(|| token("gray.100"))
                        };
                        view! {
                            <span class="pl-tag-chip" style=move || format!("background:{}", bg())>
                                <span class="pl-tag-chip__name">{move || tag().map(|t| t.name).unwrap_or_default()}</span>
                                <span
                                    class="pl-tag-chip__x"
                                    role="button"
                                    aria-label="Remove tag"
                                    on:click=move |_| cmd.remove_task_tag(&ttid)
                                >
                                    <Icon icon=IconName::X color="fg.muted" size=IconSize::Sm />
                                </span>
                            </span>
                        }
                    }
                </For>
                {move || {
                    if ctx.tags_input.get() {
                        view! { <TagInput /> }.into_any()
                    } else {
                        view! {
                            <IconButton label="Add tags" variant=ButtonVariant::Ghost size=ButtonSize::Xs on:click=move |_| ctx.tags_input.set(true)>
                                <Icon icon=IconName::Plus color="fg.muted" />
                            </IconButton>
                        }
                            .into_any()
                    }
                }}
            </div>
        </Row>
    }
}

const CREATE_KEY: &str = "__create__";

#[component]
fn TagInput() -> impl IntoView {
    let ctx = expect_context::<Ctx>();
    let cmd = expect_context::<Cmd>();
    let query = RwSignal::new(String::new());
    let index = RwSignal::new(0usize);
    let loading = RwSignal::new(true);
    let found = RwSignal::new(Vec::<crate::state::entities::Tag>::new());
    let input = NodeRef::<html::Input>::new();
    let search = debounced(300, move |q: String| {
        leptos::task::spawn_local(async move {
            let list = cmd.search_tags(q).await;
            found.try_set(list);
            loading.try_set(false);
        });
    });
    {
        let search = search.clone();
        Effect::new(move |_| {
            loading.set(true);
            search(query.get());
        });
    }
    let items = Signal::derive(move || {
        let id = ctx.task_id.get();
        let taken: Vec<String> = cmd
            .e
            .task_tags
            .all()
            .into_iter()
            .filter(|t| t.task_id == id)
            .map(|t| t.tag_id)
            .collect();
        let mut v: Vec<SearchItem> = found
            .get()
            .into_iter()
            .filter(|t| !taken.contains(&t.id))
            .map(|t| {
                let c = cmd
                    .e
                    .colors
                    .get(&t.color_id)
                    .map(|c| token(&c.color))
                    .unwrap_or_else(|| token("gray.200"));
                SearchItem::new(t.id.clone(), t.name.clone()).lead(Lead::Color(c))
            })
            .collect();
        let q = query.get();
        if !q.trim().is_empty() {
            v.push(
                SearchItem::new(CREATE_KEY, format!("Create tag for '{}'", q.trim()))
                    .lead(Lead::Icon(IconName::Plus, "primary"))
                    .action(),
            );
        }
        v
    });
    Effect::new(move |_| {
        if let Some(el) = input.get() {
            let _ = el.focus();
        }
    });
    let close = move || ctx.tags_input.set(false);
    let select = Callback::new(move |key: String| {
        let task = ctx.task_id.get_untracked();
        if key == CREATE_KEY {
            cmd.create_tag_and_add(&task, query.get_untracked());
        } else {
            cmd.add_tag(&task, &key);
        }
        query.set(String::new());
        close();
    });
    view! {
        <div class="pl-td-tag-input">
            <input
                node_ref=input
                class="pl-input pl-input--sm"
                placeholder="Add a tag"
                prop:value=move || query.get()
                on:input=move |ev| {
                    query.set(event_target_value(&ev));
                    index.set(0);
                }
                on:keydown=move |ev| {
                    search_keydown(&ev, &items.get_untracked(), index, select, close);
                }
                on:blur=move |_| close()
            />
            <SearchList anchor=input open=Signal::from(true) items=items index=index on_select=select loading=loading />
        </div>
    }
}

/// Description row (rich text editor).
#[component]
fn Description() -> impl IntoView {
    let ctx = expect_context::<Ctx>();
    let cmd = expect_context::<Cmd>();
    let focused = RwSignal::new(false);
    let container = NodeRef::<html::Div>::new();
    use_click_outside(container, move || focused.set(false));
    view! {
        <Row label="Description" class="pl-td-row--top">
            {move || {
                // Remount the editor per task id.
                let id = ctx.task_id.get();
                let handle = EditorHandle::new();
                let tid = id.clone();
                let value = Signal::derive(move || {
                    cmd.e.tasks.with(&tid, |t| t.map(|t| t.description.clone())).filter(|d| !d.is_null()).unwrap_or_else(default_doc)
                });
                let save_id = id.clone();
                view! {
                    <div
                        node_ref=container
                        class="pl-td-description"
                        data-focused=move || focused.get().then_some("")
                        on:focusin=move |_| focused.set(true)
                    >
                        <Editor
                            value=value
                            handle=handle
                            on_change=Callback::new(move |v: Value| cmd.set_description(&save_id, v))
                        />
                        <EditorPlaceholder
                            handle=handle
                            text="Add more detail to this task..."
                            hidden=Signal::derive(move || focused.get())
                            class="pl-td-description__placeholder"
                        />
                        <div class="pl-editor-toolbar">
                            <Show when=move || focused.get()>
                                <DescriptionToolbar handle=handle />
                            </Show>
                        </div>
                    </div>
                }
            }}
        </Row>
    }
}

/// Drag and drop of the subtask list (same feel as the task list rows).
#[derive(Clone, Copy)]
struct SubtaskDnd {
    dnd: Dnd,
    on_drop: Callback<dnd::Drop>,
    ids: Memo<Vec<String>>,
}

/// A subtask row or the drop placeholder.
#[derive(Clone, PartialEq)]
enum SubtaskEntry {
    Item(String),
    Placeholder,
}

/// Drag kind of subtask rows.
const SUBTASK: &str = "subtask";

/// Subtasks, in their manual order; reorder by dragging the grab
/// handle or with Alt+ArrowUp/Down on it (`moveSubtask`).
#[component]
fn Subtasks() -> impl IntoView {
    let ctx = expect_context::<Ctx>();
    let cmd = expect_context::<Cmd>();
    let ids = Memo::new(move |_| cmd.subtask_ids(&ctx.task_id.get()));
    let dnd = Dnd::new();
    let on_drop = Callback::new(move |d: dnd::Drop| {
        cmd.move_subtask(&ctx.task_id.get_untracked(), &d.id, d.index)
    });
    provide_context(SubtaskDnd { dnd, on_drop, ids });
    // The dragged row stays (hidden) at the end; the placeholder marks the target.
    let entries = move || {
        let ids = ids.get();
        let dragged = dnd.active.with(|a| {
            a.as_ref()
                .filter(|a| a.kind == SUBTASK)
                .map(|a| a.id.clone())
        });
        let Some(p) = dnd.placeholder_in(SUBTASK, &ctx.task_id.get()) else {
            return ids.into_iter().map(SubtaskEntry::Item).collect::<Vec<_>>();
        };
        let mut v: Vec<SubtaskEntry> = ids
            .iter()
            .filter(|i| Some(*i) != dragged.as_ref())
            .cloned()
            .map(SubtaskEntry::Item)
            .collect();
        v.insert(p.min(v.len()), SubtaskEntry::Placeholder);
        if let Some(d) = dragged.filter(|d| ids.contains(d)) {
            v.push(SubtaskEntry::Item(d));
        }
        v
    };
    view! {
        <div class="pl-td-subtasks" id="pl-td-subtasks">
            <Show when=move || !ids.with(Vec::is_empty)>
                <div class="pl-td-row__label">
                    <span>"Subtasks"</span>
                </div>
                <div class="pl-td-subtasks__list" data-dnd-container=SUBTASK data-dnd-id=move || ctx.task_id.get()>
                    <For
                        each=entries
                        key=|e| match e {
                            SubtaskEntry::Item(id) => id.clone(),
                            SubtaskEntry::Placeholder => "__placeholder".to_owned(),
                        }
                        let:entry
                    >
                        {match entry {
                            SubtaskEntry::Item(id) => view! { <SubtaskRow task_id=id /> }.into_any(),
                            SubtaskEntry::Placeholder => {
                                view! { <div class="pl-dnd-placeholder pl-dnd-placeholder--subtask"></div> }.into_any()
                            }
                        }}
                    </For>
                </div>
                <DragGhost dnd=dnd />
            </Show>
            <Button
                variant=ButtonVariant::Ghost
                size=ButtonSize::Xs
                class="pl-td-add-subtask"
                on:click=move |_| cmd.add_subtask(&ctx.task_id.get_untracked())
            >
                <Icon icon=IconName::Plus inherit=true />
                "Add subtask"
            </Button>
        </div>
    }
}

#[component]
fn SubtaskRow(task_id: String) -> impl IntoView {
    let ctx = expect_context::<Ctx>();
    let cmd = expect_context::<Cmd>();
    let id = StoredValue::new(task_id);
    let task = Memo::new(move |_| cmd.e.tasks.get(&id.get_value()));
    let completed = move || task.with(|t| t.as_ref().is_some_and(|t| t.completed));
    let transitioning = RwSignal::new(false);
    let input_focused = RwSignal::new(false);
    let value = RwSignal::new(task.get_untracked().map(|t| t.name).unwrap_or_default());
    let is_new = task.get_untracked().is_some_and(|t| t.is_new);
    let input = NodeRef::<html::Input>::new();
    let row = NodeRef::<html::Div>::new();
    Effect::new(move |_| {
        let name = task
            .with(|t| t.as_ref().map(|t| t.name.clone()))
            .unwrap_or_default();
        if !input_focused.get_untracked() {
            value.set(name);
        }
    });
    if is_new {
        Effect::new(move |_| {
            if let Some(el) = input.get() {
                let _ = el.focus();
            }
        });
    }
    let save = debounced(500, move |v: String| cmd.set_name(&id.get_value(), v));
    let toggle = move |ev: leptos::ev::MouseEvent| {
        ev.stop_propagation();
        let tid = id.get_value();
        if !completed() {
            transitioning.set(true);
            set_timeout(
                move || {
                    cmd.set_completed(&tid, true);
                    transitioning.try_set(false);
                },
                Duration::from_millis(1000),
            );
        } else {
            cmd.set_completed(&tid, false);
        }
    };
    // A new subtask left empty is deleted on click outside.
    use_click_outside(row, move || {
        if is_new
            && value.get_untracked().trim().is_empty()
            && task.get_untracked().is_some_and(|t| t.is_new)
        {
            cmd.delete_task(&id.get_value(), false);
        }
    });
    let sd = expect_context::<SubtaskDnd>();
    let dragging = move || sd.dnd.is_dragging(SUBTASK, &id.get_value());
    let on_grab_down = move |e: leptos::ev::PointerEvent| {
        let Some(el) = event_target::<web_sys::Element>(&e)
            .closest(".pl-td-subtask")
            .ok()
            .flatten()
        else {
            return;
        };
        if is_temp(&id.get_value()) {
            return;
        }
        e.stop_propagation();
        let name = task.get_untracked().map(|t| t.name).unwrap_or_default();
        sd.dnd
            .start(&e, SUBTASK, id.get_value(), name, el, sd.on_drop);
    };
    // Keyboard reordering on the handle: Alt+ArrowUp / Alt+ArrowDown.
    let on_grab_key = move |e: leptos::ev::KeyboardEvent| {
        if !(e.alt_key() && (e.key() == "ArrowUp" || e.key() == "ArrowDown")) {
            return;
        }
        e.prevent_default();
        let tid = id.get_value();
        let ids = sd.ids.get_untracked();
        let Some(i) = ids.iter().position(|x| *x == tid) else {
            return;
        };
        let to = if e.key() == "ArrowUp" {
            i.checked_sub(1)
        } else {
            (i + 1 < ids.len()).then_some(i + 1)
        };
        let Some(to) = to else { return };
        cmd.move_subtask(&ctx.task_id.get_untracked(), &tid, to);
        // The row re-renders in its new place: keep the focus on its handle.
        set_timeout(
            move || {
                if let Ok(Some(n)) = document().query_selector(&format!(
                    ".pl-td-subtask[data-dnd-id=\"{tid}\"] .pl-td-subtask__grab"
                )) {
                    let _ = wasm_bindgen::JsCast::unchecked_into::<web_sys::HtmlElement>(n).focus();
                }
            },
            Duration::from_millis(30),
        );
    };
    let assignee_open = RwSignal::new(false);
    let due_date = Memo::new(move |_| {
        task.with(|t| t.as_ref().map(|t| t.due_date.clone()))
            .unwrap_or_default()
    });
    let assignee_id = Memo::new(move |_| {
        task.with(|t| t.as_ref().map(|t| t.assignee_id.clone()))
            .unwrap_or_default()
    });
    view! {
        <div
            node_ref=row
            class="pl-td-subtask"
            class:pl-dnd-source=dragging
            data-dnd-item=SUBTASK
            data-dnd-id=id.get_value()
            data-focused=move || input_focused.get().then_some("")
            data-transitioning=move || transitioning.get().then_some("")
            on:click=move |_| {
                if !is_temp(&id.get_value()) && !sd.dnd.click_suppressed() {
                    ctx.open_task(&id.get_value());
                }
            }
        >
            <span
                class="pl-td-subtask__grab"
                role="button"
                tabindex="0"
                aria-label="Drag to reorder (Alt+Arrow keys)"
                on:pointerdown=on_grab_down
                on:keydown=on_grab_key
                on:click=|ev| ev.stop_propagation()
            >
                <Icon icon=IconName::GridVertical color="fg.muted" size=IconSize::Sm />
            </span>
            <span class="pl-td-subtask__check" role="checkbox" aria-checked=move || completed().to_string() on:click=toggle>
                {move || {
                    if transitioning.get() {
                        view! { <Icon icon=IconName::CheckCircle color="teal.100" /> }.into_any()
                    } else if completed() {
                        view! { <Icon icon=IconName::CheckCircleFilled color="teal.400" style="opacity:0.6" /> }.into_any()
                    } else {
                        view! { <Icon icon=IconName::CheckCircle color="gray.500" /> }.into_any()
                    }
                }}
            </span>
            <span class="pl-td-subtask__name" data-new=is_new.then_some("")>
                <span class="pl-td-subtask__sizer">{move || value.get()}</span>
                <input
                    node_ref=input
                    class="pl-td-subtask__input"
                    placeholder=move || if input_focused.get() { "Write a task name" } else { "" }
                    prop:value=move || value.get()
                    on:click=|ev| ev.stop_propagation()
                    on:input=move |ev| {
                        let v = event_target_value(&ev);
                        value.set(v.clone());
                        save(v);
                    }
                    on:focus=move |_| input_focused.set(true)
                    on:blur=move |_| input_focused.set(false)
                    on:keydown=move |ev| {
                        if ev.key() == "Enter" {
                            ev.prevent_default();
                            cmd.set_name(&id.get_value(), value.get_untracked());
                            cmd.add_subtask(&ctx.task_id.get_untracked());
                        }
                    }
                />
            </span>
            <span class="pl-td-subtask__right" on:click=|ev| ev.stop_propagation()>
                <span class="pl-td-subtask__item">
                    <Popover placement=Placement::BottomEnd auto_width=true>
                        <PopoverTrigger slot>
                            {move || {
                                let due = due_date.get();
                                if due.is_empty() {
                                    view! {
                                        <Tooltip content="Add a due date to this subtask" size=TooltipSize::Sm>
                                            <span class="pl-td-subtask__icon">
                                                <Icon icon=IconName::CalendarAlt color="fg.muted" />
                                            </span>
                                        </Tooltip>
                                    }
                                        .into_any()
                                } else {
                                    let late = time::is_before_today(&due);
                                    let tip = format!("Due in {} days", time::days_until(&due));
                                    view! {
                                        <Tooltip content=tip size=TooltipSize::Sm>
                                            <span class="pl-td-due pl-td-due--xs" data-late=late.then_some("")>{time::format_due_date(&due)}</span>
                                        </Tooltip>
                                    }
                                        .into_any()
                                }
                            }}
                        </PopoverTrigger>
                        <DueDatePopoverBody task_id=Signal::derive(move || id.get_value()) />
                    </Popover>
                </span>
                <span class="pl-td-subtask__item">
                    {move || {
                        if assignee_open.get() {
                            view! {
                                <TeammatePicker
                                    placeholder="Name or email"
                                    placement=Placement::BottomEnd
                                    on_pick=Callback::new(move |tm: String| {
                                        assignee_open.set(false);
                                        cmd.assign(&id.get_value(), &tm);
                                    })
                                    on_close=Callback::new(move |_| assignee_open.set(false))
                                />
                            }
                                .into_any()
                        } else {
                            let aid = assignee_id.get();
                            match teammate_of(cmd, &aid) {
                                Some((name, image, _)) => view! {
                                    <span class="pl-td-subtask__avatar" on:click=move |_| assignee_open.set(true)>
                                        <Avatar name=name src=image size=AvatarSize::Xs />
                                    </span>
                                }
                                    .into_any(),
                                None => view! {
                                    <Tooltip content="Assign this task" size=TooltipSize::Sm>
                                        <span class="pl-td-subtask__icon" on:click=move |_| assignee_open.set(true)>
                                            <Icon icon=IconName::User color="fg.muted" />
                                        </span>
                                    </Tooltip>
                                }
                                    .into_any(),
                            }
                        }
                    }}
                </span>
            </span>
        </div>
    }
}

/// Attachments row: thumbnails, uploads in progress and the "+" box.
#[component]
fn Attachments() -> impl IntoView {
    let ctx = expect_context::<Ctx>();
    let cmd = expect_context::<Cmd>();
    let viewer = use_file_viewer();
    let ids = Memo::new(move |_| ctx.task_file_ids());
    let media = crate::features::media::use_media();
    let link_ids = Memo::new(move |_| {
        media
            .map(|m| {
                m.task_links(&ctx.task_id.get())
                    .into_iter()
                    .map(|l| l.id)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default()
    });
    // The viewer pages through files and links.
    let all_ids = move || {
        let mut v = ids.get_untracked();
        v.extend(link_ids.get_untracked());
        v
    };
    let on_open = Callback::new(move |id: String| viewer.show(all_ids(), id));
    let on_delete = Callback::new(move |id: String| cmd.delete_file(&id));
    view! {
        <div class="pl-td-attachments">
            <For each=move || ids.get() key=|id| id.clone() let:id>
                <Thumbnail file_id=id on_open=on_open on_delete=on_delete />
            </For>
            <For each=move || link_ids.get() key=|id| id.clone() let:id>
                <crate::features::media::links::LinkCard link_id=id on_open=on_open cover_action=true />
            </For>
            <For each=move || ctx.uploads.get() key=|u| u.key let:u>
                {
                    let key = u.key;
                    let progress = Signal::derive(move || {
                        ctx.uploads.with(|v| v.iter().find(|x| x.key == key).map(|x| x.progress)).unwrap_or(100)
                    });
                    view! { <UploadingBox name=u.name.clone() progress=progress /> }
                }
            </For>
            <AttachMenu
                label="Attach a file."
                on_files=Callback::new(move |files| attach_to_task(ctx, cmd, files))
            >
                <NewBox />
            </AttachMenu>
        </div>
    }
}
