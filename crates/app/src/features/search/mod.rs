//! Header search (a search menu on the header's search input):
//! searches teammates, the workspace, projects and tasks with `mentions(where:)`,
//! debounced; ArrowUp/ArrowDown move the selection, Enter opens it, Escape closes.

use std::time::Duration;

use leptos::{
    html,
    leptos_dom::helpers::{TimeoutHandle, set_timeout_with_handle},
    prelude::*,
    task::spawn_local,
};
use serde::Deserialize;
use serde_json::json;
use wasm_bindgen::JsCast;

use crate::{
    api::gql,
    components::ui::{Avatar, AvatarSize, Icon, IconName, IconSize, Spinner, SpinnerSize, token},
    features::project::graphql::PROJECT_TASK_BY_ID,
    state::global::GlobalState,
};

/// The `Mention` query.
pub const MENTION: &str = "query Mention($where: MentionWhereInput!) {
  mentions(where: $where) {
    id
    type
    text
    title
    subtitle
    href
    completed
    image
    projectId
  }
}
";

/// `Mention.type` codes.
const TEAMMATE: i32 = 1;
const TASK: i32 = 2;
const PROJECT: i32 = 3;
const WORKSPACE: i32 = 4;

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Mention {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: i32,
    pub text: String,
    pub title: String,
    pub subtitle: String,
    pub completed: bool,
    pub image: String,
    pub project_id: String,
}

#[derive(Deserialize)]
struct MentionData {
    mentions: Vec<Mention>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProjectTaskRef {
    task_id: String,
    project_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProjectTaskData {
    project_task: Option<ProjectTaskRef>,
}

/// The search box in the main header.
#[component]
pub fn SearchMenu() -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let query = RwSignal::new(String::new());
    let results = RwSignal::new(Vec::<Mention>::new());
    let loading = RwSignal::new(false);
    let open = RwSignal::new(false);
    let selected = RwSignal::new(0usize);
    let searched = RwSignal::new(String::new());
    let timer = StoredValue::new(None::<TimeoutHandle>);
    let seq = StoredValue::new(0u64);
    let input_ref = NodeRef::<html::Input>::new();
    let list_ref = NodeRef::<html::Div>::new();

    let run = move |q: String| {
        let Some(workspace_id) = leptos::prelude::untrack(|| g.workspace_id()) else {
            return;
        };
        seq.update_value(|s| *s += 1);
        let mine = seq.get_value();
        spawn_local(async move {
            let r = gql::<MentionData>(
                MENTION,
                json!({ "where": { "workspaceId": workspace_id, "query": q, "limit": 20 } }),
            )
            .await;
            if seq.get_value() != mine {
                return;
            }
            loading.set(false);
            searched.set(q);
            selected.set(0);
            match r {
                Ok(d) => results.set(d.mentions),
                Err(e) => {
                    leptos::logging::warn!("search failed: {e}");
                    results.set(Vec::new());
                }
            }
        });
    };
    let on_input = move |v: String| {
        query.set(v.clone());
        open.set(true);
        if let Some(h) = timer.get_value() {
            h.clear();
        }
        if v.trim().is_empty() {
            loading.set(false);
            results.set(Vec::new());
            return;
        }
        loading.set(true);
        if let Ok(h) =
            set_timeout_with_handle(move || run(v.trim().to_owned()), Duration::from_millis(300))
        {
            timer.set_value(Some(h));
        }
    };
    let close = move || {
        open.set(false);
        if let Some(el) = input_ref.get_untracked() {
            let _ = el.blur();
        }
    };
    let navigate = crate::nav::stored_navigate();
    let choose = move |m: Mention| {
        close();
        query.set(String::new());
        results.set(Vec::new());
        let go = move |path: String| navigate.with_value(|n| n(&path, Default::default()));
        match m.kind {
            PROJECT => go(format!("/projects/{}/list", m.id)),
            WORKSPACE => go(format!("/workspaces/{}/overview", m.id)),
            TEAMMATE => go(format!(
                "/workspaces/{}/overview",
                leptos::prelude::untrack(|| g.workspace_id()).unwrap_or_default()
            )),
            TASK => {
                // Search results carry the project task id; resolve the task id.
                spawn_local(async move {
                    match gql::<ProjectTaskData>(PROJECT_TASK_BY_ID, json!({ "id": m.id })).await {
                        Ok(ProjectTaskData {
                            project_task: Some(pt),
                        }) => go(format!("/projects/{}/task/{}", pt.project_id, pt.task_id)),
                        _ => go(format!("/projects/{}/list", m.project_id)),
                    }
                });
            }
            _ => {}
        }
    };
    let scroll_into_view = move |i: usize| {
        if let Some(list) = list_ref.get_untracked()
            && let Ok(Some(el)) = list.query_selector(&format!("[data-index=\"{i}\"]"))
        {
            let top = el.unchecked_ref::<web_sys::HtmlElement>().offset_top();
            let h = el.client_height();
            let view_top = list.scroll_top();
            let view_h = list.client_height();
            if top < view_top {
                list.set_scroll_top(top);
            } else if top + h > view_top + view_h {
                list.set_scroll_top(top + h - view_h);
            }
        }
    };
    let on_key = move |ev: leptos::ev::KeyboardEvent| {
        let n = results.with_untracked(Vec::len);
        match ev.key().as_str() {
            "ArrowDown" if n > 0 => {
                ev.prevent_default();
                open.set(true);
                selected.update(|s| *s = (*s + 1) % n);
                scroll_into_view(selected.get_untracked());
            }
            "ArrowUp" if n > 0 => {
                ev.prevent_default();
                selected.update(|s| *s = (*s + n - 1) % n);
                scroll_into_view(selected.get_untracked());
            }
            "Enter" => {
                ev.prevent_default();
                if let Some(m) =
                    results.with_untracked(|r| r.get(selected.get_untracked()).cloned())
                {
                    choose(m);
                }
            }
            "Escape" => {
                ev.prevent_default();
                close();
            }
            _ => {}
        }
    };

    let item_view = move |i: usize, m: Mention| {
        let leading = match m.kind {
            TEAMMATE => {
                view! { <Avatar name=m.title.clone() src=m.image.clone() size=AvatarSize::Xs2 /> }
                    .into_any()
            }
            PROJECT => {
                let id = m.id.clone();
                view! {
                    <span class="pl-search__swatch" style=move || format!("background:{}", token(&g.project_color(&id)))></span>
                }
                .into_any()
            }
            WORKSPACE => view! { <Icon icon=IconName::Group size=IconSize::Sm color="fg.muted" /> }
                .into_any(),
            _ => {
                let icon = if m.completed {
                    IconName::CheckCircleFilled
                } else {
                    IconName::CheckCircle
                };
                let color = if m.completed { "teal.400" } else { "gray.500" };
                view! { <Icon icon=icon size=IconSize::Sm color=color /> }.into_any()
            }
        };
        let kind_label = match m.kind {
            TEAMMATE => m.text.clone(),
            TASK => m.subtitle.clone(),
            PROJECT => "Project".to_owned(),
            WORKSPACE => "Workspace".to_owned(),
            _ => String::new(),
        };
        let mc = m.clone();
        view! {
            <div
                class="pl-search__item"
                role="option"
                data-index=i
                aria-selected=move || (selected.get() == i).to_string()
                data-selected=move || (selected.get() == i).then_some("")
                on:pointermove=move |_| selected.set(i)
                on:mousedown=move |ev| {
                    ev.prevent_default();
                    choose(mc.clone());
                }
            >
                <span class="pl-search__left">{leading}</span>
                <span class="pl-search__right">
                    <span class="pl-search__title" data-completed=m.completed.then_some("")>{m.title.clone()}</span>
                    <span class="pl-search__subtitle">{kind_label}</span>
                </span>
            </div>
        }
    };

    view! {
        <div class="pl-search" data-open=move || open.get().then_some("")>
            <div class="pl-input-group pl-input-group--sm">
                <div class="pl-input-group__start">
                    <Icon icon=IconName::Search size=IconSize::Xs color="gray.300" />
                </div>
                <input
                    node_ref=input_ref
                    class="pl-input pl-input--sm pl-input--round"
                    type="search"
                    placeholder="Search"
                    aria-label="Search"
                    role="combobox"
                    aria-expanded=move || open.get().to_string()
                    aria-autocomplete="list"
                    autocomplete="off"
                    prop:value=move || query.get()
                    on:input=move |ev| on_input(event_target_value(&ev))
                    on:focus=move |_| {
                        if !query.with_untracked(|q| q.trim().is_empty()) {
                            open.set(true);
                        }
                    }
                    on:blur=move |_| open.set(false)
                    on:keydown=on_key
                />
            </div>
            <Show when=move || open.get() && !query.with(|q| q.trim().is_empty())>
                <div class="pl-search__menu" role="listbox" node_ref=list_ref>
                    {move || {
                        if loading.get() {
                            view! {
                                <div class="pl-search__loading">
                                    <Spinner size=SpinnerSize::Sm color="gray.400" />
                                </div>
                            }
                                .into_any()
                        } else if results.with(Vec::is_empty) {
                            view! {
                                <div class="pl-search__empty">
                                    {move || format!("No results for \u{201c}{}\u{201d}", searched.get())}
                                </div>
                            }
                                .into_any()
                        } else {
                            results.get().into_iter().enumerate().map(|(i, m)| item_view(i, m)).collect_view().into_any()
                        }
                    }}
                    // The advanced search page (`features::collab::search`) with this text.
                    <a
                        class="pl-search__advanced"
                        href=move || format!("/search?q={}", crate::auth::urlencode(query.get().trim()))
                        on:mousedown=move |ev| {
                            ev.prevent_default();
                            let q = query.get_untracked();
                            close();
                            query.set(String::new());
                            navigate.with_value(|n| n(&format!("/search?q={}", crate::auth::urlencode(q.trim())), Default::default()));
                        }
                    >
                        <Icon icon=IconName::FilterAlt size=IconSize::Xs color="fg.muted" />
                        "Advanced search"
                    </a>
                </div>
            </Show>
        </div>
    }
}
