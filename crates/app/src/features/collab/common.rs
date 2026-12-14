//! Small pieces shared by the collab pages: status badges, progress bars,
//! dates, the viewer's role, task normalization and page scaffolding.

use chrono::NaiveDate;
use leptos::prelude::*;
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};

use super::{graphql as q, model::status_label};
use crate::{
    api::{gql, handle_error},
    components::{
        layout::MainHeader,
        ui::{
            Heading, HeadingSize, Icon, IconName, IconSize,
            dates::{end_of_day_utc, format_due_date, parse_local, tz_offset},
            use_toasts,
        },
    },
    state::{
        entities::{EntityState, ProjectTask, Task, TaskFeed, TaskLike, TaskTag},
        global::GlobalState,
    },
};

/// Run a document and decode one top-level field.
pub async fn fetch<T: DeserializeOwned>(doc: &str, field: &str, vars: Value) -> Result<T, String> {
    let v = gql::<Value>(doc, vars)
        .await
        .map_err(|e| handle_error(e).to_string())?;
    serde_json::from_value(v.get(field).cloned().unwrap_or(Value::Null)).map_err(|e| e.to_string())
}

/// Run a mutation; on error toast `title` (and send to login when signed out).
/// Returns the decoded field on success.
pub async fn mutate<T: DeserializeOwned>(
    doc: &'static str,
    field: &'static str,
    vars: Value,
    title: &'static str,
) -> Option<T> {
    let toasts = use_toasts();
    match fetch::<T>(doc, field, vars).await {
        Ok(v) => Some(v),
        Err(e) => {
            toasts.error(title, e);
            None
        }
    }
}

/// The viewer's role in the current workspace (`OWNER` / `ADMIN` / `MEMBER` / `GUEST`, `""` while loading).
pub fn use_my_role() -> Signal<String> {
    let g = expect_context::<GlobalState>();
    let res = Resource::new(
        move || g.workspace_id(),
        |ws| async move {
            match ws {
                Some(ws) => fetch::<String>(
                    q::MY_WORKSPACE_ROLE,
                    "myWorkspaceRole",
                    json!({ "workspaceId": ws }),
                )
                .await
                .unwrap_or_default(),
                None => String::new(),
            }
        },
    );
    Signal::derive(move || res.get().unwrap_or_default())
}

/// Colored pill for a project / portfolio / goal status.
#[component]
pub fn StatusBadge(#[prop(into)] status: Signal<String>) -> impl IntoView {
    view! {
        <span class="pl-collab-status" data-status=move || status.get()>
            <span class="pl-collab-status__dot"></span>
            {move || status_label(&status.get())}
        </span>
    }
}

/// A thin progress bar with its percentage.
#[component]
pub fn ProgressBar(
    #[prop(into)] value: Signal<f64>,
    #[prop(optional)] compact: bool,
) -> impl IntoView {
    view! {
        <span class="pl-collab-progress" data-compact=compact.then_some("")>
            <span class="pl-collab-progress__track">
                <span
                    class="pl-collab-progress__fill"
                    style=move || format!("width:{}%", value.get().clamp(0.0, 100.0))
                ></span>
            </span>
            <span class="pl-collab-progress__label">{move || format!("{}%", value.get().round() as i64)}</span>
        </span>
    }
}

/// "Nov 21" style date (or `fallback`).
pub fn short_date(s: &Option<String>, fallback: &str) -> String {
    match s.as_deref() {
        Some(d) if !d.is_empty() => format_due_date(d, tz_offset()),
        _ => fallback.to_owned(),
    }
}

/// The viewer's UTC offset in minutes. Unlike `tz_offset` this also works in
/// event handlers and async blocks (no reactive owner there): in the browser it
/// asks `Date` directly.
pub fn local_tz() -> i32 {
    #[cfg(feature = "hydrate")]
    {
        -(js_sys::Date::new_0().get_timezone_offset() as i32)
    }
    #[cfg(not(feature = "hydrate"))]
    {
        tz_offset()
    }
}

/// An API timestamp as an `<input type="date">` value.
pub fn date_input_value(s: &Option<String>) -> String {
    s.as_deref()
        .and_then(|d| parse_local(d, local_tz()))
        .map(|d| d.format("%Y-%m-%d").to_string())
        .unwrap_or_default()
}

/// An `<input type="date">` value as an API timestamp (end of that day locally).
pub fn date_input_to_api(v: &str) -> Option<String> {
    NaiveDate::parse_from_str(v, "%Y-%m-%d")
        .ok()
        .map(|d| end_of_day_utc(d, local_tz()))
}

/// Start of a local day as an API timestamp.
pub fn start_of_day_api(d: NaiveDate) -> String {
    let local = d.and_hms_opt(0, 0, 0).expect("valid time");
    let utc = local - chrono::Duration::minutes(local_tz() as i64);
    chrono::DateTime::<chrono::Utc>::from_naive_utc_and_offset(utc, chrono::Utc)
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

/// A teammate's display name ("Unknown" when not loaded).
pub fn person_name(g: GlobalState, id: &str) -> String {
    g.person(id)
        .map(|p| p.name)
        .unwrap_or_else(|| "Unknown".into())
}

/// A task from a search / calendar query with its edges.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TaskWithEdges {
    #[serde(flatten)]
    pub task: Task,
    pub project_tasks: Vec<ProjectTask>,
    pub task_likes: Vec<TaskLike>,
    pub task_feeds: Vec<TaskFeed>,
    pub task_tags: Vec<TaskTag>,
}

/// Put tasks (with their edges) into the shared stores; returns their ids in order.
pub fn seed_tasks(e: EntityState, tasks: Vec<TaskWithEdges>) -> Vec<String> {
    let mut ids = Vec::with_capacity(tasks.len());
    for t in tasks {
        ids.push(t.task.id.clone());
        e.project_tasks.upsert_many(t.project_tasks);
        e.task_likes.upsert_many(t.task_likes);
        e.task_feeds.upsert_many(t.task_feeds);
        e.task_tags.upsert_many(t.task_tags);
        e.tasks.upsert(t.task);
    }
    ids
}

/// A page inside the shell: the main header with a title, then the body.
#[component]
pub fn CollabPage(
    #[prop(into)] title: Signal<String>,
    icon: IconName,
    #[prop(into, optional)] testid: String,
    #[prop(into, optional)] actions: Option<ViewFn>,
    children: Children,
) -> impl IntoView {
    view! {
        <div class="pl-page pl-page--fill" data-testid=testid>
            <MainHeader>
                <div class="pl-collab-header">
                    <span class="pl-collab-header__icon">
                        <Icon icon=icon size=IconSize::Md />
                    </span>
                    <Heading level=2 size=HeadingSize::Lg>
                        {move || title.get()}
                    </Heading>
                    {actions.map(|a| view! { <div class="pl-collab-header__actions">{a.run()}</div> })}
                </div>
            </MainHeader>
            <div class="pl-collab-scroll">{children()}</div>
        </div>
    }
}

/// An empty-state block.
#[component]
pub fn Empty(
    icon: IconName,
    #[prop(into)] text: String,
    #[prop(optional)] children: Option<Children>,
) -> impl IntoView {
    view! {
        <div class="pl-collab-empty">
            <Icon icon=icon size=IconSize::Xl3 color="gray.300" />
            <p class="pl-text pl-text--sm">{text}</p>
            {children.map(|c| c())}
        </div>
    }
}

/// The app's origin (`https://host`), empty during SSR.
pub fn origin() -> String {
    #[cfg(feature = "hydrate")]
    {
        web_sys::window()
            .and_then(|w| w.location().origin().ok())
            .unwrap_or_default()
    }
    #[cfg(not(feature = "hydrate"))]
    {
        String::new()
    }
}

/// Reset a `<select>` (used as an "add …" picker) to its first option.
pub fn reset_select(ev: &leptos::ev::Event) {
    if let Some(t) = ev.target() {
        let _ = js_sys::Reflect::set(&t, &"value".into(), &"".into());
    }
}
