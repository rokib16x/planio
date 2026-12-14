//! Task actions: duplicate, follow-up, make a subtask of, convert to a
//! project, merge duplicates, print, milestone/approval, dependencies and the
//! start date (task detail).
//!
//! Creating mutations send a request id of their own (not the tab's), so this
//! tab's task subscriptions pick the new rows up like any other tab would.

use leptos::{prelude::*, task::spawn_local};
use leptos_router::hooks::{use_location, use_navigate};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{
    api::{
        DependencyTask, TaskDependencies, date_to_server, local_date, mutate, open_in_new_tab,
        query, set_task_dates,
    },
    graphql as q,
    live::refresh_project,
    project_actions::use_planning_ui,
};
use crate::{
    api::{Connection, handle_error},
    components::ui::{
        Button, ButtonSize, ButtonVariant, Checkbox, Dialog, DialogBody, DialogCloseButton,
        DialogFooter, DialogHeader, Field, Icon, IconButton, IconName, IconSize, Input, Palette,
        use_toasts,
    },
    features::task::dates,
    realtime::request_id_value,
    state::global::GlobalState,
};

/// Open state of the task dialogs (part of `PlanningUi`).
#[derive(Clone, Copy)]
pub struct TaskDialogs {
    pub duplicate: RwSignal<Option<String>>,
    pub follow_up: RwSignal<Option<String>>,
    pub convert: RwSignal<Option<String>>,
    /// A task picker for the task, and what the pick is for.
    pub pick: RwSignal<Option<(Pick, String)>>,
}

impl TaskDialogs {
    pub fn new() -> Self {
        Self {
            duplicate: RwSignal::new(None),
            follow_up: RwSignal::new(None),
            convert: RwSignal::new(None),
            pick: RwSignal::new(None),
        }
    }
}

impl Default for TaskDialogs {
    fn default() -> Self {
        Self::new()
    }
}

/// What a picked task is used for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pick {
    /// "Make a subtask of": the picked task becomes the parent.
    Parent,
    /// "Merge duplicate tasks": merge into the picked task.
    MergeInto,
    /// "Make dependent": the task waits on the picked task.
    BlockedBy,
    /// The picked task waits on this task.
    Blocking,
}

impl Pick {
    fn title(self) -> &'static str {
        match self {
            Pick::Parent => "Make a subtask of…",
            Pick::MergeInto => "Merge into…",
            Pick::BlockedBy => "Waiting on…",
            Pick::Blocking => "Blocking…",
        }
    }

    fn hint(self) -> &'static str {
        match self {
            Pick::Parent => "The task moves under the task you pick and leaves its projects.",
            Pick::MergeInto => {
                "Comments, attachments, collaborators, tags, subtasks and dependencies move to the task you pick; this task goes to the trash."
            }
            Pick::BlockedBy => "This task can't start until the task you pick is done.",
            Pick::Blocking => "The task you pick can't start until this task is done.",
        }
    }
}

fn workspace_id(g: GlobalState) -> String {
    untrack(|| g.workspace_id()).unwrap_or_default()
}

/// A request id that is not this tab's, so this tab's own subscriptions apply
/// the server's events (new tasks and placements) too.
fn fresh_request_id() -> String {
    let mut s = request_id_value().get_value();
    s.push_str("-planning-");
    s.push_str(&dates::now_rfc3339());
    s
}

const TABS: [&str; 7] = [
    "overview",
    "list",
    "board",
    "timeline",
    "calendar",
    "dashboard",
    "files",
];

/// The page a task route hangs off (`/projects/P`, `/my_tasks`, `/inbox`,
/// `""` for Home): the path before `/task/`, without a tab segment.
fn route_base(path: &str) -> String {
    let base = path
        .split("/task/")
        .next()
        .unwrap_or(path)
        .trim_end_matches('/');
    match base.rsplit_once('/') {
        Some((head, last)) if TABS.contains(&last) => head.to_owned(),
        _ => base.to_owned(),
    }
}

/// The URL of another task on the current page.
pub fn task_href(path: &str, task_id: &str) -> String {
    format!("{}/task/{task_id}", route_base(path))
}

/// The page under the task detail (closing it).
pub fn base_href(path: &str) -> String {
    let base = path.split("/task/").next().unwrap_or(path);
    if base.is_empty() {
        "/".into()
    } else {
        base.to_owned()
    }
}

/// Open the print view of a task in a new tab.
pub fn print_task(task_id: &str) {
    open_in_new_tab(&format!("/print/tasks/{task_id}"));
}

#[derive(Deserialize, Clone, Default, Debug, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct TaskPlanning {
    pub id: String,
    pub task_kind: String,
    pub start_date: Option<String>,
    pub due_date: Option<String>,
}

const TASK_PLANNING: &str =
    "query TaskPlanning($id: ID!) { task(where: { id: $id }) { id taskKind startDate dueDate } }";

/// The task's kind and dates (refreshed when `version` changes).
pub fn use_task_planning(
    task_id: Signal<String>,
    version: RwSignal<u32>,
) -> RwSignal<Option<TaskPlanning>> {
    let out = RwSignal::new(None::<TaskPlanning>);
    Effect::new(move |_| {
        let id = task_id.get();
        version.track();
        if id.is_empty() {
            return;
        }
        spawn_local(async move {
            if let Ok(t) =
                query::<Option<TaskPlanning>>(TASK_PLANNING, "task", json!({ "id": id })).await
                && task_id.get_untracked() == id
            {
                out.try_set(t);
            }
        });
    });
    out
}

/// Mark as milestone / approval (or back to a task), optimistic on `state`.
pub fn set_kind(
    g: GlobalState,
    task_id: String,
    kind: &'static str,
    state: RwSignal<Option<TaskPlanning>>,
) {
    let toasts = use_toasts();
    let prev = state.get_untracked();
    state.update(|s| {
        if let Some(s) = s {
            s.task_kind = kind.to_owned();
            if kind == "MILESTONE" {
                s.start_date = None;
            }
        }
    });
    let input = json!({ "taskId": task_id, "workspaceId": workspace_id(g), "kind": kind, "requestId": fresh_request_id() });
    spawn_local(async move {
        if let Err(e) = mutate::<Value>(q::SET_TASK_KIND, "setTaskKind", input).await {
            state.set(prev);
            let e = handle_error(e);
            toasts.error("Couldn't change the task", e.to_string());
        }
    });
}

/// Label of a task kind badge.
pub fn kind_label(kind: &str) -> Option<&'static str> {
    match kind {
        "MILESTONE" => Some("Milestone"),
        "APPROVAL" => Some("Approval"),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Task detail: kind badge, start date and dependencies
// ---------------------------------------------------------------------------

/// Milestone / approval badge for the task detail header.
#[component]
pub fn TaskKindBadge(#[prop(into)] planning: Signal<Option<TaskPlanning>>) -> impl IntoView {
    move || {
        planning
            .get()
            .and_then(|p| kind_label(&p.task_kind).map(|l| (l, p.task_kind.to_lowercase())))
            .map(|(label, kind)| {
                view! {
                    <span class=format!("pl-plan-kind pl-plan-kind--{kind}") title=format!("This task is a {}", label.to_lowercase())>
                        {label}
                    </span>
                }
            })
    }
}

#[derive(Clone, Copy)]
pub struct DetailPlanning {
    pub version: RwSignal<u32>,
    pub planning: RwSignal<Option<TaskPlanning>>,
}

/// Start date and dependencies rows of the task detail.
#[component]
pub fn TaskPlanningFields(#[prop(into)] task_id: Signal<String>) -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let ui = use_planning_ui();
    let toasts = use_toasts();
    let ctx = use_context::<DetailPlanning>();
    let version = ctx.map(|c| c.version).unwrap_or_else(|| RwSignal::new(0));
    let planning = match ctx {
        Some(c) => c.planning,
        None => use_task_planning(task_id, version),
    };
    let deps = RwSignal::new(TaskDependencies::default());
    Effect::new(move |_| {
        let id = task_id.get();
        version.track();
        if id.is_empty() {
            return;
        }
        spawn_local(async move {
            if let Ok(d) = query::<TaskDependencies>(
                q::TASK_DEPENDENCIES,
                "taskDependencies",
                json!({ "taskId": id }),
            )
            .await
                && task_id.get_untracked() == id
            {
                deps.try_set(d);
            }
        });
    });
    // Picks from the dependency picker refresh this view.
    Effect::new(move |prev: Option<bool>| {
        let open = ui.tasks.pick.with(|p| p.is_some());
        if prev == Some(true) && !open {
            version.update(|v| *v += 1);
        }
        open
    });
    let milestone =
        move || planning.with(|p| p.as_ref().is_some_and(|p| p.task_kind == "MILESTONE"));
    let start = move || {
        planning.with(|p| {
            p.as_ref()
                .and_then(|p| p.start_date.as_deref().and_then(local_date))
        })
    };
    let due = move || {
        planning.with(|p| {
            p.as_ref()
                .and_then(|p| p.due_date.as_deref().and_then(local_date))
        })
    };
    let set_start = move |v: String| {
        let id = task_id.get_untracked();
        let day = chrono::NaiveDate::parse_from_str(&v, "%Y-%m-%d").ok();
        if let (Some(s), Some(d)) = (day, due())
            && s > d
        {
            toasts.error(
                "Couldn't set the start date",
                "The start date is after the due date.",
            );
            return;
        }
        let prev = planning.get_untracked();
        planning.update(|p| {
            if let Some(p) = p {
                p.start_date = day.map(date_to_server);
            }
        });
        let ws = workspace_id(g);
        spawn_local(async move {
            if let Err(e) = set_task_dates(&id, &ws, &fresh_request_id(), Some(day), None).await {
                planning.set(prev);
                let e = handle_error(e);
                toasts.error("Couldn't set the start date", e.to_string());
            }
        });
    };
    let remove_dep = move |dep: DependencyTask| {
        let prev = deps.get_untracked();
        deps.update(|d| {
            d.blocked_by
                .retain(|x| x.dependency_id != dep.dependency_id);
            d.blocking.retain(|x| x.dependency_id != dep.dependency_id);
        });
        let input = json!({ "id": dep.dependency_id, "workspaceId": workspace_id(g), "requestId": fresh_request_id() });
        spawn_local(async move {
            if let Err(e) =
                mutate::<Value>(q::DELETE_TASK_DEPENDENCY, "deleteTaskDependency", input).await
            {
                deps.set(prev);
                let e = handle_error(e);
                toasts.error("Couldn't remove the dependency", e.to_string());
            }
        });
    };
    let location = use_location();
    let dep_list = move |items: Vec<DependencyTask>| {
        items
            .into_iter()
            .map(|t| {
                let href = task_href(&location.pathname.get_untracked(), &t.id);
                let t2 = t.clone();
                view! {
                    <li class="pl-plan-dep">
                        <Icon
                            icon=if t.completed { IconName::CheckCircleFilled } else { IconName::CheckCircle }
                            size=IconSize::Sm
                            color=if t.completed { "teal.400" } else { "fg.muted" }
                        />
                        <a class="pl-plan-dep__name pl-truncate" href=href>{t.name.clone()}</a>
                        <span class="pl-text pl-text--xs pl-plan-muted">
                            {t.due_date.as_deref().map(dates::format_due_date).unwrap_or_default()}
                        </span>
                        <IconButton label="Remove dependency" variant=ButtonVariant::Ghost size=ButtonSize::Xs on:click=move |_| remove_dep(t2.clone())>
                            <Icon icon=IconName::X size=IconSize::Xs />
                        </IconButton>
                    </li>
                }
            })
            .collect_view()
    };
    view! {
        <div class="pl-plan-fields" data-testid="TaskPlanningFields">
            <div class="pl-td-row">
                <div class="pl-td-row__label"><span>"Start date"</span></div>
                <div class="pl-td-row__content">
                    {move || {
                        if milestone() {
                            view! { <span class="pl-text pl-text--sm pl-plan-muted">"Milestones have a due date only"</span> }.into_any()
                        } else {
                            view! {
                                <input
                                    type="date"
                                    class="pl-input pl-input--sm pl-plan-fields__date"
                                    aria-label="Start date"
                                    prop:value=move || start().map(|d| d.to_string()).unwrap_or_default()
                                    prop:max=move || due().map(|d| d.to_string()).unwrap_or_default()
                                    on:change=move |ev| set_start(event_target_value(&ev))
                                />
                            }
                                .into_any()
                        }
                    }}
                </div>
            </div>
            <div class="pl-td-row pl-td-row--top">
                <div class="pl-td-row__label"><span>"Dependencies"</span></div>
                <div class="pl-td-row__content pl-flex-col">
                    <Show when=move || deps.with(|d| !d.blocked_by.is_empty())>
                        <span class="pl-text pl-text--xs pl-plan-muted">"Waiting on"</span>
                        <ul class="pl-plan-deps">{move || dep_list(deps.get().blocked_by)}</ul>
                    </Show>
                    <Show when=move || deps.with(|d| !d.blocking.is_empty())>
                        <span class="pl-text pl-text--xs pl-plan-muted">"Blocking"</span>
                        <ul class="pl-plan-deps">{move || dep_list(deps.get().blocking)}</ul>
                    </Show>
                    <div class="pl-flex" style="gap:var(--spacing-2)">
                        <Button
                            variant=ButtonVariant::Ghost
                            size=ButtonSize::Xs
                            on:click=move |_| ui.tasks.pick.set(Some((Pick::BlockedBy, task_id.get_untracked())))
                        >
                            <Icon icon=IconName::Plus size=IconSize::Xs />
                            "Waiting on…"
                        </Button>
                        <Button
                            variant=ButtonVariant::Ghost
                            size=ButtonSize::Xs
                            on:click=move |_| ui.tasks.pick.set(Some((Pick::Blocking, task_id.get_untracked())))
                        >
                            <Icon icon=IconName::Plus size=IconSize::Xs />
                            "Blocking…"
                        </Button>
                    </div>
                </div>
            </div>
        </div>
    }
}

// ---------------------------------------------------------------------------
// Dialogs
// ---------------------------------------------------------------------------

/// The task dialogs (mounted by `PlanningDialogs`).
#[component]
pub fn TaskActionDialogs() -> impl IntoView {
    view! {
        <DuplicateTaskDialog />
        <FollowUpDialog />
        <ConvertTaskDialog />
        <TaskPickerDialog />
    }
}

#[derive(Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase", default)]
struct TaskName {
    id: String,
    name: String,
}

const TASK_NAME: &str = "query TaskName($id: ID!) { task(where: { id: $id }) { id name } }";

async fn task_name(id: &str) -> String {
    query::<Option<TaskName>>(TASK_NAME, "task", json!({ "id": id }))
        .await
        .ok()
        .flatten()
        .map(|t| t.name)
        .unwrap_or_default()
}

/// Bridge a `RwSignal<Option<String>>` "open for this task" to a dialog's
/// `RwSignal<bool>`, and load the task's name.
fn dialog_for(
    target: RwSignal<Option<String>>,
    on_open: impl Fn(String) + 'static,
) -> RwSignal<bool> {
    let open = RwSignal::new(false);
    Effect::new(move |_| {
        let t = target.get();
        {
            let v = t.is_some();
            if open.get_untracked() != v {
                open.set(v);
            }
        }
        if let Some(id) = t {
            on_open(id);
        }
    });
    Effect::new(move |_| {
        if !open.get() && target.with_untracked(|x| x.is_some()) {
            target.set(None);
        }
    });
    open
}

/// "Duplicate task": name and what to copy.
#[component]
fn DuplicateTaskDialog() -> impl IntoView {
    let ui = use_planning_ui();
    let g = expect_context::<GlobalState>();
    let toasts = use_toasts();
    let navigate = use_navigate();
    let location = use_location();
    let name = RwSignal::new(String::new());
    let opts: [(&'static str, &'static str, RwSignal<bool>); 8] = [
        ("assignee", "Assignee", RwSignal::new(true)),
        ("description", "Description", RwSignal::new(true)),
        ("subtasks", "Subtasks", RwSignal::new(true)),
        ("collaborators", "Collaborators", RwSignal::new(true)),
        ("tags", "Tags", RwSignal::new(true)),
        ("projects", "Projects", RwSignal::new(true)),
        ("dates", "Dates", RwSignal::new(true)),
        ("dependencies", "Dependencies", RwSignal::new(false)),
    ];
    let saving = RwSignal::new(false);
    let open = dialog_for(ui.tasks.duplicate, move |id| {
        name.set(String::new());
        spawn_local(async move {
            let n = task_name(&id).await;
            name.set(format!("Duplicate of {n}"));
        });
    });
    let submit = move || {
        let Some(id) = ui.tasks.duplicate.get_untracked() else {
            return;
        };
        let n = name.get_untracked().trim().to_owned();
        if n.is_empty() || saving.get_untracked() {
            return;
        }
        let mut input = json!({ "taskId": id, "workspaceId": workspace_id(g), "name": n, "requestId": fresh_request_id() });
        for (key, _, sig) in opts {
            input[key] = json!(sig.get_untracked());
        }
        saving.set(true);
        let navigate = navigate.clone();
        let path = location.pathname.get_untracked();
        spawn_local(async move {
            match mutate::<TaskName>(q::DUPLICATE_TASK, "duplicateTask", input).await {
                Ok(t) => {
                    open.set(false);
                    let href = task_href(&path, &t.id);
                    let navigate = navigate.clone();
                    toasts.show("Task duplicated.", "Open", move || {
                        navigate(&href, Default::default())
                    });
                }
                Err(e) => {
                    let e = handle_error(e);
                    toasts.error("Couldn't duplicate the task", e.to_string());
                }
            }
            saving.set(false);
        });
    };
    let submit = StoredValue::new(submit);
    view! {
        <Dialog open=open size="md">
            <DialogHeader>"Duplicate task"</DialogHeader>
            <DialogCloseButton />
            <DialogBody>
                <form class="pl-plan-form" on:submit=move |ev| {
                    ev.prevent_default();
                    submit.with_value(|f| f());
                }>
                    <Field label="Task name" label_for="dup-task-name">
                        <Input id="dup-task-name" value=name attr:maxlength="255" />
                    </Field>
                    <fieldset class="pl-plan-form__options pl-plan-form__options--grid">
                        <legend class="pl-field__label">"Include"</legend>
                        {opts
                            .into_iter()
                            .map(|(_, label, sig)| view! {
                                <Checkbox checked=sig on_change=Callback::new(move |v| sig.set(v)) palette=Palette::Teal>
                                    {label}
                                </Checkbox>
                            })
                            .collect_view()}
                    </fieldset>
                    <button type="submit" hidden=true></button>
                </form>
            </DialogBody>
            <DialogFooter>
                <Button variant=ButtonVariant::Outline size=ButtonSize::Sm on:click=move |_| open.set(false)>"Cancel"</Button>
                <Button palette=Palette::Teal size=ButtonSize::Sm loading=saving on:click=move |_| submit.with_value(|f| f())>
                    "Create new task"
                </Button>
            </DialogFooter>
        </Dialog>
    }
}

/// "Create follow-up task": name, assignee and due date of the new task.
#[component]
fn FollowUpDialog() -> impl IntoView {
    let ui = use_planning_ui();
    let g = expect_context::<GlobalState>();
    let toasts = use_toasts();
    let navigate = use_navigate();
    let location = use_location();
    let name = RwSignal::new(String::new());
    let assignee = RwSignal::new(String::new());
    let due = RwSignal::new(String::new());
    let saving = RwSignal::new(false);
    let open = dialog_for(ui.tasks.follow_up, move |id| {
        name.set(String::new());
        assignee.set(untrack(|| g.me_id()).unwrap_or_default());
        due.set((dates::today() + chrono::Duration::days(7)).to_string());
        spawn_local(async move {
            let n = task_name(&id).await;
            name.set(format!("Follow up: {n}"));
        });
    });
    let submit = move || {
        let Some(id) = ui.tasks.follow_up.get_untracked() else {
            return;
        };
        let n = name.get_untracked().trim().to_owned();
        if n.is_empty() || saving.get_untracked() {
            return;
        }
        let mut input = json!({ "taskId": id, "workspaceId": workspace_id(g), "name": n, "requestId": fresh_request_id() });
        let a = assignee.get_untracked();
        if !a.is_empty() {
            input["assigneeId"] = json!(a);
        }
        if let Ok(d) = chrono::NaiveDate::parse_from_str(&due.get_untracked(), "%Y-%m-%d") {
            input["dueDate"] = json!(date_to_server(d));
        }
        saving.set(true);
        let navigate = navigate.clone();
        let path = location.pathname.get_untracked();
        spawn_local(async move {
            match mutate::<TaskName>(q::CREATE_FOLLOW_UP_TASK, "createFollowUpTask", input).await {
                Ok(t) => {
                    open.set(false);
                    let href = task_href(&path, &t.id);
                    let navigate = navigate.clone();
                    toasts.show("Follow-up task created.", "Open", move || {
                        navigate(&href, Default::default())
                    });
                }
                Err(e) => {
                    let e = handle_error(e);
                    toasts.error("Couldn't create the follow-up task", e.to_string());
                }
            }
            saving.set(false);
        });
    };
    let submit = StoredValue::new(submit);
    view! {
        <Dialog open=open size="md">
            <DialogHeader>"Create follow-up task"</DialogHeader>
            <DialogCloseButton />
            <DialogBody>
                <form class="pl-plan-form" on:submit=move |ev| {
                    ev.prevent_default();
                    submit.with_value(|f| f());
                }>
                    <Field label="Task name" label_for="follow-up-name">
                        <Input id="follow-up-name" value=name attr:maxlength="255" />
                    </Field>
                    <div class="pl-plan-form__row">
                        <Field label="Assignee" label_for="follow-up-assignee">
                            <select
                                id="follow-up-assignee"
                                class="pl-input pl-input--sm"
                                prop:value=move || assignee.get()
                                on:change=move |ev| assignee.set(event_target_value(&ev))
                            >
                                <option value="">"No assignee"</option>
                                {move || {
                                    g.teammates
                                        .all()
                                        .into_iter()
                                        .map(|t| view! { <option value=t.id.clone()>{t.name.clone()}</option> })
                                        .collect_view()
                                }}
                            </select>
                        </Field>
                        <Field label="Due date" label_for="follow-up-due">
                            <input
                                id="follow-up-due"
                                type="date"
                                class="pl-input pl-input--sm"
                                prop:value=move || due.get()
                                on:input=move |ev| due.set(event_target_value(&ev))
                            />
                        </Field>
                    </div>
                    <p class="pl-text pl-text--xs pl-plan-muted">"The new task goes right after this one in its projects."</p>
                    <button type="submit" hidden=true></button>
                </form>
            </DialogBody>
            <DialogFooter>
                <Button variant=ButtonVariant::Outline size=ButtonSize::Sm on:click=move |_| open.set(false)>"Cancel"</Button>
                <Button palette=Palette::Teal size=ButtonSize::Sm loading=saving on:click=move |_| submit.with_value(|f| f())>
                    "Create task"
                </Button>
            </DialogFooter>
        </Dialog>
    }
}

/// "Convert to a project" (confirmation).
#[component]
fn ConvertTaskDialog() -> impl IntoView {
    let ui = use_planning_ui();
    let g = expect_context::<GlobalState>();
    let toasts = use_toasts();
    let navigate = use_navigate();
    let name = RwSignal::new(String::new());
    let saving = RwSignal::new(false);
    let open = dialog_for(ui.tasks.convert, move |id| {
        spawn_local(async move { name.set(task_name(&id).await) });
    });
    let submit = move || {
        let Some(id) = ui.tasks.convert.get_untracked() else {
            return;
        };
        saving.set(true);
        let input = json!({ "taskId": id, "workspaceId": workspace_id(g), "requestId": fresh_request_id() });
        let navigate = navigate.clone();
        spawn_local(async move {
            match mutate::<TaskName>(q::CONVERT_TASK_TO_PROJECT, "convertTaskToProject", input)
                .await
            {
                Ok(p) => {
                    refresh_project(g, p.id.clone()).await;
                    open.set(false);
                    toasts.success("", format!("\"{}\" is now a project.", p.name));
                    navigate(&format!("/projects/{}/list", p.id), Default::default());
                }
                Err(e) => {
                    let e = handle_error(e);
                    toasts.error("Couldn't convert the task", e.to_string());
                }
            }
            saving.set(false);
        });
    };
    let submit = StoredValue::new(submit);
    view! {
        <Dialog open=open size="sm">
            <DialogHeader>"Convert to a project"</DialogHeader>
            <DialogCloseButton />
            <DialogBody>
                <p class="pl-text pl-text--sm">
                    {move || format!("A new project \"{}\" is created with this task's description and due date. Its subtasks become the project's tasks, and the task goes to the trash.", name.get())}
                </p>
            </DialogBody>
            <DialogFooter>
                <Button variant=ButtonVariant::Outline size=ButtonSize::Sm on:click=move |_| open.set(false)>"Cancel"</Button>
                <Button palette=Palette::Teal size=ButtonSize::Sm loading=saving on:click=move |_| submit.with_value(|f| f())>
                    "Convert"
                </Button>
            </DialogFooter>
        </Dialog>
    }
}

#[derive(Deserialize, Clone, Default)]
#[serde(rename_all = "camelCase", default)]
struct PickProject {
    name: String,
}

#[derive(Deserialize, Clone, Default)]
#[serde(rename_all = "camelCase", default)]
struct PickProjectTask {
    project: Option<PickProject>,
}

#[derive(Deserialize, Clone, Default)]
#[serde(rename_all = "camelCase", default)]
struct PickTask {
    id: String,
    name: String,
    completed: bool,
    project_tasks: Vec<PickProjectTask>,
}

const PICK_TASKS: &str = "query PickTasks($where: TaskWhereInput) { tasks(first: 20, where: $where) { edges { node { id name completed projectTasks { project { name } } } } } }";

/// Pick another task of the workspace (by name) for `Pick`.
#[component]
fn TaskPickerDialog() -> impl IntoView {
    let ui = use_planning_ui();
    let g = expect_context::<GlobalState>();
    let toasts = use_toasts();
    let navigate = use_navigate();
    let location = use_location();
    let search = RwSignal::new(String::new());
    let results = RwSignal::new(Vec::<PickTask>::new());
    let active = RwSignal::new(0usize);
    let saving = RwSignal::new(false);
    let pick = ui.tasks.pick;
    let open = RwSignal::new(false);
    Effect::new(move |_| {
        {
            let v = pick.with(|p| p.is_some());
            if open.get_untracked() != v {
                open.set(v);
            }
        }
        if pick.with(|p| p.is_some()) {
            search.set(String::new());
            results.set(vec![]);
        }
    });
    Effect::new(move |_| {
        if !open.get() && pick.with_untracked(|x| x.is_some()) {
            pick.set(None);
        }
    });
    let seq = StoredValue::new(0u64);
    Effect::new(move |_| {
        let q = search.get();
        let Some((_, task_id)) = pick.get_untracked() else {
            return;
        };
        if q.trim().is_empty() {
            results.set(vec![]);
            return;
        }
        let ws = workspace_id(g);
        let where_ = json!({
            "nameContainsFold": q.trim(),
            "idNEQ": task_id,
            "or": [
                { "hasProjectTasksWith": [{ "hasProjectWith": [{ "workspaceID": ws }] }] },
                { "hasTeammateTasksWith": [{ "workspaceID": ws }] }
            ]
        });
        seq.update_value(|s| *s += 1);
        let mine = seq.get_value();
        spawn_local(async move {
            #[derive(Deserialize)]
            struct D {
                tasks: Connection<PickTask>,
            }
            if let Ok(d) = crate::api::gql::<D>(PICK_TASKS, json!({ "where": where_ })).await
                && seq.try_get_value() == Some(mine)
            {
                results.set(d.tasks.into_nodes());
                active.set(0);
            }
        });
    });
    let choose = move |target: PickTask| {
        let Some((kind, task_id)) = pick.get_untracked() else {
            return;
        };
        if saving.get_untracked() {
            return;
        }
        saving.set(true);
        let ws = workspace_id(g);
        let rid = fresh_request_id();
        let navigate = navigate.clone();
        let path = location.pathname.get_untracked();
        spawn_local(async move {
            let res = match kind {
                Pick::Parent => mutate::<Value>(
                    q::MAKE_SUBTASK,
                    "makeSubtask",
                    json!({ "taskId": task_id, "parentTaskId": target.id, "workspaceId": ws, "requestId": rid }),
                )
                .await
                .map(|_| format!("The task is now a subtask of \"{}\".", target.name)),
                Pick::MergeInto => mutate::<Value>(
                    q::MERGE_TASKS,
                    "mergeTasks",
                    json!({ "taskId": task_id, "intoTaskId": target.id, "workspaceId": ws, "requestId": rid }),
                )
                .await
                .map(|_| format!("Merged into \"{}\".", target.name)),
                Pick::BlockedBy => mutate::<Value>(
                    q::CREATE_TASK_DEPENDENCY,
                    "createTaskDependency",
                    json!({ "taskId": task_id, "dependsOnTaskId": target.id, "workspaceId": ws, "requestId": rid }),
                )
                .await
                .map(|_| format!("This task now waits on \"{}\".", target.name)),
                Pick::Blocking => mutate::<Value>(
                    q::CREATE_TASK_DEPENDENCY,
                    "createTaskDependency",
                    json!({ "taskId": target.id, "dependsOnTaskId": task_id, "workspaceId": ws, "requestId": rid }),
                )
                .await
                .map(|_| format!("\"{}\" now waits on this task.", target.name)),
            };
            match res {
                Ok(msg) => {
                    open.set(false);
                    toasts.success("", msg);
                    if kind == Pick::MergeInto {
                        navigate(&task_href(&path, &target.id), Default::default());
                    } else if kind == Pick::Parent {
                        navigate(&task_href(&path, &task_id), Default::default());
                    }
                }
                Err(e) => {
                    let e = handle_error(e);
                    toasts.error("Couldn't do that", e.to_string());
                }
            }
            saving.set(false);
        });
    };
    let choose = StoredValue::new(choose);
    let input_ref = NodeRef::<leptos::html::Input>::new();
    Effect::new(move |_| {
        if let Some(el) = input_ref.get() {
            leptos::leptos_dom::helpers::request_animation_frame(move || {
                let _ = el.focus();
            });
        }
    });
    view! {
        <Dialog open=open size="md">
            <DialogHeader>{move || pick.get().map(|(k, _)| k.title()).unwrap_or_default()}</DialogHeader>
            <DialogCloseButton />
            <DialogBody>
                <div class="pl-plan-form">
                    <p class="pl-text pl-text--sm pl-plan-muted">{move || pick.get().map(|(k, _)| k.hint()).unwrap_or_default()}</p>
                    <input
                        node_ref=input_ref
                        class="pl-input pl-input--sm"
                        placeholder="Search tasks by name"
                        role="combobox"
                        aria-expanded=move || (!results.with(Vec::is_empty)).to_string()
                        aria-controls="pl-plan-task-results"
                        aria-label="Search tasks"
                        prop:value=move || search.get()
                        on:input=move |ev| search.set(event_target_value(&ev))
                        on:keydown=move |ev| match ev.key().as_str() {
                            "ArrowDown" => {
                                ev.prevent_default();
                                active.update(|a| *a = (*a + 1).min(results.with(Vec::len).saturating_sub(1)));
                            }
                            "ArrowUp" => {
                                ev.prevent_default();
                                active.update(|a| *a = a.saturating_sub(1));
                            }
                            "Enter" => {
                                ev.prevent_default();
                                if let Some(t) = results.with_untracked(|r| r.get(active.get_untracked()).cloned()) {
                                    choose.with_value(|f| f(t));
                                }
                            }
                            _ => {}
                        }
                    />
                    <ul id="pl-plan-task-results" class="pl-plan-picklist" role="listbox" aria-label="Tasks">
                        {move || {
                            results
                                .get()
                                .into_iter()
                                .enumerate()
                                .map(|(i, t)| {
                                    let project = t
                                        .project_tasks
                                        .first()
                                        .and_then(|p| p.project.as_ref())
                                        .map(|p| p.name.clone())
                                        .unwrap_or_else(|| "My Tasks".into());
                                    let t2 = t.clone();
                                    view! {
                                        <li
                                            role="option"
                                            class="pl-plan-picklist__item"
                                            aria-selected=move || (active.get() == i).to_string()
                                            on:pointerenter=move |_| active.set(i)
                                            on:click=move |_| choose.with_value(|f| f(t2.clone()))
                                        >
                                            <Icon
                                                icon=if t.completed { IconName::CheckCircleFilled } else { IconName::CheckCircle }
                                                size=IconSize::Sm
                                                color=if t.completed { "teal.400" } else { "fg.muted" }
                                            />
                                            <span class="pl-text pl-text--sm pl-truncate pl-flex-1">{t.name.clone()}</span>
                                            <span class="pl-text pl-text--xs pl-plan-muted pl-truncate">{project}</span>
                                        </li>
                                    }
                                })
                                .collect_view()
                        }}
                    </ul>
                    <Show when=move || !search.with(|s| s.trim().is_empty()) && results.with(Vec::is_empty)>
                        <p class="pl-text pl-text--xs pl-plan-muted">"No matching tasks."</p>
                    </Show>
                </div>
            </DialogBody>
        </Dialog>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hrefs() {
        assert_eq!(
            task_href("/projects/P/task/T1", "T2"),
            "/projects/P/task/T2"
        );
        assert_eq!(task_href("/projects/P/board", "T2"), "/projects/P/task/T2");
        assert_eq!(task_href("/my_tasks/list", "T2"), "/my_tasks/task/T2");
        assert_eq!(task_href("/", "T2"), "/task/T2");
        assert_eq!(task_href("/inbox/task/T1", "T2"), "/inbox/task/T2");
        assert_eq!(
            base_href("/projects/P/list/task/T1/feed/F"),
            "/projects/P/list"
        );
    }
}
