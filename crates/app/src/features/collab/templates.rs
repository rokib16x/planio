//! The sidebar's "Create project → Use a template / Import spreadsheet":
//! both build a project from sections of tasks with the existing project,
//! section and task mutations, then open it.

use chrono::NaiveDate;
use leptos::{prelude::*, task::spawn_local};
use serde::Deserialize;
use serde_json::json;

use super::common::{date_input_to_api, fetch};
use crate::{
    components::ui::{
        Button, ButtonVariant, Dialog, DialogBody, DialogCloseButton, DialogFooter, DialogHeader,
        Input, Palette, Textarea, use_toasts,
    },
    features::project::commands::create_project,
    realtime::request_id,
    state::global::GlobalState,
};

/// A task to create: name and an optional `YYYY-MM-DD` due date.
#[derive(Debug, Clone, PartialEq)]
pub struct TaskSpec {
    pub name: String,
    pub due: Option<String>,
}

/// Sections (in order) with their tasks.
pub type ProjectSpec = Vec<(String, Vec<TaskSpec>)>;

fn t(name: &str) -> TaskSpec {
    TaskSpec {
        name: name.into(),
        due: None,
    }
}

/// Built-in templates: `(key, title, description, sections)`.
pub fn templates() -> Vec<(&'static str, &'static str, &'static str, ProjectSpec)> {
    vec![
        (
            "launch",
            "Product launch",
            "Plan, build and announce a release.",
            vec![
                (
                    "Planning".into(),
                    vec![
                        t("Define launch goals"),
                        t("Pick the launch date"),
                        t("Assign owners"),
                    ],
                ),
                (
                    "Build".into(),
                    vec![t("Finish features"), t("QA pass"), t("Write release notes")],
                ),
                (
                    "Launch".into(),
                    vec![
                        t("Publish announcement"),
                        t("Email customers"),
                        t("Monitor feedback"),
                    ],
                ),
            ],
        ),
        (
            "bugs",
            "Bug tracking",
            "Triage and fix reported issues.",
            vec![
                (
                    "New".into(),
                    vec![t("Example: login button misaligned on mobile")],
                ),
                ("In progress".into(), vec![]),
                ("Ready for QA".into(), vec![]),
                ("Done".into(), vec![]),
            ],
        ),
        (
            "meeting",
            "Weekly team meeting",
            "Agenda, decisions and follow-ups.",
            vec![
                (
                    "Agenda".into(),
                    vec![
                        t("Wins of the week"),
                        t("Blockers"),
                        t("Upcoming deadlines"),
                    ],
                ),
                ("Decisions".into(), vec![]),
                ("Follow-ups".into(), vec![]),
            ],
        ),
        (
            "campaign",
            "Marketing campaign",
            "From brief to results.",
            vec![
                ("Brief".into(), vec![t("Audience and message"), t("Budget")]),
                (
                    "Content".into(),
                    vec![t("Landing page"), t("Social posts"), t("Newsletter")],
                ),
                (
                    "Results".into(),
                    vec![t("Collect metrics"), t("Retrospective")],
                ),
            ],
        ),
    ]
}

/// Split one CSV line (quotes and `""` escapes supported; `,`, `;` or tab separated).
fn csv_fields(line: &str, sep: char) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                cur.push('"');
                chars.next();
            }
            '"' => quoted = !quoted,
            c if c == sep && !quoted => out.push(std::mem::take(&mut cur).trim().to_owned()),
            c => cur.push(c),
        }
    }
    out.push(cur.trim().to_owned());
    out
}

/// Parse a spreadsheet export: a header row naming the columns (`name`/`task`,
/// `section`, `due date`) or, without one, columns name, section, due date.
/// Tasks without a section go to "Imported".
pub fn parse_csv(text: &str) -> ProjectSpec {
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    let Some(first) = lines.first() else {
        return Vec::new();
    };
    let sep = if first.contains('\t') {
        '\t'
    } else if first.matches(';').count() > first.matches(',').count() {
        ';'
    } else {
        ','
    };
    let head: Vec<String> = csv_fields(first, sep)
        .into_iter()
        .map(|h| h.to_lowercase())
        .collect();
    let find = |names: &[&str]| {
        head.iter()
            .position(|h| names.iter().any(|n| h == n || h.contains(n)))
    };
    let named = find(&["name", "task", "title"]);
    let (name_i, section_i, due_i, skip) = match named {
        Some(n) => (
            n,
            find(&["section", "column", "list", "status"]),
            find(&["due"]),
            1,
        ),
        None => (0, Some(1), Some(2), 0),
    };
    let mut spec: ProjectSpec = Vec::new();
    for line in lines.iter().skip(skip) {
        let f = csv_fields(line, sep);
        let name = f.get(name_i).cloned().unwrap_or_default();
        if name.is_empty() {
            continue;
        }
        let section = section_i
            .and_then(|i| f.get(i).cloned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "Imported".into());
        let due = due_i.and_then(|i| f.get(i)).and_then(|d| {
            ["%Y-%m-%d", "%m/%d/%Y", "%d.%m.%Y"]
                .iter()
                .find_map(|fmt| NaiveDate::parse_from_str(d, fmt).ok())
                .map(|d| d.format("%Y-%m-%d").to_string())
        });
        let task = TaskSpec { name, due };
        match spec.iter_mut().find(|(s, _)| *s == section) {
            Some((_, tasks)) => tasks.push(task),
            None => spec.push((section, vec![task])),
        }
    }
    spec
}

#[derive(Deserialize)]
struct Section {
    id: String,
}

/// Create the project, its sections and tasks. Returns the project id.
async fn build_project(g: GlobalState, name: String, spec: ProjectSpec) -> Result<String, String> {
    let (Some(ws), Some(me)) = (untrack(|| g.workspace_id()), untrack(|| g.me_id())) else {
        return Err("The workspace is not loaded yet".into());
    };
    let project = create_project(g, name, String::new(), String::new(), false)
        .await
        .map_err(|e| e.to_string())?;
    #[derive(Deserialize)]
    struct Conn {
        edges: Vec<Edge>,
    }
    #[derive(Deserialize)]
    struct Edge {
        node: Section,
    }
    let first = fetch::<Conn>(
        super::graphql::PROJECT_SECTIONS,
        "projectTaskSections",
        json!({ "where": { "projectID": project.id } }),
    )
    .await?
    .edges
    .into_iter()
    .next()
    .map(|e| e.node.id);
    let rid = request_id();
    for (i, (section, tasks)) in spec.into_iter().enumerate() {
        let section_id = match (i, &first) {
            (0, Some(id)) => id.clone(),
            _ => {
                fetch::<Section>(
                    "mutation TplSection($input: CreateProjectTaskSectionInput!) { createProjectTaskSection(input: $input) { id } }",
                    "createProjectTaskSection",
                    json!({ "input": { "projectId": project.id, "workspaceId": ws, "requestId": rid } }),
                )
                .await?
                .id
            }
        };
        fetch::<serde_json::Value>(
            "mutation TplRename($input: UpdateProjectTaskSectionInput!) { updateProjectTaskSection(input: $input) { id } }",
            "updateProjectTaskSection",
            json!({ "input": { "id": section_id, "name": section, "workspaceId": ws, "requestId": rid } }),
        )
        .await?;
        for task in tasks {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct Pt {
                task_id: String,
            }
            let pt = fetch::<Pt>(
                "mutation TplTask($input: CreateProjectTaskInput!) { createProjectTask(input: $input) { taskId } }",
                "createProjectTask",
                json!({ "input": { "projectId": project.id, "projectTaskSectionId": section_id, "createdBy": me, "workspaceId": ws, "requestId": rid } }),
            )
            .await?;
            let mut input =
                json!({ "id": pt.task_id, "name": task.name, "workspaceId": ws, "requestId": rid });
            if let Some(d) = task.due.as_deref().and_then(date_input_to_api) {
                input["dueDate"] = json!(d);
            }
            fetch::<serde_json::Value>(
                "mutation TplTaskName($input: UpdateTaskInput!) { updateTask(input: $input) { id } }",
                "updateTask",
                json!({ "input": input }),
            )
            .await?;
        }
    }
    Ok(project.id)
}

/// "Use a template".
#[component]
pub fn TemplateDialog(open: RwSignal<bool>) -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let navigate = crate::nav::stored_navigate();
    let choice = RwSignal::new("launch".to_owned());
    let name = RwSignal::new("Product launch".to_owned());
    let busy = RwSignal::new(false);
    let create = move || {
        let key = choice.get_untracked();
        let Some((_, _, _, spec)) = templates().into_iter().find(|t| t.0 == key) else {
            return;
        };
        let n = name.get_untracked().trim().to_owned();
        if n.is_empty() {
            return;
        }
        busy.set(true);
        spawn_local(async move {
            let r = build_project(g, n, spec).await;
            busy.set(false);
            match r {
                Ok(id) => {
                    open.set(false);
                    navigate
                        .with_value(|nav| nav(&format!("/projects/{id}/list"), Default::default()));
                }
                Err(e) => {
                    use_toasts().error("Couldn't create the project", e);
                }
            }
        });
    };
    view! {
        <Dialog open=open size="md">
            <DialogHeader>"New project from a template"</DialogHeader>
            <DialogCloseButton />
            <DialogBody>
                <div class="pl-collab-form" data-testid="TemplateDialog">
                    <div class="pl-collab-templates" role="radiogroup" aria-label="Template">
                        {templates()
                            .into_iter()
                            .map(|(key, title, desc, spec)| {
                                let sections = spec.iter().map(|s| s.0.clone()).collect::<Vec<_>>().join(" · ");
                                view! {
                                    <button
                                        type="button"
                                        role="radio"
                                        class="pl-collab-template"
                                        aria-checked=move || (choice.get() == key).to_string()
                                        on:click=move |_| {
                                            choice.set(key.to_owned());
                                            name.set(title.to_owned());
                                        }
                                    >
                                        <span class="pl-text pl-text--sm pl-text--medium">{title}</span>
                                        <span class="pl-text pl-text--xs pl-collab-muted">{desc}</span>
                                        <span class="pl-text pl-text--xs pl-collab-muted">{sections}</span>
                                    </button>
                                }
                            })
                            .collect_view()}
                    </div>
                    <label class="pl-collab-label" for="tpl-name">"Project name"</label>
                    <Input id="tpl-name" value=name />
                </div>
            </DialogBody>
            <DialogFooter>
                <Button variant=ButtonVariant::Ghost on:click=move |_| open.set(false)>"Cancel"</Button>
                <Button palette=Palette::Teal loading=busy disabled=Signal::derive(move || name.get().trim().is_empty()) on:click=move |_| create()>
                    "Create project"
                </Button>
            </DialogFooter>
        </Dialog>
    }
}

/// "Import spreadsheet": paste CSV (or pick a .csv file).
#[component]
pub fn ImportDialog(open: RwSignal<bool>) -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let navigate = crate::nav::stored_navigate();
    let name = RwSignal::new(String::new());
    let text = RwSignal::new(String::new());
    let busy = RwSignal::new(false);
    let spec = Memo::new(move |_| parse_csv(&text.get()));
    let count = move || spec.with(|s| s.iter().map(|x| x.1.len()).sum::<usize>());
    let on_file = move |ev: leptos::ev::Event| {
        #[cfg(feature = "hydrate")]
        {
            use wasm_bindgen::{JsCast, JsValue, closure::Closure};
            let get = |o: &JsValue, k: &str| {
                js_sys::Reflect::get(o, &k.into())
                    .ok()
                    .filter(|v| !v.is_undefined() && !v.is_null())
            };
            let Some(target) = ev.target() else { return };
            let Some(file) = get(&target, "files")
                .and_then(|f| js_sys::Reflect::get(&f, &0.into()).ok())
                .filter(|f| !f.is_undefined())
            else {
                return;
            };
            if name.get_untracked().is_empty()
                && let Some(n) = get(&file, "name").and_then(|n| n.as_string())
            {
                name.set(n.trim_end_matches(".csv").to_owned());
            }
            let Some(read) = get(&file, "text").and_then(|f| f.dyn_into::<js_sys::Function>().ok())
            else {
                return;
            };
            let Ok(promise) = read.call0(&file) else {
                return;
            };
            let promise: js_sys::Promise = promise.unchecked_into();
            let done = Closure::once(move |v: JsValue| {
                if let Some(s) = v.as_string() {
                    text.set(s);
                }
            });
            let _ = promise.then(&done);
            done.forget();
        }
        #[cfg(not(feature = "hydrate"))]
        let _ = ev;
    };
    let create = move || {
        let n = name.get_untracked().trim().to_owned();
        let s = spec.get_untracked();
        if n.is_empty() || s.is_empty() {
            return;
        }
        busy.set(true);
        spawn_local(async move {
            let r = build_project(g, n, s).await;
            busy.set(false);
            match r {
                Ok(id) => {
                    open.set(false);
                    text.set(String::new());
                    name.set(String::new());
                    navigate
                        .with_value(|nav| nav(&format!("/projects/{id}/list"), Default::default()));
                }
                Err(e) => {
                    use_toasts().error("Couldn't import the spreadsheet", e);
                }
            }
        });
    };
    view! {
        <Dialog open=open size="md">
            <DialogHeader>"Import a spreadsheet"</DialogHeader>
            <DialogCloseButton />
            <DialogBody>
                <div class="pl-collab-form" data-testid="ImportDialog">
                    <p class="pl-text pl-text--sm">
                        "Paste CSV exported from a spreadsheet, or pick a .csv file. Columns: task name, section, due date (a header row with these names is recognized)."
                    </p>
                    <input type="file" accept=".csv,text/csv,text/plain" aria-label="CSV file" on:change=on_file />
                    <Textarea value=text rows=6 placeholder="Name,Section,Due date\nWrite brief,Planning,2026-12-01" />
                    <label class="pl-collab-label" for="import-name">"Project name"</label>
                    <Input id="import-name" value=name placeholder="Imported project" />
                    <p class="pl-text pl-text--xs pl-collab-muted">
                        {move || format!("{} tasks in {} sections", count(), spec.with(Vec::len))}
                    </p>
                </div>
            </DialogBody>
            <DialogFooter>
                <Button variant=ButtonVariant::Ghost on:click=move |_| open.set(false)>"Cancel"</Button>
                <Button
                    palette=Palette::Teal
                    loading=busy
                    disabled=Signal::derive(move || name.get().trim().is_empty() || count() == 0)
                    on:click=move |_| create()
                >
                    "Import"
                </Button>
            </DialogFooter>
        </Dialog>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csv_with_and_without_header() {
        let s = parse_csv(
            "Task name,Section,Due date\n\"Write, brief\",Plan,2026-12-01\nShip,,12/24/2026\n\n",
        );
        assert_eq!(s.len(), 2);
        assert_eq!(s[0].0, "Plan");
        assert_eq!(
            s[0].1[0],
            TaskSpec {
                name: "Write, brief".into(),
                due: Some("2026-12-01".into())
            }
        );
        assert_eq!(s[1].0, "Imported");
        assert_eq!(s[1].1[0].due.as_deref(), Some("2026-12-24"));
        let s = parse_csv("A;Todo\nB;Done\nC;Todo");
        assert_eq!(s.iter().map(|x| x.1.len()).collect::<Vec<_>>(), vec![2, 1]);
        assert!(parse_csv("").is_empty());
        assert_eq!(templates().len(), 4);
    }
}
