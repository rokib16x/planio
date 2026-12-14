//! `/import`: bring tasks in from Trello (CSV or JSON board export), Jira,
//! Asana or Monday CSV exports, or a generic CSV.
//!
//! Pick a project, a source and a file; the server parses it with the
//! source's column preset and returns a dry run (what would be created,
//! assignee matches, warnings). The column mapping can be changed and the
//! preview refreshed. "Import" starts a background job whose progress and
//! summary arrive on `importJobUpdated` (polled as a fallback). Rows imported
//! before are skipped; importing the same file again asks for confirmation.

use leptos::{prelude::*, task::spawn_local};
use leptos_router::hooks::use_query_map;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::{fetch, graphql as q, when};
use crate::{
    components::ui::{
        Badge, Button, ButtonSize, ButtonVariant, Icon, IconName, IconSize, Palette, Spinner,
        use_toasts,
    },
    features::{collab::common::CollabPage, planning::api::read_picked_file},
    realtime::use_subscription,
    state::global::GlobalState,
};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SourceRow {
    source: String,
    label: String,
    format: String,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Mapping {
    name: Option<String>,
    description: Option<String>,
    section: Option<String>,
    assignee: Option<String>,
    due_date: Option<String>,
    start_date: Option<String>,
    completed: Option<String>,
    tags: Option<String>,
    parent: Option<String>,
    external_id: Option<String>,
    comments: Option<String>,
}

impl Mapping {
    fn get(&self, k: &str) -> Option<String> {
        match k {
            "name" => self.name.clone(),
            "description" => self.description.clone(),
            "section" => self.section.clone(),
            "assignee" => self.assignee.clone(),
            "dueDate" => self.due_date.clone(),
            "startDate" => self.start_date.clone(),
            "completed" => self.completed.clone(),
            "tags" => self.tags.clone(),
            "parent" => self.parent.clone(),
            "externalId" => self.external_id.clone(),
            _ => self.comments.clone(),
        }
    }

    fn set(&mut self, k: &str, v: Option<String>) {
        let slot = match k {
            "name" => &mut self.name,
            "description" => &mut self.description,
            "section" => &mut self.section,
            "assignee" => &mut self.assignee,
            "dueDate" => &mut self.due_date,
            "startDate" => &mut self.start_date,
            "completed" => &mut self.completed,
            "tags" => &mut self.tags,
            "parent" => &mut self.parent,
            "externalId" => &mut self.external_id,
            _ => &mut self.comments,
        };
        *slot = v;
    }
}

const TARGETS: &[(&str, &str)] = &[
    ("name", "Task name"),
    ("description", "Description"),
    ("section", "Section"),
    ("assignee", "Assignee (email or name)"),
    ("dueDate", "Due date"),
    ("startDate", "Start date"),
    ("completed", "Completed / status"),
    ("tags", "Tags"),
    ("parent", "Parent (subtasks)"),
    ("externalId", "Unique id"),
    ("comments", "Comments"),
];

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Report {
    rows: i32,
    tasks_created: i32,
    subtasks_created: i32,
    sections_created: Vec<String>,
    tags_created: Vec<String>,
    comments_created: i32,
    completed: i32,
    assigned: i32,
    unmatched_assignees: Vec<String>,
    skipped_existing: i32,
    warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SampleRow {
    line: i32,
    name: String,
    section: String,
    assignee: String,
    due_date: Option<String>,
    completed: bool,
    tags: Vec<String>,
    parent: String,
    subtasks: i32,
    comments: i32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Preview {
    headers: Vec<String>,
    already_imported_at: Option<String>,
    mapping: Mapping,
    sample: Vec<SampleRow>,
    report: Report,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Job {
    id: String,
    project_id: String,
    source: String,
    file_name: String,
    status: String,
    total: i32,
    processed: i32,
    error: String,
    created_at: String,
    report: Report,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SourcesData {
    import_sources: Vec<SourceRow>,
    import_jobs: Vec<Job>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct JobUpdated {
    import_job_updated: Job,
}

#[component]
pub fn ImportPage() -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let toasts = use_toasts();
    let query = use_query_map();
    let project = RwSignal::new(
        query
            .with_untracked(|q| q.get("project"))
            .unwrap_or_default(),
    );
    let source = RwSignal::new("trello".to_owned());
    let file_name = RwSignal::new(String::new());
    let content = RwSignal::new(String::new());
    let mapping = RwSignal::new(None::<Mapping>);
    let preview = RwSignal::new(None::<Preview>);
    let previewing = RwSignal::new(false);
    let error = RwSignal::new(None::<String>);
    let job = RwSignal::new(None::<Job>);
    let starting = RwSignal::new(false);
    let duplicate = RwSignal::new(false);
    let refresh = RwSignal::new(0u32);
    let file_ref = NodeRef::<leptos::html::Input>::new();

    let projects = Signal::derive(move || {
        let mut v: Vec<(String, String)> = g
            .projects
            .all()
            .into_iter()
            .filter(|p| p.archived_at.is_none() && !p.is_template)
            .map(|p| (p.id, p.name))
            .collect();
        v.sort_by_key(|(_, n)| n.to_lowercase());
        v
    });
    Effect::new(move |_| {
        if project.with(String::is_empty)
            && let Some((id, _)) = projects.get().first()
        {
            project.set(id.clone());
        }
    });
    let data = Resource::new(
        move || (g.workspace_id(), refresh.get()),
        |(ws, _)| async move {
            match ws {
                Some(w) => crate::api::gql::<SourcesData>(q::IMPORT_SOURCES, json!({ "w": w }))
                    .await
                    .ok(),
                None => None,
            }
        },
    );

    let run_preview = move || {
        let (p, s, c) = (
            project.get_untracked(),
            source.get_untracked(),
            content.get_untracked(),
        );
        if p.is_empty() || c.is_empty() {
            return;
        }
        previewing.set(true);
        error.set(None);
        let m = mapping.get_untracked();
        spawn_local(async move {
            match fetch::<Preview>(
                q::PREVIEW_IMPORT,
                "previewImport",
                json!({ "i": { "projectId": p, "source": s, "content": c, "mapping": m } }),
            )
            .await
            {
                Ok(pv) => {
                    mapping.set(Some(pv.mapping.clone()));
                    preview.set(Some(pv));
                }
                Err(e) => {
                    preview.set(None);
                    error.set(Some(e));
                }
            }
            previewing.set(false);
        });
    };
    let start = move |force: bool| {
        let (p, s, c, f) = (
            project.get_untracked(),
            source.get_untracked(),
            content.get_untracked(),
            file_name.get_untracked(),
        );
        starting.set(true);
        let m = mapping.get_untracked();
        spawn_local(async move {
            match fetch::<Job>(q::START_IMPORT, "startImport", json!({ "i": { "projectId": p, "source": s, "fileName": f, "content": c, "mapping": m, "force": force } })).await {
                Ok(j) => {
                    duplicate.set(false);
                    job.set(Some(j));
                }
                Err(e) if e.contains("already imported") || e.contains("being imported") => duplicate.set(true),
                Err(e) => {
                    toasts.error("Couldn't start the import", e);
                }
            }
            starting.set(false);
        });
    };
    // Live progress, with polling as a fallback.
    use_subscription::<JobUpdated, _, _>(
        q::IMPORT_JOB_UPDATED,
        move || job.with(|j| j.as_ref().map(|j| json!({ "id": j.id }))),
        move |d| job.set(Some(d.import_job_updated)),
    );
    #[cfg(feature = "hydrate")]
    {
        let handle = set_interval_with_handle(
            move || {
                let Some(j) = job.get_untracked() else { return };
                if matches!(j.status.as_str(), "succeeded" | "failed") {
                    return;
                }
                spawn_local(async move {
                    if let Ok(n) =
                        fetch::<Job>(q::IMPORT_JOB, "importJob", json!({ "id": j.id })).await
                    {
                        job.set(Some(n));
                    }
                });
            },
            std::time::Duration::from_millis(1500),
        );
        if let Ok(h) = handle {
            on_cleanup(move || h.clear());
        }
    }
    Effect::new(move |_| {
        if job.with(|j| {
            j.as_ref()
                .is_some_and(|j| j.status == "succeeded" || j.status == "failed")
        }) {
            refresh.update(|n| *n += 1);
        }
    });

    let reset = move || {
        job.set(None);
        preview.set(None);
        content.set(String::new());
        file_name.set(String::new());
        mapping.set(None);
        duplicate.set(false);
        if let Some(el) = file_ref.get_untracked() {
            el.set_value("");
        }
    };

    view! {
        <leptos_meta::Title text="Import | Planio" />
        <CollabPage title="Import" icon=IconName::Download testid="ImportPage">
            <div class="pl-collab-body pl-import">
                <p class="pl-collab-intro">
                    "Move work from Trello, Jira, Asana or Monday into a Planio project. Export a CSV (or Trello's JSON board export), pick it here, check the preview, then import. Importing the same rows again doesn't duplicate them."
                </p>
                <Show
                    when=move || job.with(Option::is_some)
                    fallback=move || view! {
                        <div class="pl-import__setup">
                            <label class="pl-collab-label" for="pl-import-project">"Into project"</label>
                            <select id="pl-import-project" class="pl-collab-select"
                                on:change=move |ev| { project.set(event_target_value(&ev)); preview.set(None); run_preview(); }>
                                {move || projects.get().into_iter().map(|(id, name)| {
                                    let id2 = id.clone();
                                    view! { <option value=id selected=move || project.get() == id2>{name}</option> }
                                }).collect_view()}
                            </select>
                            <label class="pl-collab-label" for="pl-import-source">"From"</label>
                            <Suspense fallback=|| ()>
                                {move || Suspend::new(async move {
                                    let sources = data.await.map(|d| d.import_sources).unwrap_or_default();
                                    view! {
                                        <select id="pl-import-source" class="pl-collab-select"
                                            on:change=move |ev| { source.set(event_target_value(&ev)); mapping.set(None); run_preview(); }>
                                            {sources.into_iter().map(|s| {
                                                let v = s.source.clone();
                                                view! { <option value=s.source.clone() selected=move || source.get() == v data-format=s.format.clone()>{s.label.clone()}</option> }
                                            }).collect_view()}
                                        </select>
                                    }
                                })}
                            </Suspense>
                            <label class="pl-collab-label" for="pl-import-file">"File"</label>
                            <input
                                id="pl-import-file"
                                node_ref=file_ref
                                type="file"
                                accept=move || if source.get() == "trello_json" { ".json,application/json" } else { ".csv,text/csv" }
                                on:change=move |ev| {
                                    let input: web_sys::HtmlInputElement = event_target(&ev);
                                    read_picked_file(&input, move |name, text| {
                                        if name.to_lowercase().ends_with(".json") && source.get_untracked() == "trello" {
                                            source.set("trello_json".into());
                                        }
                                        file_name.set(name);
                                        content.set(text);
                                        mapping.set(None);
                                        run_preview();
                                    });
                                }
                            />
                        </div>
                        {move || error.get().map(|e| view! { <p class="pl-collab-warning" role="alert">{e}</p> })}
                        <Show when=move || previewing.get()>
                            <div class="pl-collab-loading"><Spinner /></div>
                        </Show>
                        {move || preview.get().map(|pv| view! {
                            <PreviewPanel preview=pv mapping=mapping source=source on_refresh=Callback::new(move |_| run_preview()) />
                            {move || duplicate.get().then(|| view! {
                                <div class="pl-import__duplicate" role="alert">
                                    <p>"This file was already imported into the project. Import it again? Rows imported before are skipped, so only new rows are added."</p>
                                    <Button size=ButtonSize::Sm palette=Palette::Orange on:click=move |_| start(true)>"Import anyway"</Button>
                                </div>
                            })}
                            <div class="pl-import__actions">
                                <Button palette=Palette::Teal loading=starting on:click=move |_| start(false)
                                    disabled=Signal::derive(move || preview.with(|p| p.as_ref().is_none_or(|p| p.report.tasks_created + p.report.subtasks_created == 0)))>
                                    {move || preview.with(|p| p.as_ref().map(|p| format!("Import {} task{}", p.report.tasks_created + p.report.subtasks_created,
                                        if p.report.tasks_created + p.report.subtasks_created == 1 { "" } else { "s" })).unwrap_or_default())}
                                </Button>
                            </div>
                        })}
                    }
                >
                    {move || job.get().map(|j| view! { <JobPanel job=j on_again=Callback::new(move |_| reset()) /> })}
                </Show>
                <h3 class="pl-collab-subtitle">"Recent imports"</h3>
                <Suspense fallback=|| ()>
                    {move || Suspend::new(async move {
                        let jobs = data.await.map(|d| d.import_jobs).unwrap_or_default();
                        if jobs.is_empty() {
                            return view! { <p class="pl-settings__hint">"Nothing imported yet."</p> }.into_any();
                        }
                        view! {
                            <div class="pl-collab-table">
                                {jobs.into_iter().map(|j| {
                                    let name = g.projects.with(&j.project_id, |p| p.map(|p| p.name.clone())).unwrap_or_default();
                                    view! {
                                        <div class="pl-collab-table__row">
                                            <StatusBadge status=j.status.clone() />
                                            <span class="pl-truncate pl-flex-1">{if j.file_name.is_empty() { j.source.clone() } else { j.file_name.clone() }}</span>
                                            <a class="pl-text-link pl-text--sm" href=format!("/projects/{}/list", j.project_id)>{name}</a>
                                            <span class="pl-collab-muted pl-text--sm">{format!("{} tasks, {} skipped", j.report.tasks_created + j.report.subtasks_created, j.report.skipped_existing)}</span>
                                            <span class="pl-collab-muted pl-text--sm">{when(&j.created_at)}</span>
                                        </div>
                                    }
                                }).collect_view()}
                            </div>
                        }
                        .into_any()
                    })}
                </Suspense>
            </div>
        </CollabPage>
    }
}

#[component]
fn StatusBadge(status: String) -> impl IntoView {
    let palette = match status.as_str() {
        "succeeded" => Palette::Green,
        "failed" => Palette::Red,
        _ => Palette::Orange,
    };
    view! { <Badge palette=palette size="sm">{status}</Badge> }
}

#[component]
fn PreviewPanel(
    preview: Preview,
    mapping: RwSignal<Option<Mapping>>,
    source: RwSignal<String>,
    on_refresh: Callback<()>,
) -> impl IntoView {
    let r = preview.report.clone();
    let headers = StoredValue::new(preview.headers.clone());
    let csv = move || source.get() != "trello_json";
    view! {
        <div class="pl-import__preview" data-testid="ImportPreview">
            {preview.already_imported_at.as_ref().map(|at| view! {
                <p class="pl-import__note">{format!("This exact file was imported into the project on {}.", when(at))}</p>
            })}
            <div class="pl-collab-summary">
                <Stat label="Rows" value=r.rows />
                <Stat label="Tasks" value=r.tasks_created />
                <Stat label="Subtasks" value=r.subtasks_created />
                <Stat label="Comments" value=r.comments_created />
                <Stat label="Completed" value=r.completed />
                <Stat label="Assigned" value=r.assigned />
                <Stat label="Already imported" value=r.skipped_existing />
            </div>
            {(!r.sections_created.is_empty()).then(|| view! { <p class="pl-text--sm">{format!("New sections: {}", r.sections_created.join(", "))}</p> })}
            {(!r.tags_created.is_empty()).then(|| view! { <p class="pl-text--sm">{format!("New tags: {}", r.tags_created.join(", "))}</p> })}
            {(!r.unmatched_assignees.is_empty()).then(|| view! {
                <p class="pl-text--sm pl-collab-warning">{format!("Not workspace members (left unassigned): {}", r.unmatched_assignees.join(", "))}</p>
            })}
            {(!r.warnings.is_empty()).then(|| view! {
                <ul class="pl-import__warnings">{r.warnings.iter().take(10).map(|w| view! { <li>{w.clone()}</li> }).collect_view()}</ul>
            })}
            <Show when=csv>
                <details class="pl-import__mapping" open=true>
                    <summary>"Column mapping"</summary>
                    <div class="pl-import__mapping-grid">
                        {TARGETS.iter().map(|(k, label)| {
                            let k = *k;
                            view! {
                                <label class="pl-collab-label" for=format!("pl-map-{k}")>{*label}</label>
                                <select id=format!("pl-map-{k}") class="pl-collab-select"
                                    on:change=move |ev| {
                                        let v = event_target_value(&ev);
                                        mapping.update(|m| m.get_or_insert_with(Mapping::default).set(k, (!v.is_empty()).then_some(v)));
                                    }>
                                    <option value="" selected=move || mapping.with(|m| m.as_ref().and_then(|m| m.get(k)).is_none())>"— not imported —"</option>
                                    {headers.get_value().into_iter().map(|h| {
                                        let h2 = h.clone();
                                        view! { <option value=h.clone() selected=move || mapping.with(|m| m.as_ref().and_then(|m| m.get(k)).as_deref() == Some(h2.as_str()))>{h.clone()}</option> }
                                    }).collect_view()}
                                </select>
                            }
                        }).collect_view()}
                    </div>
                    <Button size=ButtonSize::Xs variant=ButtonVariant::Outline on:click=move |_| on_refresh.run(())>"Update preview"</Button>
                </details>
            </Show>
            <div class="pl-import__sample">
                <div class="pl-import__sample-row pl-import__sample-head">
                    <span>"Task"</span><span>"Section"</span><span>"Assignee"</span><span>"Due"</span><span>"Tags"</span><span>"Extras"</span>
                </div>
                {preview.sample.into_iter().map(|s| view! {
                    <div class="pl-import__sample-row">
                        <span class="pl-truncate" data-completed=s.completed.then_some("")>
                            {(!s.parent.is_empty()).then(|| view! { <Icon icon=IconName::SubdirectoryRight size=IconSize::Xs color="fg.muted" /> })}
                            {s.name.clone()}
                        </span>
                        <span class="pl-truncate">{s.section.clone()}</span>
                        <span class="pl-truncate">{s.assignee.clone()}</span>
                        <span>{s.due_date.as_deref().map(|d| d.get(..10).unwrap_or(d).to_owned()).unwrap_or_default()}</span>
                        <span class="pl-truncate">{s.tags.join(", ")}</span>
                        <span class="pl-collab-muted">{
                            let mut x = Vec::new();
                            if s.subtasks > 0 { x.push(format!("{} subtasks", s.subtasks)); }
                            if s.comments > 0 { x.push(format!("{} comments", s.comments)); }
                            let _ = s.line;
                            x.join(", ")
                        }</span>
                    </div>
                }).collect_view()}
            </div>
        </div>
    }
}

#[component]
fn Stat(label: &'static str, value: i32) -> impl IntoView {
    view! {
        <div class="pl-collab-summary__item">
            <span class="pl-collab-label">{label}</span>
            <span class="pl-import__stat">{value}</span>
        </div>
    }
}

#[component]
fn JobPanel(job: Job, on_again: Callback<()>) -> impl IntoView {
    let pct = if job.total > 0 {
        job.processed * 100 / job.total
    } else {
        0
    };
    let done = matches!(job.status.as_str(), "succeeded" | "failed");
    let r = job.report.clone();
    view! {
        <div class="pl-import__job" data-testid="ImportJob" data-status=job.status.clone()>
            <div class="pl-collab-row">
                <StatusBadge status=job.status.clone() />
                <span>{format!("{} of {} rows", job.processed, job.total)}</span>
            </div>
            <div class="pl-collab-progress">
                <span class="pl-collab-progress__track"><span class="pl-collab-progress__fill" style=format!("width:{pct}%")></span></span>
                <span class="pl-collab-progress__label">{format!("{pct}%")}</span>
            </div>
            {(!job.error.is_empty()).then(|| view! { <p class="pl-collab-warning">{job.error.clone()}</p> })}
            {done.then(|| view! {
                <div class="pl-collab-summary">
                    <Stat label="Tasks" value=r.tasks_created />
                    <Stat label="Subtasks" value=r.subtasks_created />
                    <Stat label="Comments" value=r.comments_created />
                    <Stat label="Assigned" value=r.assigned />
                    <Stat label="Skipped (already imported)" value=r.skipped_existing />
                </div>
                {(!r.sections_created.is_empty()).then(|| view! { <p class="pl-text--sm">{format!("Sections created: {}", r.sections_created.join(", "))}</p> })}
                {(!r.tags_created.is_empty()).then(|| view! { <p class="pl-text--sm">{format!("Tags created: {}", r.tags_created.join(", "))}</p> })}
                {(!r.unmatched_assignees.is_empty()).then(|| view! { <p class="pl-text--sm pl-collab-warning">{format!("Left unassigned (not members): {}", r.unmatched_assignees.join(", "))}</p> })}
                <div class="pl-collab-row">
                    <a class="pl-button pl-button--solid pl-button--teal pl-button--sm" href=format!("/projects/{}/list", job.project_id)>"Open the project"</a>
                    <Button size=ButtonSize::Sm variant=ButtonVariant::Outline on:click=move |_| on_again.run(())>"Import another file"</Button>
                </div>
            })}
        </div>
    }
}
