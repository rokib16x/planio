//! Project actions: archive/unarchive, delete (trash with Undo), duplicate,
//! templates, default view, export (CSV/JSON), print, calendar feed, email
//! summary and CSV/email import. Every change is optimistic and rolled back
//! with a toast on error.
//!
//! The calendar feed and email dialogs also serve My Tasks
//! ([`FeedTarget::MyTasks`], [`EmailTarget::MyTasks`]), as do
//! [`export_my_tasks`] and [`print_my_tasks`].

use leptos::{prelude::*, task::spawn_local};
use leptos_router::hooks::use_navigate;
use serde::Deserialize;
use serde_json::{Value, json};

use super::{
    api::{
        self, CalendarFeed, DashboardData, ExportFile, TimelineData, download, load_dashboard,
        load_timeline, mutate, open_in_new_tab, open_url, origin, query, status_label,
    },
    graphql as q,
    live::refresh_project,
};
use crate::{
    api::{ApiError, handle_error},
    components::ui::{
        Button, ButtonSize, ButtonVariant, Checkbox, Dialog, DialogBody, DialogCloseButton,
        DialogFooter, DialogHeader, Field, Icon, IconName, IconSize, Input, Palette, Textarea,
        use_toasts,
    },
    features::{project::commands::copy_with_toast, task::dates},
    realtime::request_id_value,
    state::global::GlobalState,
};

/// What the CSV import dialog imports into.
#[derive(Clone, Debug, PartialEq)]
#[allow(dead_code)] // `NewProject`: the sidebar uses the collab import dialog.
pub enum ImportTarget {
    Project(String),
    /// "Import spreadsheet": a new project named after the file.
    NewProject,
}

/// Whose calendar feed the "Sync to calendar" dialog manages.
#[derive(Clone, Debug, PartialEq)]
pub enum FeedTarget {
    /// The viewer's feed of a project.
    Project(String),
    /// The viewer's feed of their My Tasks in a workspace.
    MyTasks(String),
}

/// Where "Add an email as a task" creates the task.
#[derive(Clone, Debug, PartialEq)]
pub enum EmailTarget {
    /// The project's first section.
    Project(String),
    /// The viewer's My Tasks in a workspace (assigned to them).
    MyTasks(String),
}

/// Open state of the planning dialogs (provided by the app shell).
#[derive(Clone, Copy)]
pub struct PlanningUi {
    pub duplicate_project: RwSignal<Option<String>>,
    pub calendar: RwSignal<Option<FeedTarget>>,
    pub import_csv: RwSignal<Option<ImportTarget>>,
    pub import_email: RwSignal<Option<EmailTarget>>,
    pub templates: RwSignal<bool>,
    pub tasks: super::task_actions::TaskDialogs,
}

pub fn provide_planning_ui() -> PlanningUi {
    let ui = PlanningUi {
        duplicate_project: RwSignal::new(None),
        calendar: RwSignal::new(None),
        import_csv: RwSignal::new(None),
        import_email: RwSignal::new(None),
        templates: RwSignal::new(false),
        tasks: super::task_actions::TaskDialogs::new(),
    };
    provide_context(ui);
    ui
}

pub fn use_planning_ui() -> PlanningUi {
    use_context::<PlanningUi>().unwrap_or_else(provide_planning_ui)
}

/// Every planning dialog (mounted once by the app shell).
#[component]
pub fn PlanningDialogs() -> impl IntoView {
    view! {
        <DuplicateProjectDialog />
        <CalendarFeedDialog />
        <ImportCsvDialog />
        <ImportEmailDialog />
        <TemplatesDialog />
        <super::task_actions::TaskActionDialogs />
    }
}

fn rid() -> String {
    request_id_value().get_value()
}

fn now() -> String {
    dates::now_rfc3339()
}

fn name_of(g: GlobalState, id: &str) -> String {
    untrack(|| g.projects.with(id, |p| p.map(|p| p.name.clone())))
        .unwrap_or_else(|| "Project".into())
}

/// Archive a project (optimistic, Undo in the toast).
pub fn archive(g: GlobalState, id: String) {
    let toasts = use_toasts();
    let input = json!({ "id": id, "requestId": rid() });
    let at = now();
    let undo_id = id.clone();
    g.projects.optimistic_update(
        &id,
        move |p| p.archived_at = Some(at),
        async move {
            mutate::<Value>(q::ARCHIVE_PROJECT, "archiveProject", input)
                .await
                .map(|_| ())
        },
        "Couldn't archive the project",
    );
    toasts.undo(
        "Project archived. It is read-only and listed under Archived projects.",
        move || unarchive(g, undo_id.clone()),
    );
}

/// Unarchive a project (optimistic).
pub fn unarchive(g: GlobalState, id: String) {
    let input = json!({ "id": id, "requestId": rid() });
    if !untrack(|| g.projects.contains(&id)) {
        // Not loaded (e.g. from the archive page): reload it after.
        spawn_local(async move {
            match mutate::<Value>(q::UNARCHIVE_PROJECT, "unarchiveProject", input).await {
                Ok(_) => refresh_project(g, id).await,
                Err(e) => {
                    let e = handle_error(e);
                    use_toasts().error("Couldn't unarchive the project", e.to_string());
                }
            }
        });
        return;
    }
    g.projects.optimistic_update(
        &id,
        |p| p.archived_at = None,
        async move {
            mutate::<Value>(q::UNARCHIVE_PROJECT, "unarchiveProject", input)
                .await
                .map(|_| ())
        },
        "Couldn't unarchive the project",
    );
}

/// Move a project to the trash: it disappears now (Undo in the toast) and is
/// deleted for good after 30 days. `after` runs once it is gone (e.g. leave
/// its page).
pub fn trash(g: GlobalState, id: String, after: impl Fn() + 'static) {
    let toasts = use_toasts();
    let snapshot = untrack(|| g.projects.get(&id));
    let was_favorite = untrack(|| g.is_favorite_project(&id));
    g.projects.remove(&id);
    g.favorite_project_ids
        .update(|ids| ids.retain(|i| *i != id));
    after();
    let input = json!({ "id": id, "requestId": rid() });
    spawn_local(async move {
        match mutate::<Value>(q::DELETE_PROJECT, "deleteProject", input).await {
            Ok(_) => {
                let undo_id = id.clone();
                toasts.undo(
                    "Project deleted. You can restore it for 30 days from Archived & deleted.",
                    move || restore(g, undo_id.clone()),
                );
            }
            Err(e) => {
                if let Some(p) = snapshot {
                    g.projects.upsert(p);
                }
                if was_favorite {
                    g.favorite_project_ids.update(|ids| ids.push(id.clone()));
                }
                let e = handle_error(e);
                toasts.error("Couldn't delete the project", e.to_string());
            }
        }
    });
}

/// Restore a project from the trash.
pub fn restore(g: GlobalState, id: String) {
    let toasts = use_toasts();
    let input = json!({ "id": id, "requestId": rid() });
    spawn_local(async move {
        match mutate::<Value>(q::UNDELETE_PROJECT, "undeleteProject", input).await {
            Ok(_) => {
                refresh_project(g, id).await;
                toasts.success("", "Project restored.");
            }
            Err(e) => {
                let e = handle_error(e);
                toasts.error("Couldn't restore the project", e.to_string());
            }
        }
    });
}

/// "Convert to template" / "Convert to project" (optimistic).
pub fn set_template(g: GlobalState, id: String, template: bool) {
    let input = json!({ "id": id, "isTemplate": template, "requestId": rid() });
    g.projects.optimistic_update(
        &id,
        move |p| p.is_template = template,
        async move {
            mutate::<Value>(q::SET_PROJECT_TEMPLATE, "setProjectTemplate", input)
                .await
                .map(|_| ())
        },
        "Couldn't change the template setting",
    );
    use_toasts().success(
        "",
        if template {
            "The project is now a template: pick it from \"Use a template\"."
        } else {
            "The template is a regular project again."
        },
    );
}

/// "Save layout as default": the project opens on `view` for everyone.
pub fn set_default_view(g: GlobalState, id: String, view: String) {
    let input = json!({ "id": id, "view": view, "requestId": rid() });
    let v = view.clone();
    g.projects.optimistic_update(
        &id,
        move |p| p.default_view = Some(v),
        async move {
            mutate::<Value>(q::SET_PROJECT_DEFAULT_VIEW, "setProjectDefaultView", input)
                .await
                .map(|_| ())
        },
        "Couldn't save the default layout",
    );
    use_toasts().success(
        "",
        format!(
            "The project now opens on {} for everyone.",
            view_label(&view)
        ),
    );
}

pub fn view_label(view: &str) -> &'static str {
    match view {
        "overview" => "Overview",
        "board" => "Board",
        "timeline" => "Timeline",
        "calendar" => "Calendar",
        "dashboard" => "Dashboard",
        "files" => "Files",
        _ => "List",
    }
}

/// Download the project as CSV or JSON.
pub fn export(id: String, format: &'static str) {
    let toasts = use_toasts();
    spawn_local(async move {
        let vars = json!({ "projectId": id, "format": format });
        match query::<ExportFile>(q::EXPORT_PROJECT, "exportProject", vars).await {
            Ok(f) => download(&f.filename, &f.mime_type, &f.content),
            Err(e) => {
                let e = handle_error(e);
                toasts.error("Couldn't export the project", e.to_string());
            }
        }
    });
}

/// Open the print view in a new tab.
pub fn print(id: &str) {
    open_in_new_tab(&format!("/print/projects/{id}"));
}

/// Download the viewer's My Tasks in the workspace as CSV.
pub fn export_my_tasks(workspace_id: String) {
    let toasts = use_toasts();
    spawn_local(async move {
        let vars = json!({ "workspaceId": workspace_id, "format": "CSV" });
        match query::<ExportFile>(q::EXPORT_MY_TASKS, "exportMyTasks", vars).await {
            Ok(f) => download(&f.filename, &f.mime_type, &f.content),
            Err(e) => {
                let e = handle_error(e);
                toasts.error("Couldn't export My Tasks", e.to_string());
            }
        }
    });
}

/// Open the My Tasks print view in a new tab.
pub fn print_my_tasks(workspace_id: &str) {
    open_in_new_tab(&format!("/print/my_tasks?workspace={workspace_id}"));
}

/// The body of the "Email" summary.
pub fn email_body(
    name: &str,
    url: &str,
    d: &DashboardData,
    t: &TimelineData,
    today: chrono::NaiveDate,
) -> String {
    let mut out = format!("Project: {name}\n{url}\n\n");
    if let Some(s) = &t.status_update {
        let (label, _) = status_label(&s.status);
        out.push_str(&format!("Status: {label}"));
        if !s.title.is_empty() {
            out.push_str(&format!(" – {}", s.title));
        }
        out.push('\n');
        if !s.note.is_empty() {
            out.push_str(&format!("{}\n", s.note));
        }
        out.push('\n');
    }
    out.push_str(&format!(
        "{} tasks: {} completed, {} incomplete, {} overdue.\n",
        d.total, d.completed, d.incomplete, d.overdue
    ));
    if !d.upcoming.is_empty() {
        out.push_str("\nComing up:\n");
        for u in &d.upcoming {
            let due = api::local_date(&u.due_date)
                .map(|x| dates::format_due_date_on(x, today))
                .unwrap_or_default();
            out.push_str(&format!("- {} ({due})\n", u.name));
        }
    }
    out
}

/// Percent-encode for a `mailto:` query value.
fn mailto_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            b => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// "Email": open the mail app with a summary of the project (no server mail).
pub fn email(g: GlobalState, id: String) {
    let toasts = use_toasts();
    let name = name_of(g, &id);
    spawn_local(async move {
        let today = dates::today();
        let (d, t) = futures::join!(load_dashboard(&id, today), load_timeline(&id));
        match (d, t) {
            (Ok(d), Ok(t)) => {
                let url = format!("{}/projects/{id}/overview", origin());
                let body = email_body(&name, &url, &d, &t, today);
                let subject = format!("Project update: {name}");
                open_url(&format!(
                    "mailto:?subject={}&body={}",
                    mailto_encode(&subject),
                    mailto_encode(&body)
                ));
            }
            (Err(e), _) | (_, Err(e)) => {
                let e = handle_error(e);
                toasts.error("Couldn't prepare the email", e.to_string());
            }
        }
    });
}

// ---------------------------------------------------------------------------
// Dialogs
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct Created {
    id: String,
}

/// "Duplicate project": name and what to copy.
#[component]
fn DuplicateProjectDialog() -> impl IntoView {
    let ui = use_planning_ui();
    let g = expect_context::<GlobalState>();
    let toasts = use_toasts();
    let navigate = use_navigate();
    let open = RwSignal::new(false);
    let name = RwSignal::new(String::new());
    let tasks = RwSignal::new(true);
    let members = RwSignal::new(true);
    let descriptions = RwSignal::new(true);
    let dates_on = RwSignal::new(true);
    let shift = RwSignal::new("0".to_owned());
    let assignees = RwSignal::new(false);
    let subtasks = RwSignal::new(true);
    let tags = RwSignal::new(true);
    let saving = RwSignal::new(false);
    Effect::new(move |_| {
        let id = ui.duplicate_project.get();
        {
            let v = id.is_some();
            if open.get_untracked() != v {
                open.set(v);
            }
        }
        if let Some(id) = id {
            name.set(format!("Duplicate of {}", name_of(g, &id)));
        }
    });
    Effect::new(move |_| {
        if !open.get() && ui.duplicate_project.with_untracked(|x| x.is_some()) {
            ui.duplicate_project.set(None);
        }
    });
    let submit = move || {
        let Some(id) = ui.duplicate_project.get_untracked() else {
            return;
        };
        let n = name.get_untracked().trim().to_owned();
        if n.is_empty() || saving.get_untracked() {
            return;
        }
        saving.set(true);
        let input = json!({
            "id": id, "name": n, "tasks": tasks.get_untracked(), "sections": true,
            "members": members.get_untracked(), "descriptions": descriptions.get_untracked(),
            "dates": dates_on.get_untracked(),
            "shiftDays": shift.get_untracked().trim().parse::<i32>().unwrap_or(0),
            "assignees": assignees.get_untracked(), "subtasks": subtasks.get_untracked(),
            "tags": tags.get_untracked(), "requestId": rid(),
        });
        let navigate = navigate.clone();
        spawn_local(async move {
            match mutate::<Created>(q::DUPLICATE_PROJECT, "duplicateProject", input).await {
                Ok(p) => {
                    refresh_project(g, p.id.clone()).await;
                    open.set(false);
                    toasts.success("", "Project duplicated.");
                    navigate(&format!("/projects/{}/list", p.id), Default::default());
                }
                Err(e) => {
                    let e = handle_error(e);
                    toasts.error("Couldn't duplicate the project", e.to_string());
                }
            }
            saving.set(false);
        });
    };
    let submit = StoredValue::new(submit);
    let check = |label: &'static str, sig: RwSignal<bool>| {
        view! {
            <Checkbox checked=sig on_change=Callback::new(move |v| sig.set(v)) palette=Palette::Teal>
                {label}
            </Checkbox>
        }
    };
    view! {
        <Dialog open=open size="md">
            <DialogHeader>"Duplicate project"</DialogHeader>
            <DialogCloseButton />
            <DialogBody>
                <form
                    class="pl-plan-form"
                    on:submit=move |ev| {
                        ev.prevent_default();
                        submit.with_value(|f| f());
                    }
                >
                    <Field label="New project name" label_for="dup-project-name">
                        <Input id="dup-project-name" value=name attr:maxlength="200" />
                    </Field>
                    <fieldset class="pl-plan-form__options">
                        <legend class="pl-field__label">"Include"</legend>
                        {check("Tasks and sections", tasks)}
                        <div class="pl-plan-form__nested">
                            {check("Subtasks", subtasks)}
                            {check("Assignees", assignees)}
                            {check("Tags", tags)}
                        </div>
                        {check("Members", members)}
                        {check("Project and task descriptions", descriptions)}
                        {check("Dates", dates_on)}
                        <label class="pl-plan-form__inline" data-disabled=move || (!dates_on.get()).then_some("")>
                            <span>"Shift dates by"</span>
                            <input
                                class="pl-input pl-input--sm pl-plan-form__days"
                                type="number"
                                prop:value=move || shift.get()
                                on:input=move |ev| shift.set(event_target_value(&ev))
                                disabled=move || !dates_on.get()
                                aria-label="Days to shift dates by"
                            />
                            <span>"days"</span>
                        </label>
                    </fieldset>
                    <button type="submit" hidden=true></button>
                </form>
            </DialogBody>
            <DialogFooter>
                <Button variant=ButtonVariant::Outline size=ButtonSize::Sm on:click=move |_| open.set(false)>
                    "Cancel"
                </Button>
                <Button palette=Palette::Teal size=ButtonSize::Sm loading=saving on:click=move |_| submit.with_value(|f| f())>
                    "Create new project"
                </Button>
            </DialogFooter>
        </Dialog>
    }
}

/// The feed queries of a [`FeedTarget`]: (read, regenerate, revoke) documents
/// and fields, and the variables / input.
struct FeedDocs {
    read: (&'static str, &'static str),
    regenerate: (&'static str, &'static str),
    revoke: (&'static str, &'static str),
    vars: Value,
}

fn feed_docs(t: &FeedTarget) -> FeedDocs {
    match t {
        FeedTarget::Project(id) => FeedDocs {
            read: (q::PROJECT_CALENDAR_FEED, "projectCalendarFeed"),
            regenerate: (
                q::REGENERATE_PROJECT_CALENDAR_FEED,
                "regenerateProjectCalendarFeed",
            ),
            revoke: (q::REVOKE_PROJECT_CALENDAR_FEED, "revokeProjectCalendarFeed"),
            vars: json!({ "projectId": id }),
        },
        FeedTarget::MyTasks(ws) => FeedDocs {
            read: (q::MY_TASKS_CALENDAR_FEED, "myTasksCalendarFeed"),
            regenerate: (
                q::REGENERATE_MY_TASKS_CALENDAR_FEED,
                "regenerateMyTasksCalendarFeed",
            ),
            revoke: (
                q::REVOKE_MY_TASKS_CALENDAR_FEED,
                "revokeMyTasksCalendarFeed",
            ),
            vars: json!({ "workspaceId": ws }),
        },
    }
}

/// "Sync to calendar": the viewer's secret iCalendar URL of a project or of
/// their My Tasks.
#[component]
fn CalendarFeedDialog() -> impl IntoView {
    let ui = use_planning_ui();
    let toasts = use_toasts();
    let open = RwSignal::new(false);
    let feed = RwSignal::new(None::<CalendarFeed>);
    let loading = RwSignal::new(false);
    let busy = RwSignal::new(false);
    Effect::new(move |_| {
        let id = ui.calendar.get();
        {
            let v = id.is_some();
            if open.get_untracked() != v {
                open.set(v);
            }
        }
        if let Some(t) = id {
            loading.set(true);
            feed.set(None);
            let d = feed_docs(&t);
            spawn_local(async move {
                match query::<Option<CalendarFeed>>(d.read.0, d.read.1, d.vars).await {
                    Ok(f) => feed.set(f),
                    Err(e) => {
                        let e = handle_error(e);
                        toasts.error("Couldn't load the calendar link", e.to_string());
                    }
                }
                loading.set(false);
            });
        }
    });
    Effect::new(move |_| {
        if !open.get() && ui.calendar.with_untracked(|x| x.is_some()) {
            ui.calendar.set(None);
        }
    });
    let regenerate = move || {
        let Some(t) = ui.calendar.get_untracked() else {
            return;
        };
        busy.set(true);
        let d = feed_docs(&t);
        spawn_local(async move {
            match mutate::<CalendarFeed>(d.regenerate.0, d.regenerate.1, d.vars).await {
                Ok(f) => feed.set(Some(f)),
                Err(e) => {
                    let e = handle_error(e);
                    toasts.error("Couldn't create the calendar link", e.to_string());
                }
            }
            busy.set(false);
        });
    };
    let revoke = move || {
        let Some(t) = ui.calendar.get_untracked() else {
            return;
        };
        let prev = feed.get_untracked();
        feed.set(None);
        let d = feed_docs(&t);
        spawn_local(async move {
            if let Err(e) = mutate::<bool>(d.revoke.0, d.revoke.1, d.vars).await {
                feed.set(prev);
                let e = handle_error(e);
                toasts.error("Couldn't turn off the calendar link", e.to_string());
            } else {
                toasts.success("", "The calendar link was turned off.");
            }
        });
    };
    let url = move || feed.get().map(|f| format!("{}{}", origin(), f.path));
    view! {
        <Dialog open=open size="md">
            <DialogHeader>"Sync to calendar"</DialogHeader>
            <DialogCloseButton />
            <DialogBody>
                <p class="pl-text pl-text--sm pl-plan-muted">
                    {move || match ui.calendar.get() {
                        Some(FeedTarget::MyTasks(_)) => "Subscribe to your My Tasks (tasks assigned to you with due dates) in Google Calendar, Outlook or Apple Calendar. ",
                        _ => "Subscribe to this project's tasks with due dates in Google Calendar, Outlook or Apple Calendar. ",
                    }}
                    "The link is private to you: anyone who has it can see the tasks, so keep it secret."
                </p>
                {move || {
                    if loading.get() {
                        view! { <p class="pl-text pl-text--sm">"Loading…"</p> }.into_any()
                    } else if let Some(u) = url() {
                        let copy = u.clone();
                        view! {
                            <div class="pl-plan-feed">
                                <input class="pl-input pl-input--sm" readonly=true prop:value=u.clone() aria-label="Calendar link" on:focus=|ev| {
                                    #[cfg(feature = "hydrate")]
                                    {
                                        use wasm_bindgen::JsCast;
                                        if let Some(el) = ev.target().and_then(|t| t.dyn_into::<web_sys::HtmlInputElement>().ok()) {
                                            el.select();
                                        }
                                    }
                                    #[cfg(not(feature = "hydrate"))]
                                    let _ = ev;
                                } />
                                <Button size=ButtonSize::Sm palette=Palette::Teal on:click=move |_| copy_with_toast(copy.clone(), "The calendar link was copied to your clipboard.")>
                                    <Icon icon=IconName::CopyAlt size=IconSize::Sm />
                                    "Copy"
                                </Button>
                            </div>
                            <div class="pl-plan-feed__actions">
                                <Button variant=ButtonVariant::Outline size=ButtonSize::Xs loading=busy on:click=move |_| regenerate()>
                                    "Reset link"
                                </Button>
                                <Button variant=ButtonVariant::Ghost size=ButtonSize::Xs class="pl-plan-danger" on:click=move |_| revoke()>
                                    "Turn off"
                                </Button>
                            </div>
                            <p class="pl-text pl-text--xs pl-plan-muted">"Resetting the link stops the old one from working."</p>
                        }
                            .into_any()
                    } else {
                        view! {
                            <Button palette=Palette::Teal size=ButtonSize::Sm loading=busy on:click=move |_| regenerate()>
                                <Icon icon=IconName::Calendar size=IconSize::Sm />
                                "Create calendar link"
                            </Button>
                        }
                            .into_any()
                    }
                }}
            </DialogBody>
        </Dialog>
    }
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct ImportResult {
    tasks_created: i64,
    sections_created: i64,
}

/// Count of data rows in a CSV (for the preview).
pub fn csv_rows(text: &str) -> usize {
    let mut rows: usize = 0;
    let mut quoted = false;
    let mut any = false;
    for c in text.chars() {
        match c {
            '"' => quoted = !quoted,
            '\n' if !quoted => {
                if any {
                    rows += 1;
                }
                any = false;
            }
            '\r' => {}
            _ => any = true,
        }
    }
    if any {
        rows += 1;
    }
    rows.saturating_sub(1)
}

/// "Import > CSV" (into a project) and "Import spreadsheet" (a new project).
#[component]
fn ImportCsvDialog() -> impl IntoView {
    let ui = use_planning_ui();
    let g = expect_context::<GlobalState>();
    let toasts = use_toasts();
    let navigate = use_navigate();
    let open = RwSignal::new(false);
    let csv = RwSignal::new(String::new());
    let file_name = RwSignal::new(String::new());
    let project_name = RwSignal::new(String::new());
    let saving = RwSignal::new(false);
    let file_ref = NodeRef::<leptos::html::Input>::new();
    Effect::new(move |_| {
        let t = ui.import_csv.get();
        {
            let v = t.is_some();
            if open.get_untracked() != v {
                open.set(v);
            }
        }
        if t.is_some() {
            csv.set(String::new());
            file_name.set(String::new());
            project_name.set(String::new());
        }
    });
    Effect::new(move |_| {
        if !open.get() && ui.import_csv.with_untracked(|x| x.is_some()) {
            ui.import_csv.set(None);
        }
    });
    let new_project = move || matches!(ui.import_csv.get(), Some(ImportTarget::NewProject));
    let on_file = move |_| {
        if let Some(el) = file_ref.get_untracked() {
            api::read_picked_file(&el, move |name, text| {
                if project_name.get_untracked().is_empty() {
                    project_name.set(
                        name.trim_end_matches(".csv")
                            .trim_end_matches(".CSV")
                            .to_owned(),
                    );
                }
                file_name.set(name);
                csv.set(text);
            });
        }
    };
    let submit = move || {
        let Some(target) = ui.import_csv.get_untracked() else {
            return;
        };
        let text = csv.get_untracked();
        if text.trim().is_empty() || saving.get_untracked() {
            return;
        }
        saving.set(true);
        let navigate = navigate.clone();
        spawn_local(async move {
            let project_id = match target {
                ImportTarget::Project(id) => Ok(id),
                ImportTarget::NewProject => {
                    let name = project_name.get_untracked().trim().to_owned();
                    let name = if name.is_empty() {
                        "Imported project".to_owned()
                    } else {
                        name
                    };
                    crate::features::project::commands::create_project(
                        g,
                        name,
                        String::new(),
                        String::new(),
                        false,
                    )
                    .await
                    .map(|p| p.id)
                }
            };
            let res: Result<(String, ImportResult), ApiError> = match project_id {
                Ok(id) => mutate::<ImportResult>(
                    q::IMPORT_PROJECT_CSV,
                    "importProjectCsv",
                    json!({ "projectId": id, "csv": text, "requestId": rid() }),
                )
                .await
                .map(|r| (id, r)),
                Err(e) => Err(e),
            };
            match res {
                Ok((id, r)) => {
                    open.set(false);
                    toasts.success(
                        "",
                        format!(
                            "Imported {} task{}{}.",
                            r.tasks_created,
                            if r.tasks_created == 1 { "" } else { "s" },
                            if r.sections_created > 0 {
                                format!(" and {} new sections", r.sections_created)
                            } else {
                                String::new()
                            }
                        ),
                    );
                    navigate(&format!("/projects/{id}/list"), Default::default());
                }
                Err(e) => {
                    let e = handle_error(e);
                    toasts.error("Couldn't import the CSV", e.to_string());
                }
            }
            saving.set(false);
        });
    };
    let submit = StoredValue::new(submit);
    view! {
        <Dialog open=open size="lg">
            <DialogHeader>{move || if new_project() { "Import spreadsheet" } else { "Import CSV" }}</DialogHeader>
            <DialogCloseButton />
            <DialogBody>
                <div class="pl-plan-form">
                    <p class="pl-text pl-text--sm pl-plan-muted">
                        "One task per row. The first row names the columns: "
                        <b>"Name"</b>
                        " (required), Section, Assignee (email or name), Start Date, Due Date (YYYY-MM-DD), Description, Completed. "
                        "Sections that don't exist yet are created. A Planio CSV export imports back as is."
                    </p>
                    <Show when=new_project>
                        <Field label="Project name" label_for="import-project-name">
                            <Input id="import-project-name" value=project_name placeholder="e.g. Website launch" />
                        </Field>
                    </Show>
                    <label class="pl-plan-file">
                        <input node_ref=file_ref type="file" accept=".csv,text/csv" on:change=on_file />
                        <span class="pl-text pl-text--sm">
                            {move || if file_name.with(String::is_empty) { "Choose a CSV file…".to_owned() } else { file_name.get() }}
                        </span>
                    </label>
                    <Field label="Or paste CSV" label_for="import-csv-text">
                        <Textarea value=csv rows=6 placeholder="Name,Section,Due Date\nWrite brief,Planning,2026-12-01" class="pl-plan-mono" />
                    </Field>
                    <p class="pl-text pl-text--xs pl-plan-muted" aria-live="polite">
                        {move || {
                            let n = csv.with(|c| csv_rows(c));
                            if n == 0 { String::new() } else { format!("{n} row{} to import", if n == 1 { "" } else { "s" }) }
                        }}
                    </p>
                </div>
            </DialogBody>
            <DialogFooter>
                <Button variant=ButtonVariant::Outline size=ButtonSize::Sm on:click=move |_| open.set(false)>
                    "Cancel"
                </Button>
                <Button
                    palette=Palette::Teal
                    size=ButtonSize::Sm
                    loading=saving
                    disabled=Signal::derive(move || csv.with(|c| c.trim().is_empty()))
                    on:click=move |_| submit.with_value(|f| f())
                >
                    "Import"
                </Button>
            </DialogFooter>
        </Dialog>
    }
}

/// "Import > Email": paste an email to turn it into a task (subject as the
/// name, body as the description). There is no mail server, so this is the
/// copy-and-paste version of forwarding an email to the project.
#[component]
fn ImportEmailDialog() -> impl IntoView {
    let ui = use_planning_ui();
    let toasts = use_toasts();
    let open = RwSignal::new(false);
    let subject = RwSignal::new(String::new());
    let body = RwSignal::new(String::new());
    let saving = RwSignal::new(false);
    Effect::new(move |_| {
        let id = ui.import_email.get();
        {
            let v = id.is_some();
            if open.get_untracked() != v {
                open.set(v);
            }
        }
        if id.is_some() {
            subject.set(String::new());
            body.set(String::new());
        }
    });
    Effect::new(move |_| {
        if !open.get() && ui.import_email.with_untracked(|x| x.is_some()) {
            ui.import_email.set(None);
        }
    });
    let submit = move || {
        let Some(target) = ui.import_email.get_untracked() else {
            return;
        };
        let s = subject.get_untracked().trim().to_owned();
        if s.is_empty() || saving.get_untracked() {
            return;
        }
        let csv = format!(
            "Name,Description\r\n{},{}\r\n",
            csv_field(&s),
            csv_field(body.get_untracked().trim())
        );
        saving.set(true);
        spawn_local(async move {
            let res = match target {
                EmailTarget::Project(id) => mutate::<Value>(
                    q::IMPORT_PROJECT_CSV,
                    "importProjectCsv",
                    json!({ "projectId": id, "csv": csv, "requestId": rid() }),
                )
                .await
                .map(|_| ()),
                // A request id other than this tab's, so this tab's live
                // My Tasks subscriptions pick the new task up like any other.
                EmailTarget::MyTasks(ws) => mutate::<Value>(
                    q::IMPORT_MY_TASKS_CSV,
                    "importMyTasksCsv",
                    json!({ "workspaceId": ws, "csv": csv, "requestId": format!("email-{}", rid()) }),
                )
                .await
                .map(|_| ()),
            };
            match res {
                Ok(()) => {
                    open.set(false);
                    toasts.success("", "The email was added as a task.");
                }
                Err(e) => {
                    let e = handle_error(e);
                    toasts.error("Couldn't add the email", e.to_string());
                }
            }
            saving.set(false);
        });
    };
    let submit = StoredValue::new(submit);
    view! {
        <Dialog open=open size="lg">
            <DialogHeader>"Add an email as a task"</DialogHeader>
            <DialogCloseButton />
            <DialogBody>
                <div class="pl-plan-form">
                    <p class="pl-text pl-text--sm pl-plan-muted">
                        {move || match ui.import_email.get() {
                            Some(EmailTarget::MyTasks(_)) => "Paste an email: its subject becomes the name of a new task in My Tasks (assigned to you) and its body the description.",
                            _ => "Paste an email: its subject becomes the task name and its body the description.",
                        }}
                    </p>
                    <Field label="Subject" label_for="email-task-subject">
                        <Input id="email-task-subject" value=subject attr:maxlength="255" />
                    </Field>
                    <Field label="Body" label_for="email-task-body">
                        <Textarea value=body rows=8 />
                    </Field>
                </div>
            </DialogBody>
            <DialogFooter>
                <Button variant=ButtonVariant::Outline size=ButtonSize::Sm on:click=move |_| open.set(false)>
                    "Cancel"
                </Button>
                <Button
                    palette=Palette::Teal
                    size=ButtonSize::Sm
                    loading=saving
                    disabled=Signal::derive(move || subject.with(|s| s.trim().is_empty()))
                    on:click=move |_| submit.with_value(|f| f())
                >
                    "Add task"
                </Button>
            </DialogFooter>
        </Dialog>
    }
}

/// One CSV field (quoted when needed).
fn csv_field(s: &str) -> String {
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_owned()
    }
}

/// "Use a template": pick a template project and start a new project from it
/// (tasks, sections, descriptions and subtasks; dates moved to start today).
#[component]
fn TemplatesDialog() -> impl IntoView {
    let ui = use_planning_ui();
    let g = expect_context::<GlobalState>();
    let toasts = use_toasts();
    let navigate = use_navigate();
    let open = ui.templates;
    let picked = RwSignal::new(None::<String>);
    let name = RwSignal::new(String::new());
    let saving = RwSignal::new(false);
    let templates = Memo::new(move |_| {
        g.projects
            .all()
            .into_iter()
            .filter(|p| p.is_template)
            .collect::<Vec<_>>()
    });
    Effect::new(move |_| {
        if open.get() {
            picked.set(None);
            name.set(String::new());
        }
    });
    let submit = move || {
        let Some(id) = picked.get_untracked() else {
            return;
        };
        let n = name.get_untracked().trim().to_owned();
        if n.is_empty() || saving.get_untracked() {
            return;
        }
        saving.set(true);
        let navigate = navigate.clone();
        spawn_local(async move {
            // Move the template's dates so its earliest task starts today.
            let shift = match load_timeline(&id).await {
                Ok(t) => t
                    .tasks
                    .iter()
                    .filter_map(|x| x.start())
                    .min()
                    .map(|first| (dates::today() - first).num_days())
                    .unwrap_or(0),
                Err(_) => 0,
            };
            let input = json!({
                "id": id, "name": n, "tasks": true, "sections": true, "members": false,
                "descriptions": true, "dates": true, "shiftDays": shift, "assignees": false,
                "subtasks": true, "tags": true, "requestId": rid(),
            });
            match mutate::<Created>(q::DUPLICATE_PROJECT, "duplicateProject", input).await {
                Ok(p) => {
                    refresh_project(g, p.id.clone()).await;
                    open.set(false);
                    navigate(&format!("/projects/{}/list", p.id), Default::default());
                }
                Err(e) => {
                    let e = handle_error(e);
                    toasts.error("Couldn't create the project", e.to_string());
                }
            }
            saving.set(false);
        });
    };
    let submit = StoredValue::new(submit);
    view! {
        <Dialog open=open size="md">
            <DialogHeader>"Use a template"</DialogHeader>
            <DialogCloseButton />
            <DialogBody>
                <div class="pl-plan-form">
                    {move || {
                        let list = templates.get();
                        if list.is_empty() {
                            view! {
                                <p class="pl-text pl-text--sm pl-plan-muted">
                                    "No templates yet. Open a project's menu and choose \"Convert to template\" to make one."
                                </p>
                            }
                                .into_any()
                        } else {
                            view! {
                                <div class="pl-plan-picklist" role="listbox" aria-label="Templates">
                                    {list
                                        .into_iter()
                                        .map(|p| {
                                            let id = p.id.clone();
                                            let id2 = p.id.clone();
                                            let label = p.name.clone();
                                            view! {
                                                <button
                                                    type="button"
                                                    role="option"
                                                    class="pl-plan-picklist__item"
                                                    aria-selected=move || (picked.get().as_deref() == Some(id.as_str())).to_string()
                                                    on:click=move |_| {
                                                        picked.set(Some(id2.clone()));
                                                        if name.get_untracked().is_empty() {
                                                            name.set(format!("{label} (copy)"));
                                                        }
                                                    }
                                                >
                                                    <crate::features::project::ProjectIconBox project_id=p.id.clone() size=24 icon_size=IconSize::Sm />
                                                    <span class="pl-text pl-text--sm">{p.name.clone()}</span>
                                                </button>
                                            }
                                        })
                                        .collect_view()}
                                </div>
                                <Field label="New project name" label_for="template-project-name">
                                    <Input id="template-project-name" value=name />
                                </Field>
                            }
                                .into_any()
                        }
                    }}
                </div>
            </DialogBody>
            <DialogFooter>
                <Button variant=ButtonVariant::Outline size=ButtonSize::Sm on:click=move |_| open.set(false)>
                    "Cancel"
                </Button>
                <Button
                    palette=Palette::Teal
                    size=ButtonSize::Sm
                    loading=saving
                    disabled=Signal::derive(move || picked.get().is_none() || name.with(|n| n.trim().is_empty()))
                    on:click=move |_| submit.with_value(|f| f())
                >
                    "Create project"
                </Button>
            </DialogFooter>
        </Dialog>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_csv_rows() {
        assert_eq!(csv_rows(""), 0);
        assert_eq!(csv_rows("Name\n"), 0);
        assert_eq!(csv_rows("Name\nA\n\"B\nstill B\"\r\nC"), 3);
    }

    #[test]
    fn mailto_encoding() {
        assert_eq!(mailto_encode("a b&c\n"), "a%20b%26c%0A");
    }
}
