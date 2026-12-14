//! Advanced search (`/search`, `?saved=<id>` opens a saved search, `?q=` a
//! text search) and the sidebar's "Saved searches". Results reuse the home /
//! inbox task row pieces (check icon, due date, project chips) and open the
//! task drawer at `/search/task/:taskId`; they refresh live when tasks change.

use std::time::Duration;

use leptos::{
    leptos_dom::helpers::{TimeoutHandle, set_timeout_with_handle},
    prelude::*,
    task::spawn_local,
};
use leptos_router::{
    components::Outlet,
    hooks::{use_location, use_navigate, use_query_map},
};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{
    CollabState,
    common::{
        CollabPage, Empty, TaskWithEdges, date_input_to_api, date_input_value, fetch, mutate,
        seed_tasks, start_of_day_api,
    },
    graphql as q,
    model::{SavedSearch, SavedSearchEvent, TaskSearch},
};
use crate::{
    components::{
        layout::use_nav,
        ui::{
            AvatarSize, Button, ButtonSize, ButtonVariant, Dialog, DialogBody, DialogCloseButton,
            DialogFooter, DialogHeader, Icon, IconName, IconSize, Input, Palette, Spinner,
        },
    },
    features::{
        home::tasks::{CheckIcon, DueDateText, ProjectChip, set_task_completed},
        teammate::TeammateAvatar,
    },
    realtime::{request_id, use_subscription},
    state::{
        entities::{EntityState, Tag},
        global::GlobalState,
    },
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SavedChanged {
    saved_search_changed: SavedSearchEvent,
}

/// The sidebar's "Saved searches" list (live across tabs) and the
/// "Advanced search" link.
#[component]
pub fn SavedSearchesNav() -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let cs = expect_context::<CollabState>();
    let nav = use_nav();
    let location = use_location();
    let query = use_query_map();
    Effect::new(move |_| {
        if let Some(ws) = g.workspace_id() {
            spawn_local(async move {
                if let Ok(l) = fetch::<Vec<SavedSearch>>(
                    q::SAVED_SEARCHES,
                    "savedSearches",
                    json!({ "workspaceId": ws }),
                )
                .await
                {
                    cs.saved.set(l);
                }
            });
        }
    });
    use_subscription::<SavedChanged, _, _>(
        q::SAVED_SEARCH_CHANGED,
        move || {
            g.workspace_id()
                .map(|id| json!({ "workspaceId": id, "requestId": request_id() }))
        },
        move |d| {
            let ev = d.saved_search_changed;
            cs.saved.update(|all| match ev.saved_search {
                Some(s) if !ev.deleted => {
                    if let Some(x) = all.iter_mut().find(|x| x.id == s.id) {
                        *x = s;
                    } else {
                        all.push(s);
                        all.sort_by_key(|s| s.name.to_lowercase());
                    }
                }
                _ => all.retain(|x| x.id != ev.id),
            });
        },
    );
    let label = move |name: String| {
        if nav.expanded.get() {
            name
        } else {
            name.chars().take(3).collect()
        }
    };
    let on_search = move || location.pathname.get().starts_with("/search");
    view! {
        <ul data-testid="SavedSearches">
            <For each=move || cs.saved.get() key=|s| (s.id.clone(), s.name.clone()) let:s>
                {
                    let id = StoredValue::new(s.id.clone());
                    let name = s.name.clone();
                    view! {
                        <li class="pl-nav__item">
                            <a
                                href=format!("/search?saved={}", s.id)
                                class="pl-nav__link"
                                data-selected=move || (on_search() && query.with(|q| q.get("saved")) == Some(id.get_value())).then_some("")
                            >
                                <Icon icon=IconName::Search />
                                <span class="pl-nav__label">{move || label(name.clone())}</span>
                            </a>
                        </li>
                    }
                }
            </For>
            <li class="pl-nav__item">
                <a
                    href="/search"
                    class="pl-nav__link"
                    data-selected=move || (on_search() && query.with(|q| q.get("saved")).is_none()).then_some("")
                >
                    <Icon icon=IconName::FilterAlt />
                    <span class="pl-nav__label">{move || label("Advanced search".into())}</span>
                </a>
            </li>
        </ul>
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Section {
    id: String,
    name: String,
    project_id: String,
}

/// Set one optional single-value list filter from a `<select>` value.
fn one(v: String) -> Vec<String> {
    if v.is_empty() { Vec::new() } else { vec![v] }
}

/// `/search`.
#[component]
pub fn SearchPage() -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let e = expect_context::<EntityState>();
    let cs = expect_context::<CollabState>();
    let query = use_query_map();
    let navigate = crate::nav::stored_navigate();
    let filters = RwSignal::new(TaskSearch {
        text: query.with_untracked(|q| q.get("q")),
        completed: Some(false),
        ..Default::default()
    });
    let saved_id = Memo::new(move |_| query.with(|q| q.get("saved")));
    // Open a saved search (once the sidebar has loaded them).
    Effect::new(move |_| {
        if let Some(id) = saved_id.get()
            && let Some(s) = cs.saved.with(|l| l.iter().find(|x| x.id == id).cloned())
        {
            filters.set(s.search());
        }
    });
    let results = RwSignal::new(Vec::<String>::new());
    let loading = RwSignal::new(true);
    let tags = RwSignal::new(Vec::<Tag>::new());
    let sections = RwSignal::new(Vec::<Section>::new());
    Effect::new(move |_| {
        if let Some(ws) = g.workspace_id() {
            spawn_local(async move {
                if let Ok(t) = fetch::<Vec<Tag>>(
                    q::SEARCH_LOOKUPS,
                    "workspaceTags",
                    json!({ "workspaceId": ws }),
                )
                .await
                {
                    tags.set(t);
                }
            });
        }
    });
    // Sections of the selected projects.
    Effect::new(move |_| {
        let projects = filters.with(|f| f.project_ids.clone());
        if projects.is_empty() {
            sections.set(Vec::new());
            return;
        }
        spawn_local(async move {
            #[derive(Deserialize)]
            struct Conn {
                edges: Vec<EdgeS>,
            }
            #[derive(Deserialize)]
            struct EdgeS {
                node: Section,
            }
            if let Ok(c) = fetch::<Conn>(
                q::PROJECT_SECTIONS,
                "projectTaskSections",
                json!({ "where": { "projectIDIn": projects } }),
            )
            .await
            {
                sections.set(c.edges.into_iter().map(|e| e.node).collect());
            }
        });
    });
    // Run the search (debounced) whenever the filters change, and on live task events.
    let timer = StoredValue::new(None::<TimeoutHandle>);
    let seq = StoredValue::new(0u64);
    let run = move || {
        let Some(ws) = untrack(|| g.workspace_id()) else {
            return;
        };
        let f = filters.get_untracked();
        seq.update_value(|s| *s += 1);
        let mine = seq.get_value();
        spawn_local(async move {
            let r = fetch::<Vec<TaskWithEdges>>(
                q::SEARCH_TASKS,
                "searchTasks",
                json!({ "workspaceId": ws, "filter": f, "limit": 200 }),
            )
            .await;
            if seq.get_value() != mine {
                return;
            }
            loading.set(false);
            match r {
                Ok(tasks) => results.set(seed_tasks(e, tasks)),
                Err(err) => {
                    crate::components::ui::use_toasts().error("Search failed", err);
                }
            }
        });
    };
    let schedule = move |ms: u64| {
        if let Some(h) = timer.get_value() {
            h.clear();
        }
        if let Ok(h) = set_timeout_with_handle(run, Duration::from_millis(ms)) {
            timer.set_value(Some(h));
        }
    };
    Effect::new(move |_| {
        filters.track();
        g.workspace_id();
        schedule(250);
    });
    #[derive(Deserialize)]
    struct Any {}
    let ws_vars = move || {
        g.workspace_id()
            .map(|id| json!({ "workspaceId": id, "requestId": request_id() }))
    };
    for doc in [
        q::TASK_UPDATED_IDS,
        q::TASK_DELETED_IDS,
        q::TASK_UNDELETED_IDS,
        q::TASK_ASSIGNED_IDS,
        q::PROJECT_TASK_CREATED_IDS,
    ] {
        use_subscription::<Any, _, _>(doc, ws_vars, move |_| schedule(400));
    }

    let saving = RwSignal::new(false);
    let save_name = RwSignal::new(String::new());
    let save_new = move || {
        let Some(ws) = g.workspace_id() else { return };
        let name = save_name.get_untracked().trim().to_owned();
        if name.is_empty() {
            return;
        }
        let f = serde_json::to_value(filters.get_untracked()).unwrap_or(Value::Null);
        // Optimistic: listed in the sidebar right away.
        let temp = SavedSearch {
            id: format!("tmp-{}", request_id()),
            workspace_id: ws.clone(),
            name: name.clone(),
            filters: f.clone(),
            ..Default::default()
        };
        let temp_id = temp.id.clone();
        cs.saved.update(|l| l.push(temp));
        saving.set(false);
        spawn_local(async move {
            let r = mutate::<SavedSearch>(
                q::CREATE_SAVED_SEARCH,
                "createSavedSearch",
                json!({ "input": { "workspaceId": ws, "name": name, "filters": f, "requestId": request_id() } }),
                "Couldn't save the search",
            )
            .await;
            match r {
                Some(s) => {
                    let id = s.id.clone();
                    cs.saved.update(|l| {
                        if let Some(x) = l.iter_mut().find(|x| x.id == temp_id) {
                            *x = s;
                        }
                        l.sort_by_key(|s| s.name.to_lowercase());
                    });
                    navigate.with_value(|n| n(&format!("/search?saved={id}"), Default::default()));
                }
                None => cs.saved.update(|l| l.retain(|x| x.id != temp_id)),
            }
        });
    };
    let update_saved = move || {
        let Some(id) = saved_id.get_untracked() else {
            return;
        };
        let f = serde_json::to_value(filters.get_untracked()).unwrap_or(Value::Null);
        let before = cs.saved.get_untracked();
        cs.saved.update(|l| {
            if let Some(x) = l.iter_mut().find(|x| x.id == id) {
                x.filters = f.clone();
            }
        });
        spawn_local(async move {
            let r = mutate::<SavedSearch>(
                q::UPDATE_SAVED_SEARCH,
                "updateSavedSearch",
                json!({ "input": { "id": id, "filters": f, "requestId": request_id() } }),
                "Couldn't update the saved search",
            )
            .await;
            if r.is_none() {
                cs.saved.set(before);
            } else {
                crate::components::ui::use_toasts().success("", "Saved search updated.");
            }
        });
    };
    let delete_saved = move || {
        let Some(id) = saved_id.get_untracked() else {
            return;
        };
        let before = cs.saved.get_untracked();
        cs.saved.update(|l| l.retain(|x| x.id != id));
        navigate.with_value(|n| n("/search", Default::default()));
        spawn_local(async move {
            let r = mutate::<Value>(
                q::DELETE_SAVED_SEARCH,
                "deleteSavedSearch",
                json!({ "input": { "id": id, "requestId": request_id() } }),
                "Couldn't delete the saved search",
            )
            .await;
            if r.is_none() {
                cs.saved.set(before);
            }
        });
    };
    let saved_name = move || {
        saved_id.get().and_then(|id| {
            cs.saved
                .with(|l| l.iter().find(|x| x.id == id).map(|x| x.name.clone()))
        })
    };
    let title = Signal::derive(move || saved_name().unwrap_or_else(|| "Advanced search".into()));
    view! {
        <leptos_meta::Title text=move || format!("{} | Planio", title.get()) />
        <CollabPage
            title=title
            icon=IconName::Search
            testid="Search"
            actions=move || {
                view! {
                    {move || {
                        if saved_id.get().is_some() {
                            view! {
                                <Button size=ButtonSize::Sm variant=ButtonVariant::Outline on:click=move |_| update_saved()>"Update saved search"</Button>
                                <Button size=ButtonSize::Sm variant=ButtonVariant::Ghost palette=Palette::Red on:click=move |_| delete_saved()>"Delete"</Button>
                            }
                                .into_any()
                        } else {
                            view! {
                                <Button size=ButtonSize::Sm palette=Palette::Teal on:click=move |_| { save_name.set(String::new()); saving.set(true); }>
                                    <Icon icon=IconName::Save size=IconSize::Xs />
                                    "Save search"
                                </Button>
                            }
                                .into_any()
                        }
                    }}
                }
            }
        >
            <div class="pl-collab-search">
                <Filters filters=filters tags=tags sections=sections />
                <div class="pl-collab-search__results" data-testid="SearchResults">
                    <div class="pl-collab-search__count">
                        {move || {
                            let n = results.with(Vec::len);
                            if loading.get() { "Searching…".to_owned() } else if n == 1 { "1 task".into() } else { format!("{n} tasks") }
                        }}
                    </div>
                    {move || {
                        if loading.get() && results.with(Vec::is_empty) {
                            view! { <div class="pl-collab-loading"><Spinner /></div> }.into_any()
                        } else if results.with(Vec::is_empty) {
                            view! { <Empty icon=IconName::Search text="No tasks match these filters." /> }.into_any()
                        } else {
                            view! {
                                <div class="pl-collab-results" role="list">
                                    <For each=move || results.get() key=|id| id.clone() let:id>
                                        <ResultRow task_id=id />
                                    </For>
                                </div>
                            }
                                .into_any()
                        }
                    }}
                </div>
            </div>
        </CollabPage>
        <Dialog open=saving size="sm">
            <DialogHeader>"Save search"</DialogHeader>
            <DialogCloseButton />
            <DialogBody>
                <form on:submit=move |ev| { ev.prevent_default(); save_new(); }>
                    <label class="pl-collab-label" for="saved-name">"Name"</label>
                    <Input id="saved-name" value=save_name placeholder="e.g. My overdue tasks" />
                    <p class="pl-text pl-text--xs pl-collab-muted" style="margin-top:var(--spacing-2)">
                        "It appears under Saved searches in the sidebar, for you only."
                    </p>
                </form>
            </DialogBody>
            <DialogFooter>
                <Button variant=ButtonVariant::Ghost on:click=move |_| saving.set(false)>"Cancel"</Button>
                <Button palette=Palette::Teal disabled=Signal::derive(move || save_name.get().trim().is_empty()) on:click=move |_| save_new()>"Save"</Button>
            </DialogFooter>
        </Dialog>
        <Outlet />
    }
}

#[component]
fn Filters(
    filters: RwSignal<TaskSearch>,
    tags: RwSignal<Vec<Tag>>,
    sections: RwSignal<Vec<Section>>,
) -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let people = move || {
        let mut p: Vec<(String, String)> = g
            .teammates
            .all()
            .into_iter()
            .map(|t| (t.id, t.name))
            .collect();
        if let Some(me) = g.me.get()
            && !p.iter().any(|(id, _)| *id == me.id)
        {
            p.insert(0, (me.id, me.name));
        }
        p
    };
    let first = |v: &Vec<String>| v.first().cloned().unwrap_or_default();
    let person_options = move |current: String| {
        people()
            .into_iter()
            .map(|(id, name)| {
                let sel = id == current;
                view! { <option value=id selected=sel>{name}</option> }
            })
            .collect_view()
    };
    view! {
        <form class="pl-collab-filters" aria-label="Search filters" on:submit=|ev| ev.prevent_default()>
            <div class="pl-collab-filter pl-collab-filter--wide">
                <label class="pl-collab-label" for="sf-text">"Contains the words"</label>
                <input
                    id="sf-text"
                    class="pl-input pl-input--sm"
                    type="search"
                    placeholder="Task name or description"
                    prop:value=move || filters.with(|f| f.text.clone().unwrap_or_default())
                    on:input=move |ev| {
                        let v = event_target_value(&ev);
                        filters.update(|f| f.text = (!v.trim().is_empty()).then_some(v));
                    }
                />
            </div>
            <div class="pl-collab-filter">
                <label class="pl-collab-label" for="sf-assignee">"Assignee"</label>
                <select id="sf-assignee" class="pl-collab-select" on:change=move |ev| {
                    let v = event_target_value(&ev);
                    filters.update(|f| {
                        f.unassigned = v == "__none";
                        f.assignee_ids = if v == "__none" { Vec::new() } else { one(v) };
                    });
                }>
                    <option value="" selected=move || filters.with(|f| f.assignee_ids.is_empty() && !f.unassigned)>"Anyone"</option>
                    <option value="__none" selected=move || filters.with(|f| f.unassigned)>"Unassigned"</option>
                    {move || person_options(filters.with(|f| first(&f.assignee_ids)))}
                </select>
            </div>
            <div class="pl-collab-filter">
                <label class="pl-collab-label" for="sf-project">"Project"</label>
                <select id="sf-project" class="pl-collab-select" on:change=move |ev| {
                    let v = event_target_value(&ev);
                    filters.update(|f| {
                        f.project_ids = one(v);
                        f.section_ids.clear();
                    });
                }>
                    <option value="">"Any project"</option>
                    {move || {
                        let cur = filters.with(|f| first(&f.project_ids));
                        g.projects.all().into_iter().map(|p| {
                            let sel = p.id == cur;
                            view! { <option value=p.id.clone() selected=sel>{p.name.clone()}</option> }
                        }).collect_view()
                    }}
                </select>
            </div>
            <div class="pl-collab-filter">
                <label class="pl-collab-label" for="sf-section">"Section"</label>
                <select
                    id="sf-section"
                    class="pl-collab-select"
                    disabled=move || sections.with(Vec::is_empty)
                    on:change=move |ev| filters.update(|f| f.section_ids = one(event_target_value(&ev)))
                >
                    <option value="">{move || if sections.with(Vec::is_empty) { "Pick a project first" } else { "Any section" }}</option>
                    {move || {
                        let cur = filters.with(|f| first(&f.section_ids));
                        sections.get().into_iter().map(|s| {
                            let sel = s.id == cur;
                            let _ = &s.project_id;
                            view! { <option value=s.id.clone() selected=sel>{s.name.clone()}</option> }
                        }).collect_view()
                    }}
                </select>
            </div>
            <div class="pl-collab-filter">
                <label class="pl-collab-label" for="sf-tag">"Tag"</label>
                <select id="sf-tag" class="pl-collab-select" on:change=move |ev| filters.update(|f| f.tag_ids = one(event_target_value(&ev)))>
                    <option value="">"Any tag"</option>
                    {move || {
                        let cur = filters.with(|f| first(&f.tag_ids));
                        tags.get().into_iter().map(|t| {
                            let sel = t.id == cur;
                            view! { <option value=t.id.clone() selected=sel>{t.name.clone()}</option> }
                        }).collect_view()
                    }}
                </select>
            </div>
            <div class="pl-collab-filter">
                <label class="pl-collab-label" for="sf-from">"Due from"</label>
                <input
                    id="sf-from"
                    type="date"
                    class="pl-input pl-input--sm"
                    prop:value=move || filters.with(|f| date_input_value(&f.due_from))
                    on:input=move |ev| {
                        let v = event_target_value(&ev);
                        filters.update(|f| {
                            f.due_from = chrono::NaiveDate::parse_from_str(&v, "%Y-%m-%d").ok().map(start_of_day_api)
                        });
                    }
                />
            </div>
            <div class="pl-collab-filter">
                <label class="pl-collab-label" for="sf-to">"Due to"</label>
                <input
                    id="sf-to"
                    type="date"
                    class="pl-input pl-input--sm"
                    prop:value=move || filters.with(|f| date_input_value(&f.due_to))
                    on:input=move |ev| {
                        let v = event_target_value(&ev);
                        filters.update(|f| f.due_to = date_input_to_api(&v));
                    }
                />
            </div>
            <div class="pl-collab-filter">
                <label class="pl-collab-label" for="sf-completed">"Completion"</label>
                <select id="sf-completed" class="pl-collab-select" on:change=move |ev| {
                    let v = event_target_value(&ev);
                    filters.update(|f| f.completed = match v.as_str() { "done" => Some(true), "open" => Some(false), _ => None });
                }>
                    <option value="open" selected=move || filters.with(|f| f.completed == Some(false))>"Incomplete"</option>
                    <option value="done" selected=move || filters.with(|f| f.completed == Some(true))>"Completed"</option>
                    <option value="any" selected=move || filters.with(|f| f.completed.is_none())>"All tasks"</option>
                </select>
            </div>
            <div class="pl-collab-filter">
                <label class="pl-collab-label" for="sf-creator">"Created by"</label>
                <select id="sf-creator" class="pl-collab-select" on:change=move |ev| filters.update(|f| f.created_by_ids = one(event_target_value(&ev)))>
                    <option value="">"Anyone"</option>
                    {move || person_options(filters.with(|f| first(&f.created_by_ids)))}
                </select>
            </div>
            <div class="pl-collab-filter">
                <label class="pl-collab-label" for="sf-priority">"Priority"</label>
                <select id="sf-priority" class="pl-collab-select" on:change=move |ev| filters.update(|f| f.priorities = one(event_target_value(&ev)))>
                    <option value="">"Any priority"</option>
                    {[("HIGH", "High"), ("MEDIUM", "Medium"), ("LOW", "Low")].into_iter().map(|(v, l)| {
                        view! { <option value=v selected=move || filters.with(|f| f.priorities.first().map(String::as_str) == Some(v))>{l}</option> }
                    }).collect_view()}
                </select>
            </div>
            <div class="pl-collab-filter">
                <label class="pl-collab-label" for="sf-sort">"Sort by"</label>
                <select id="sf-sort" class="pl-collab-select" on:change=move |ev| {
                    let v = event_target_value(&ev);
                    filters.update(|f| f.sort = (!v.is_empty()).then_some(v));
                }>
                    {[("", "Due date"), ("CREATED_AT", "Newest"), ("UPDATED_AT", "Recently updated"), ("NAME", "Name")].into_iter().map(|(v, l)| {
                        view! { <option value=v selected=move || filters.with(|f| f.sort.as_deref().unwrap_or("") == v)>{l}</option> }
                    }).collect_view()}
                </select>
            </div>
            <div class="pl-collab-filter pl-collab-filter--wide">
                <span class="pl-collab-label">"Custom fields"</span>
                <crate::features::fields::filters::SearchFieldFilters
                    value=Signal::derive(move || filters.with(|f| f.field_filters.clone()))
                    on_change=Callback::new(move |v| filters.update(|f| f.field_filters = v))
                />
            </div>
            <div class="pl-collab-filter pl-collab-filter--end">
                <Button size=ButtonSize::Sm variant=ButtonVariant::Ghost on:click=move |_| filters.set(TaskSearch { completed: Some(false), ..Default::default() })>
                    "Clear filters"
                </Button>
            </div>
        </form>
    }
}

/// One result: the shared row pieces (check, name, project chips, assignee, due date).
#[component]
fn ResultRow(task_id: String) -> impl IntoView {
    let e = expect_context::<EntityState>();
    let navigate = use_navigate();
    let location = use_location();
    let id = StoredValue::new(task_id);
    let task = Signal::derive(move || id.with_value(|id| e.tasks.get(id)).unwrap_or_default());
    let projects = move || {
        id.with_value(|id| {
            e.project_tasks
                .all()
                .into_iter()
                .filter(|pt| &pt.task_id == id)
                .map(|pt| pt.project_id)
                .collect::<Vec<_>>()
        })
    };
    let selected = move || {
        id.with_value(|id| {
            location
                .pathname
                .with(|p| p.ends_with(&format!("/task/{id}")))
        })
    };
    view! {
        <div
            class="pl-collab-result"
            role="listitem"
            data-selected=move || selected().then_some("")
            data-completed=move || task.with(|t| t.completed).then_some("")
            data-testid="SearchResult"
            tabindex="0"
            on:click=move |_| id.with_value(|id| navigate(&format!("/search/task/{id}"), Default::default()))
        >
            <CheckIcon
                completed=Signal::derive(move || task.with(|t| t.completed))
                on_toggle=Callback::new(move |_| {
                    let done = task.with_untracked(|t| t.completed);
                    id.with_value(|id| set_task_completed(id, !done));
                })
            />
            <span class="pl-collab-result__name">{move || task.with(|t| t.name.clone())}</span>
            <span class="pl-collab-result__meta">
                <For each=projects key=|p| p.clone() let:p>
                    <ProjectChip project_id=p />
                </For>
                {move || {
                    let a = task.with(|t| t.assignee_id.clone());
                    (!a.is_empty()).then(|| view! { <TeammateAvatar teammate_id=a size=AvatarSize::Xs show_profile=false /> })
                }}
                <DueDateText due_date=Signal::derive(move || task.with(|t| t.due_date.clone())) />
            </span>
        </div>
    }
}
