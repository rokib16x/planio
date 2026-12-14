//! Print views: `/print/projects/:projectId`, `/print/tasks/:taskId` and
//! `/print/my_tasks?workspace=<id>` (outside the app shell). They open the browser's print dialog once the
//! data has rendered, unless the URL has `?print=0`.

use leptos::{prelude::*, task::spawn_local};
use leptos_meta::Title;
use leptos_router::hooks::{use_params_map, use_query_map};
use serde_json::{Value, json};

use super::{
    api::{ExportFile, TaskPrint, local_date, print_page, query},
    graphql as q,
};
use crate::{api::handle_error, auth::RequireAuth};

/// A date of the export (`YYYY-MM-DD`) or an API timestamp as "Nov 2, 2026".
pub fn print_date(s: &str) -> String {
    let d = chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d")
        .ok()
        .or_else(|| local_date(s));
    d.map(|d| d.format("%b %-d, %Y").to_string())
        .unwrap_or_default()
}

fn str_of<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// One table row of the project print view (a task or a subtask at `depth`).
#[derive(Debug, Clone, PartialEq)]
pub struct PrintRow {
    pub depth: usize,
    pub name: String,
    pub completed: bool,
    pub milestone: bool,
    pub assignee: String,
    pub start: String,
    pub due: String,
}

/// Flatten an exported task and its subtasks into rows.
pub fn flatten_task(t: &Value, depth: usize, out: &mut Vec<PrintRow>) {
    out.push(PrintRow {
        depth,
        name: str_of(t, "name").to_owned(),
        completed: t.get("completed").and_then(Value::as_bool).unwrap_or(false),
        milestone: str_of(t, "kind") == "MILESTONE",
        assignee: t
            .get("assignee")
            .map(|a| str_of(a, "name").to_owned())
            .unwrap_or_default(),
        start: print_date(str_of(t, "startDate")),
        due: print_date(str_of(t, "dueDate")),
    });
    if let Some(subs) = t.get("subtasks").and_then(Value::as_array) {
        for s in subs {
            flatten_task(s, depth + 1, out);
        }
    }
}

/// Whether the URL asks not to open the print dialog (`?print=0`).
fn auto_print() -> Memo<bool> {
    let query = use_query_map();
    Memo::new(move |_| query.with(|q| q.get("print").as_deref() != Some("0")))
}

/// Open the print dialog after the next paint.
fn print_soon() {
    #[cfg(feature = "hydrate")]
    leptos::leptos_dom::helpers::request_animation_frame(|| {
        leptos::leptos_dom::helpers::request_animation_frame(print_page);
    });
}

fn go_back(fallback: &str) {
    #[cfg(feature = "hydrate")]
    if let Some(w) = web_sys::window() {
        let has_history = w
            .history()
            .map(|h| h.length().unwrap_or(0) > 1)
            .unwrap_or(false);
        if has_history {
            if let Ok(h) = w.history() {
                let _ = h.back();
            }
        } else {
            let _ = w.location().set_href(fallback);
        }
    }
    #[cfg(not(feature = "hydrate"))]
    let _ = fallback;
}

#[component]
fn PrintToolbar(back: String) -> impl IntoView {
    let back = StoredValue::new(back);
    view! {
        <div class="pl-print__toolbar" role="toolbar" aria-label="Print">
            <button type="button" class="pl-print__button" on:click=move |_| go_back(&back.get_value())>
                "← Back"
            </button>
            <button type="button" class="pl-print__button pl-print__button--primary" on:click=move |_| print_page()>
                "Print"
            </button>
        </div>
    }
}

#[derive(Clone)]
enum Load<T> {
    Loading,
    Ready(T),
    Failed(String),
}

fn status_view<T>(state: &Load<T>) -> Option<AnyView> {
    match state {
        Load::Loading => {
            Some(view! { <p class="pl-print__status" aria-busy="true">"Loading…"</p> }.into_any())
        }
        Load::Failed(e) => Some(
            view! {
                <p class="pl-print__status" role="alert">
                    "Couldn't load this page: "
                    {e.clone()}
                </p>
            }
            .into_any(),
        ),
        Load::Ready(_) => None,
    }
}

#[component]
pub fn ProjectPrintPage() -> impl IntoView {
    view! {
        <RequireAuth>
            <ProjectPrint />
        </RequireAuth>
    }
}

#[component]
fn ProjectPrint() -> impl IntoView {
    let params = use_params_map();
    let project_id = Memo::new(move |_| params.with(|p| p.get("projectId")).unwrap_or_default());
    let state = RwSignal::new(Load::<Value>::Loading);
    let auto = auto_print();
    Effect::new(move |_| {
        let id = project_id.get();
        spawn_local(async move {
            let res = query::<ExportFile>(
                q::EXPORT_PROJECT,
                "exportProject",
                json!({ "projectId": id, "format": "JSON" }),
            )
            .await;
            match res.map(|f| serde_json::from_str::<Value>(&f.content)) {
                Ok(Ok(doc)) => {
                    state.try_set(Load::Ready(doc));
                    if auto.get_untracked() {
                        print_soon();
                    }
                }
                Ok(Err(e)) => {
                    state.try_set(Load::Failed(e.to_string()));
                }
                Err(e) => {
                    state.try_set(Load::Failed(handle_error(e).to_string()));
                }
            }
        });
    });
    let title = move || match state.get() {
        Load::Ready(d) => format!("{} - Print | Planio", str_of(&d["project"], "name")),
        _ => "Print | Planio".into(),
    };
    view! {
        <Title text=title />
        <div class="pl-print" data-testid="ProjectPrint">
            <PrintToolbar back=format!("/projects/{}/list", project_id.get_untracked()) />
            {move || {
                let s = state.get();
                if let Some(v) = status_view(&s) {
                    return v;
                }
                let Load::Ready(doc) = s else { return ().into_any() };
                let p = &doc["project"];
                let description = str_of(p, "description").to_owned();
                let mut meta: Vec<String> = Vec::new();
                let due = print_date(str_of(p, "dueDate"));
                if !due.is_empty() {
                    meta.push(format!("Due {due}"));
                }
                if p.get("isPrivate").and_then(Value::as_bool) == Some(true) {
                    meta.push("Private to members".into());
                }
                if p.get("archived").and_then(Value::as_bool) == Some(true) {
                    meta.push("Archived".into());
                }
                meta.push(format!("Printed {}", chrono::Local::now().format("%b %-d, %Y")));
                let sections = doc["sections"].as_array().cloned().unwrap_or_default();
                view! {
                    <article class="pl-print__doc">
                        <header class="pl-print__header">
                            <h1 class="pl-print__title">{str_of(p, "name").to_owned()}</h1>
                            <p class="pl-print__meta">{meta.join(" · ")}</p>
                        </header>
                        {(!description.is_empty()).then(|| view! { <p class="pl-print__description">{description}</p> })}
                        {sections
                            .into_iter()
                            .map(|s| {
                                let mut rows = Vec::new();
                                for t in s["tasks"].as_array().cloned().unwrap_or_default() {
                                    flatten_task(&t, 0, &mut rows);
                                }
                                view! { <PrintSection name=str_of(&s, "name").to_owned() rows=rows /> }
                            })
                            .collect_view()}
                    </article>
                }
                    .into_any()
            }}
        </div>
    }
}

#[component]
pub fn MyTasksPrintPage() -> impl IntoView {
    view! {
        <RequireAuth>
            <MyTasksPrint />
        </RequireAuth>
    }
}

/// The viewer's My Tasks of `?workspace=` (`exportMyTasks` JSON), by section;
/// the third column lists each task's projects instead of the assignee.
#[component]
fn MyTasksPrint() -> impl IntoView {
    let q = use_query_map();
    let workspace = Memo::new(move |_| q.with(|q| q.get("workspace")).unwrap_or_default());
    let state = RwSignal::new(Load::<Value>::Loading);
    let auto = auto_print();
    Effect::new(move |_| {
        let ws = workspace.get();
        spawn_local(async move {
            let res = query::<ExportFile>(
                q::EXPORT_MY_TASKS,
                "exportMyTasks",
                json!({ "workspaceId": ws, "format": "JSON" }),
            )
            .await;
            match res.map(|f| serde_json::from_str::<Value>(&f.content)) {
                Ok(Ok(doc)) => {
                    state.try_set(Load::Ready(doc));
                    if auto.get_untracked() {
                        print_soon();
                    }
                }
                Ok(Err(e)) => {
                    state.try_set(Load::Failed(e.to_string()));
                }
                Err(e) => {
                    state.try_set(Load::Failed(handle_error(e).to_string()));
                }
            }
        });
    });
    view! {
        <Title text="My Tasks - Print | Planio" />
        <div class="pl-print" data-testid="MyTasksPrint">
            <PrintToolbar back="/my_tasks/list".to_owned() />
            {move || {
                let s = state.get();
                if let Some(v) = status_view(&s) {
                    return v;
                }
                let Load::Ready(doc) = s else { return ().into_any() };
                let meta = [
                    str_of(&doc["teammate"], "name").to_owned(),
                    str_of(&doc["workspace"], "name").to_owned(),
                    format!("Printed {}", chrono::Local::now().format("%b %-d, %Y")),
                ]
                .into_iter()
                .filter(|x| !x.is_empty())
                .collect::<Vec<_>>()
                .join(" · ");
                let sections = doc["sections"].as_array().cloned().unwrap_or_default();
                view! {
                    <article class="pl-print__doc">
                        <header class="pl-print__header">
                            <h1 class="pl-print__title">"My Tasks"</h1>
                            <p class="pl-print__meta">{meta}</p>
                        </header>
                        {sections
                            .into_iter()
                            .map(|s| {
                                let mut rows = Vec::new();
                                for t in s["tasks"].as_array().cloned().unwrap_or_default() {
                                    flatten_task(&t, 0, &mut rows);
                                    if let Some(r) = rows.last_mut() {
                                        r.assignee = t["projects"]
                                            .as_array()
                                            .map(|p| p.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", "))
                                            .unwrap_or_default();
                                    }
                                }
                                view! { <PrintSection name=str_of(&s, "name").to_owned() rows=rows third="Projects" /> }
                            })
                            .collect_view()}
                    </article>
                }
                    .into_any()
            }}
        </div>
    }
}

#[component]
fn PrintSection(
    name: String,
    rows: Vec<PrintRow>,
    /// Header of the third column (the rows' `assignee` text).
    #[prop(default = "Assignee")]
    third: &'static str,
) -> impl IntoView {
    let count = rows.iter().filter(|r| r.depth == 0).count();
    view! {
        <section class="pl-print__section">
            <h2 class="pl-print__section-title">
                {name}
                <span class="pl-print__count">{format!(" ({count})")}</span>
            </h2>
            {if rows.is_empty() {
                view! { <p class="pl-print__empty">"No tasks"</p> }.into_any()
            } else {
                view! {
                    <table class="pl-print__table">
                        <thead>
                            <tr>
                                <th scope="col" class="pl-print__check-col"><span class="pl-sr-only">"Done"</span></th>
                                <th scope="col">"Task"</th>
                                <th scope="col">{third}</th>
                                <th scope="col">"Start"</th>
                                <th scope="col">"Due"</th>
                            </tr>
                        </thead>
                        <tbody>
                            {rows
                                .into_iter()
                                .map(|r| {
                                    view! {
                                        <tr data-completed=r.completed.then_some("") data-depth=r.depth>
                                            <td class="pl-print__check-col">
                                                <span class="pl-print__check" aria-label=if r.completed { "Completed" } else { "Not completed" }>
                                                    {if r.completed { "☑" } else { "☐" }}
                                                </span>
                                            </td>
                                            <td style=format!("padding-left:{}em", 0.5 + r.depth as f32 * 1.5)>
                                                {r.milestone.then_some("◆ ")}
                                                {r.name}
                                            </td>
                                            <td>{r.assignee}</td>
                                            <td>{r.start}</td>
                                            <td>{r.due}</td>
                                        </tr>
                                    }
                                })
                                .collect_view()}
                        </tbody>
                    </table>
                }
                    .into_any()
            }}
        </section>
    }
}

#[component]
pub fn TaskPrintPage() -> impl IntoView {
    view! {
        <RequireAuth>
            <TaskPrintView />
        </RequireAuth>
    }
}

fn kind_label(kind: &str) -> &'static str {
    match kind {
        "MILESTONE" => "Milestone",
        "APPROVAL" => "Approval",
        _ => "Task",
    }
}

#[component]
fn TaskPrintView() -> impl IntoView {
    let params = use_params_map();
    let task_id = Memo::new(move |_| params.with(|p| p.get("taskId")).unwrap_or_default());
    let state = RwSignal::new(Load::<TaskPrint>::Loading);
    let auto = auto_print();
    Effect::new(move |_| {
        let id = task_id.get();
        spawn_local(async move {
            match query::<TaskPrint>(q::TASK_PRINT, "taskPrint", json!({ "taskId": id })).await {
                Ok(t) => {
                    state.try_set(Load::Ready(t));
                    if auto.get_untracked() {
                        print_soon();
                    }
                }
                Err(e) => {
                    state.try_set(Load::Failed(handle_error(e).to_string()));
                }
            }
        });
    });
    let title = move || match state.get() {
        Load::Ready(t) => format!("{} - Print | Planio", t.name),
        _ => "Print | Planio".into(),
    };
    view! {
        <Title text=title />
        <div class="pl-print" data-testid="TaskPrint">
            <PrintToolbar back="/my_tasks/list".to_owned() />
            {move || {
                let s = state.get();
                if let Some(v) = status_view(&s) {
                    return v;
                }
                let Load::Ready(t) = s else { return ().into_any() };
                let status = if t.completed {
                    if t.task_kind == "APPROVAL" { "Approved" } else { "Completed" }
                } else {
                    "Not completed"
                };
                let fields: Vec<(&'static str, String)> = vec![
                    ("Status", format!("{} · {status}", kind_label(&t.task_kind))),
                    ("Assignee", t.assignee_name.clone().unwrap_or_else(|| "No assignee".into())),
                    ("Start date", t.start_date.as_deref().map(print_date).unwrap_or_default()),
                    ("Due date", t.due_date.as_deref().map(print_date).unwrap_or_default()),
                    ("Projects", t.project_names.join(", ")),
                    ("Tags", t.tag_names.join(", ")),
                    ("Created", print_date(&t.created_at)),
                ];
                view! {
                    <article class="pl-print__doc">
                        <header class="pl-print__header">
                            <h1 class="pl-print__title">{t.name.clone()}</h1>
                        </header>
                        <dl class="pl-print__fields">
                            {fields
                                .into_iter()
                                .filter(|(_, v)| !v.is_empty())
                                .map(|(k, v)| view! { <dt>{k}</dt><dd>{v}</dd> })
                                .collect_view()}
                        </dl>
                        {(!t.description.is_empty()).then(|| view! {
                            <section class="pl-print__section">
                                <h2 class="pl-print__section-title">"Description"</h2>
                                <p class="pl-print__description">{t.description.clone()}</p>
                            </section>
                        })}
                        {(!t.subtasks.is_empty()).then(|| view! {
                            <section class="pl-print__section">
                                <h2 class="pl-print__section-title">{format!("Subtasks ({})", t.subtasks.len())}</h2>
                                <table class="pl-print__table">
                                    <thead>
                                        <tr>
                                            <th scope="col" class="pl-print__check-col"><span class="pl-sr-only">"Done"</span></th>
                                            <th scope="col">"Subtask"</th>
                                            <th scope="col">"Assignee"</th>
                                            <th scope="col">"Due"</th>
                                        </tr>
                                    </thead>
                                    <tbody>
                                        {t.subtasks.iter().map(|s| view! {
                                            <tr data-completed=s.completed.then_some("")>
                                                <td class="pl-print__check-col">{if s.completed { "☑" } else { "☐" }}</td>
                                                <td>{s.name.clone()}</td>
                                                <td>{s.assignee_name.clone().unwrap_or_default()}</td>
                                                <td>{s.due_date.as_deref().map(print_date).unwrap_or_default()}</td>
                                            </tr>
                                        }).collect_view()}
                                    </tbody>
                                </table>
                            </section>
                        })}
                        {(!t.comments.is_empty()).then(|| view! {
                            <section class="pl-print__section">
                                <h2 class="pl-print__section-title">{format!("Comments ({})", t.comments.len())}</h2>
                                <ol class="pl-print__comments">
                                    {t.comments.iter().map(|c| view! {
                                        <li>
                                            <p class="pl-print__comment-meta">
                                                <strong>{c.author_name.clone()}</strong>
                                                {format!(" · {}", print_date(&c.created_at))}
                                            </p>
                                            <p class="pl-print__comment-text">{c.text.clone()}</p>
                                        </li>
                                    }).collect_view()}
                                </ol>
                            </section>
                        })}
                    </article>
                }
                    .into_any()
            }}
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flatten_nested_tasks() {
        let t = json!({
            "name": "Design", "completed": true, "kind": "TASK",
            "assignee": { "name": "Ann", "email": "a@x" },
            "startDate": "2026-11-02", "dueDate": "2026-11-06",
            "subtasks": [{ "name": "Sub", "completed": false, "kind": "MILESTONE", "assignee": null,
                           "startDate": null, "dueDate": null, "subtasks": [] }]
        });
        let mut rows = Vec::new();
        flatten_task(&t, 0, &mut rows);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].assignee, "Ann");
        assert_eq!(rows[0].start, "Nov 2, 2026");
        assert_eq!(rows[0].due, "Nov 6, 2026");
        assert!(rows[0].completed);
        assert_eq!(rows[1].depth, 1);
        assert!(rows[1].milestone);
        assert_eq!(rows[1].due, "");
    }
}
