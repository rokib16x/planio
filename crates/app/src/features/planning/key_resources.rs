//! "Key resources" of the Overview: the project brief and links.

use leptos::{prelude::*, task::spawn_local};
use serde_json::{Value, json};

use super::{
    api::{KeyResources, ProjectLink, mutate, query},
    graphql as q,
    live::use_project_changed,
};
use crate::{
    api::handle_error,
    components::ui::{
        Button, ButtonSize, ButtonVariant, Heading, HeadingSize, Icon, IconButton, IconName,
        IconSize, Input, Palette, Textarea, use_toasts,
    },
    realtime::request_id_value,
    state::global::GlobalState,
};

/// Only web and mail links (no `javascript:`), like the server.
pub fn valid_link(url: &str) -> bool {
    let u = url.trim().to_ascii_lowercase();
    (u.starts_with("https://") || u.starts_with("http://") || u.starts_with("mailto:"))
        && !u.contains(char::is_whitespace)
}

#[component]
pub fn KeyResourcesSection(#[prop(into)] project_id: Signal<String>) -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let toasts = use_toasts();
    let data = RwSignal::new(KeyResources::default());
    let version = RwSignal::new(0u32);
    let editing_brief = RwSignal::new(false);
    let brief_draft = RwSignal::new(String::new());
    let adding_link = RwSignal::new(false);
    let link_title = RwSignal::new(String::new());
    let link_url = RwSignal::new(String::new());
    let link_error = RwSignal::new(None::<String>);
    Effect::new(move |_| {
        let id = project_id.get();
        version.track();
        if id.is_empty() {
            return;
        }
        spawn_local(async move {
            if let Ok(d) = query::<KeyResources>(
                q::PROJECT_KEY_RESOURCES,
                "projectKeyResources",
                json!({ "projectId": id }),
            )
            .await
                && project_id.get_untracked() == id
            {
                data.try_set(d);
            }
        });
    });
    use_project_changed(project_id, move || {
        if !editing_brief.get_untracked() {
            version.try_update(|v| *v += 1);
        }
    });
    let read_only = Signal::derive(move || g.is_archived(&project_id.get()));
    let rid = move || request_id_value().get_value();

    let save_brief = move || {
        let body = brief_draft.get_untracked().trim().to_owned();
        let prev = data.get_untracked();
        data.update(|d| d.brief = body.clone());
        editing_brief.set(false);
        let input =
            json!({ "projectId": project_id.get_untracked(), "brief": body, "requestId": rid() });
        spawn_local(async move {
            if let Err(e) = mutate::<Value>(q::SET_PROJECT_BRIEF, "setProjectBrief", input).await {
                data.set(prev);
                let e = handle_error(e);
                toasts.error("Couldn't save the brief", e.to_string());
            }
        });
    };
    let add_link = move || {
        let url = link_url.get_untracked().trim().to_owned();
        if !valid_link(&url) {
            link_error.set(Some("Links start with https://, http:// or mailto:".into()));
            return;
        }
        link_error.set(None);
        let title = link_title.get_untracked().trim().to_owned();
        let temp_id = format!("temp-{url}");
        data.update(|d| {
            d.links.push(ProjectLink {
                id: temp_id.clone(),
                title: if title.is_empty() {
                    url.clone()
                } else {
                    title.clone()
                },
                url: url.clone(),
                ..Default::default()
            })
        });
        adding_link.set(false);
        link_title.set(String::new());
        link_url.set(String::new());
        let input = json!({ "projectId": project_id.get_untracked(), "title": title, "url": url, "requestId": rid() });
        spawn_local(async move {
            match mutate::<ProjectLink>(q::CREATE_PROJECT_LINK, "createProjectLink", input).await {
                Ok(row) => data.update(|d| {
                    if let Some(x) = d.links.iter_mut().find(|x| x.id == temp_id) {
                        *x = row;
                    }
                }),
                Err(e) => {
                    data.update(|d| d.links.retain(|x| x.id != temp_id));
                    let e = handle_error(e);
                    toasts.error("Couldn't add the link", e.to_string());
                }
            }
        });
    };
    let remove_link = move |id: String| {
        let prev = data.get_untracked();
        data.update(|d| d.links.retain(|x| x.id != id));
        let input = json!({ "id": id, "requestId": rid() });
        spawn_local(async move {
            if let Err(e) =
                mutate::<Value>(q::DELETE_PROJECT_LINK, "deleteProjectLink", input).await
            {
                data.set(prev);
                let e = handle_error(e);
                toasts.error("Couldn't remove the link", e.to_string());
            }
        });
    };

    view! {
        <div class="pl-flex-col" style="margin-top:var(--spacing-8)" data-testid="KeyResources">
            <Heading level=2 size=HeadingSize::Md>
                "Key resources"
            </Heading>
            <div class="pl-key-resources pl-key-resources--planning">
                {move || {
                    let empty = data.with(|d| d.brief.is_empty() && d.links.is_empty());
                    (empty && !editing_brief.get() && !adding_link.get())
                        .then(|| {
                            view! {
                                <img src="/images/key_resources_2.svg" alt="" width="120" height="120" class="pl-key-resources__art" />
                                <p class="pl-text pl-text--sm pl-text--medium">
                                    "Align your team around a shared vision with a project brief and supporting resources."
                                </p>
                            }
                        })
                }}
                <Show when=move || editing_brief.get()>
                    <form class="pl-plan-form" on:submit=move |ev| {
                        ev.prevent_default();
                        save_brief();
                    }>
                        <label class="pl-field__label" for="pl-brief-text">"Project brief"</label>
                        <Textarea attr:id="pl-brief-text" value=brief_draft rows=6 placeholder="Goals, scope, who's involved, how you'll know it's done…" class="pl-brief-input" />
                        <div class="pl-flex" style="gap:var(--spacing-2);justify-content:flex-end">
                            <Button variant=ButtonVariant::Outline size=ButtonSize::Xs on:click=move |_| editing_brief.set(false)>"Cancel"</Button>
                            <Button palette=Palette::Teal size=ButtonSize::Xs r#type="submit">"Save brief"</Button>
                        </div>
                    </form>
                </Show>
                <Show when=move || !editing_brief.get() && data.with(|d| !d.brief.is_empty())>
                    <article class="pl-brief">
                        <div class="pl-flex pl-items-center">
                            <h3 class="pl-heading pl-heading--sm">"Project brief"</h3>
                            <Show when=move || !read_only.get()>
                                <IconButton
                                    label="Edit the brief"
                                    variant=ButtonVariant::Ghost
                                    size=ButtonSize::Xs
                                    class="pl-ml-auto"
                                    on:click=move |_| {
                                        brief_draft.set(data.with_untracked(|d| d.brief.clone()));
                                        editing_brief.set(true);
                                    }
                                >
                                    <Icon icon=IconName::Pencil size=IconSize::Xs color="fg.muted" />
                                </IconButton>
                            </Show>
                        </div>
                        <p class="pl-brief__body">{move || data.with(|d| d.brief.clone())}</p>
                    </article>
                </Show>
                <Show when=move || data.with(|d| !d.links.is_empty())>
                    <ul class="pl-plan-links" aria-label="Links">
                        <For each=move || data.get().links key=|l| l.id.clone() let:l>
                            {
                                let id = l.id.clone();
                                view! {
                                    <li class="pl-plan-links__item">
                                        <Icon icon=IconName::Link size=IconSize::Sm color="fg.muted" />
                                        <a class="pl-text-link pl-truncate" href=l.url.clone() target="_blank" rel="noopener noreferrer">{l.title.clone()}</a>
                                        <Show when=move || !read_only.get()>
                                            {
                                                let id = id.clone();
                                                view! {
                                                    <IconButton label="Remove link" variant=ButtonVariant::Ghost size=ButtonSize::Xs on:click=move |_| remove_link(id.clone())>
                                                        <Icon icon=IconName::X size=IconSize::Xs />
                                                    </IconButton>
                                                }
                                            }
                                        </Show>
                                    </li>
                                }
                            }
                        </For>
                    </ul>
                </Show>
                <Show when=move || adding_link.get()>
                    <form class="pl-plan-form pl-plan-form__row" on:submit=move |ev| {
                        ev.prevent_default();
                        add_link();
                    }>
                        <Input value=link_url placeholder="https://…" attr:aria-label="Link URL" />
                        <Input value=link_title placeholder="Title (optional)" attr:aria-label="Link title" />
                        <Button palette=Palette::Teal size=ButtonSize::Xs r#type="submit">"Add"</Button>
                        <Button variant=ButtonVariant::Outline size=ButtonSize::Xs on:click=move |_| adding_link.set(false)>"Cancel"</Button>
                    </form>
                    {move || link_error.get().map(|e| view! { <p class="pl-field__error" role="alert">{e}</p> })}
                </Show>
                <Show when=move || !read_only.get() && !editing_brief.get() && !adding_link.get()>
                    <div class="pl-flex" style="gap:var(--spacing-2)">
                        <Show when=move || data.with(|d| d.brief.is_empty())>
                            <Button palette=Palette::Teal size=ButtonSize::Sm on:click=move |_| {
                                brief_draft.set(String::new());
                                editing_brief.set(true);
                            }>
                                "Create project brief"
                            </Button>
                        </Show>
                        <Button variant=ButtonVariant::Outline size=ButtonSize::Sm on:click=move |_| adding_link.set(true)>
                            "Add links"
                        </Button>
                    </div>
                </Show>
            </div>
        </div>
    }
}
