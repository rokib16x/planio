//! Small task pieces shared by Home and the Inbox: the check icon, completion and
//! due-date commands on the shared task store (`state::entities`).

use leptos::prelude::*;
use serde_json::{Map, Value, json};

use crate::{
    api::gql,
    components::ui::{
        Badge, Icon, IconName, IconSize,
        dates::{format_due_date, format_due_time, is_overdue, tz_offset},
        token,
    },
    realtime::request_id,
    state::{entities::EntityState, global::GlobalState},
};

/// The `UpdateTask` mutation.
pub const UPDATE_TASK: &str = "mutation UpdateTask($input: UpdateTaskInput!) {
  updateTask(input: $input) {
    id
  }
}
";

fn send_task_update(
    g: GlobalState,
    e: EntityState,
    task_id: &str,
    fields: Map<String, Value>,
    apply: impl FnOnce(&mut crate::state::entities::Task) + 'static,
    title: &'static str,
) {
    let Some(workspace_id) = leptos::prelude::untrack(|| g.workspace_id()) else {
        return;
    };
    let mut input = fields;
    input.insert("id".into(), json!(task_id));
    input.insert("workspaceId".into(), json!(workspace_id));
    input.insert("requestId".into(), json!(request_id()));
    let vars = json!({ "input": Value::Object(input) });
    e.tasks.optimistic_update(
        task_id,
        apply,
        async move { gql::<Value>(UPDATE_TASK, vars).await.map(|_| ()) },
        title,
    );
}

/// Toggle a task's completion (`setTask({ completed })`).
pub fn set_task_completed(task_id: &str, completed: bool) {
    let g = expect_context::<GlobalState>();
    let e = expect_context::<EntityState>();
    let mut f = Map::new();
    f.insert("completed".into(), json!(completed));
    send_task_update(
        g,
        e,
        task_id,
        f,
        move |t| t.completed = completed,
        "Couldn't update the task",
    );
}

/// Set (`Some`) or clear (`None`) a task's due date (`setTaskDueDate` / `resetTaskDueDate`).
pub fn set_task_due_date(task_id: &str, due: Option<String>) {
    let g = expect_context::<GlobalState>();
    let e = expect_context::<EntityState>();
    let mut f = Map::new();
    match &due {
        Some(d) => {
            f.insert("dueDate".into(), json!(d));
        }
        None => {
            f.insert("clearDueDate".into(), json!(true));
            f.insert("clearDueTime".into(), json!(true));
        }
    }
    send_task_update(
        g,
        e,
        task_id,
        f,
        move |t| {
            t.due_date = due.unwrap_or_default();
            if t.due_date.is_empty() {
                t.due_time = String::new();
            }
        },
        "Couldn't update the due date",
    );
}

/// Check icon: circle check; filled teal when completed.
#[component]
pub fn CheckIcon(
    #[prop(into)] completed: Signal<bool>,
    #[prop(into)] on_toggle: Callback<()>,
    #[prop(into, optional)] transitioning: Signal<bool>,
) -> impl IntoView {
    view! {
        <button
            type="button"
            class="pl-check-icon"
            data-completed=move || completed.get().then_some("")
            data-transitioning=move || transitioning.get().then_some("")
            aria-label=move || if completed.get() { "Mark incomplete" } else { "Mark complete" }
            aria-pressed=move || completed.get().to_string()
            on:click=move |ev| {
                ev.stop_propagation();
                ev.prevent_default();
                on_toggle.run(());
            }
        >
            {move || {
                if completed.get() {
                    view! { <Icon icon=IconName::CheckCircleFilled inherit=true /> }.into_any()
                } else {
                    view! { <Icon icon=IconName::CheckCircle inherit=true /> }.into_any()
                }
            }}
        </button>
    }
}

/// Due date: the formatted due date (red when overdue).
#[component]
pub fn DueDateText(
    #[prop(into)] due_date: Signal<String>,
    #[prop(into, optional)] due_time: Signal<String>,
    #[prop(into, optional)] fallback: String,
) -> impl IntoView {
    view! {
        <span
            class="pl-text pl-text--xs pl-due-date"
            data-overdue=move || is_overdue(&due_date.get(), tz_offset()).then_some("")
        >
            {move || {
                let d = due_date.get();
                if d.is_empty() { fallback.clone() } else { format_due_date(&d, tz_offset()) }
            }}
            {move || {
                let t = due_time.get();
                (!t.is_empty()).then(|| view! { <span style="margin-left:var(--spacing-1)">{format_due_time(&t, tz_offset())}</span> })
            }}
        </span>
    }
}

/// Project chip (badge variant): solid badge in the project's color.
#[component]
pub fn ProjectChip(#[prop(into)] project_id: String) -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let id = StoredValue::new(project_id);
    let name = move || {
        id.with_value(|id| g.projects.with(id, |p| p.map(|p| p.name.clone())))
            .unwrap_or_default()
    };
    view! {
        <span class="pl-project-chip" style=move || format!("--chip-bg:{}", token(&id.with_value(|id| g.project_color(id))))>
            <Badge solid=true class="pl-project-chip__badge">{name}</Badge>
        </span>
    }
}

/// The messages count shown next to a task (`feed`): feeds except the first.
#[component]
pub fn FeedCount(#[prop(into)] task_id: String) -> impl IntoView {
    let e = expect_context::<EntityState>();
    let id = StoredValue::new(task_id);
    let n = move || {
        id.with_value(|id| {
            e.task_feeds
                .all()
                .into_iter()
                .filter(|f| &f.task_id == id && !f.is_first)
                .count()
        })
    };
    view! {
        <Show when=move || { n() > 0 }>
            <span class="pl-feed-count">
                <span class="pl-text pl-text--xs">{n}</span>
                <Icon icon=IconName::MessageRounded size=IconSize::Sm color="fg.muted" />
            </span>
        </Show>
    }
}

/// Likes count next to a task (shown when liked).
#[component]
pub fn LikeCount(#[prop(into)] task_id: String) -> impl IntoView {
    let e = expect_context::<EntityState>();
    let id = StoredValue::new(task_id);
    let n = move || {
        id.with_value(|id| {
            e.task_likes
                .all()
                .into_iter()
                .filter(|l| &l.task_id == id)
                .count()
        })
    };
    view! {
        <Show when=move || { n() > 0 }>
            <span class="pl-feed-count">
                <span class="pl-text pl-text--xs">{n}</span>
                <Icon icon=IconName::OutlineLike size=IconSize::Sm color="fg.muted" />
            </span>
        </Show>
    }
}
