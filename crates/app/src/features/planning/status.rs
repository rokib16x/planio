//! Project status updates ("On track", "At risk", "Off track", …) on the
//! Overview: the latest one, a composer and the history.

use leptos::{prelude::*, task::spawn_local};
use serde_json::{Value, json};

use super::{
    api::{STATUSES, StatusUpdate, mutate, query, status_label},
    graphql as q,
    live::use_project_changed,
};
use crate::{
    api::handle_error,
    components::ui::{
        AvatarSize, Button, ButtonSize, ButtonVariant, Heading, HeadingSize, Icon, IconButton,
        IconName, IconSize, Input, Palette, Textarea,
        dates::{format_created_at, tz_offset},
        use_toasts,
    },
    features::teammate::TeammateAvatar,
    realtime::request_id_value,
    state::global::GlobalState,
};

/// A colored status chip.
#[component]
pub fn StatusChip(#[prop(into)] status: String) -> impl IntoView {
    let (label, modifier) = status_label(&status);
    view! {
        <span class=format!("pl-status pl-status--{modifier}")>
            <span class="pl-status__dot" aria-hidden="true"></span>
            {label}
        </span>
    }
}

#[component]
pub fn ProjectStatusSection(#[prop(into)] project_id: Signal<String>) -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let toasts = use_toasts();
    let updates = RwSignal::new(Vec::<StatusUpdate>::new());
    let version = RwSignal::new(0u32);
    let composing = RwSignal::new(false);
    let status = RwSignal::new("ON_TRACK".to_owned());
    let title = RwSignal::new(String::new());
    let note = RwSignal::new(String::new());
    let saving = RwSignal::new(false);
    let show_all = RwSignal::new(false);
    Effect::new(move |_| {
        let id = project_id.get();
        version.track();
        if id.is_empty() {
            return;
        }
        spawn_local(async move {
            if let Ok(rows) = query::<Vec<StatusUpdate>>(
                q::PROJECT_STATUS_UPDATES,
                "projectStatusUpdates",
                json!({ "projectId": id }),
            )
            .await
                && project_id.get_untracked() == id
            {
                updates.try_set(rows);
            }
        });
    });
    use_project_changed(project_id, move || {
        version.try_update(|v| *v += 1);
    });
    let read_only = Signal::derive(move || g.is_archived(&project_id.get()));
    let open_composer = move || {
        status.set(
            updates
                .with_untracked(|u| u.first().map(|s| s.status.clone()))
                .unwrap_or_else(|| "ON_TRACK".into()),
        );
        title.set(String::new());
        note.set(String::new());
        composing.set(true);
    };
    let post = move || {
        if saving.get_untracked() {
            return;
        }
        let me = untrack(|| g.me_id()).unwrap_or_default();
        let pid = project_id.get_untracked();
        let temp = StatusUpdate {
            id: format!("temp-{}", crate::features::task::dates::now_rfc3339()),
            project_id: pid.clone(),
            author_id: me,
            status: status.get_untracked(),
            title: title.get_untracked().trim().to_owned(),
            note: note.get_untracked().trim().to_owned(),
            created_at: crate::features::task::dates::now_rfc3339(),
        };
        let temp_id = temp.id.clone();
        let input = json!({
            "projectId": pid, "status": temp.status, "title": temp.title, "note": temp.note,
            "requestId": request_id_value().get_value(),
        });
        updates.update(|u| u.insert(0, temp));
        composing.set(false);
        saving.set(true);
        spawn_local(async move {
            match mutate::<StatusUpdate>(
                q::CREATE_PROJECT_STATUS_UPDATE,
                "createProjectStatusUpdate",
                input,
            )
            .await
            {
                Ok(row) => updates.update(|u| {
                    if let Some(x) = u.iter_mut().find(|x| x.id == temp_id) {
                        *x = row;
                    }
                }),
                Err(e) => {
                    updates.update(|u| u.retain(|x| x.id != temp_id));
                    let e = handle_error(e);
                    toasts.error("Couldn't post the status update", e.to_string());
                }
            }
            saving.set(false);
        });
    };
    let remove = move |id: String| {
        let prev = updates.get_untracked();
        updates.update(|u| u.retain(|x| x.id != id));
        let input = json!({ "id": id, "requestId": request_id_value().get_value() });
        spawn_local(async move {
            if let Err(e) = mutate::<Value>(
                q::DELETE_PROJECT_STATUS_UPDATE,
                "deleteProjectStatusUpdate",
                input,
            )
            .await
            {
                updates.set(prev);
                let e = handle_error(e);
                toasts.error("Couldn't delete the status update", e.to_string());
            }
        });
    };
    let me = move || g.me_id().unwrap_or_default();
    let item = move |s: StatusUpdate, latest: bool| {
        let id = s.id.clone();
        let mine = s.author_id == me();
        let author = g.person(&s.author_id).map(|p| p.name).unwrap_or_default();
        view! {
            <article class="pl-status-update" data-latest=latest.then_some("")>
                <div class="pl-status-update__head">
                    <StatusChip status=s.status.clone() />
                    <span class="pl-text pl-text--sm pl-text--medium pl-truncate">{s.title.clone()}</span>
                    <Show when=move || mine && !read_only.get()>
                        {
                            let id = id.clone();
                            view! {
                                <IconButton label="Delete status update" variant=ButtonVariant::Ghost size=ButtonSize::Xs class="pl-ml-auto" on:click=move |_| remove(id.clone())>
                                    <Icon icon=IconName::TrashAlt size=IconSize::Xs color="fg.muted" />
                                </IconButton>
                            }
                        }
                    </Show>
                </div>
                <Show when={
                    let empty = s.note.is_empty();
                    move || !empty
                }>
                    <p class="pl-status-update__note">{s.note.clone()}</p>
                </Show>
                <div class="pl-status-update__meta">
                    <TeammateAvatar teammate_id=s.author_id.clone() size=AvatarSize::Xs2 />
                    <span class="pl-text pl-text--xs pl-plan-muted">
                        {format!("{author} · {}", format_created_at(&s.created_at, tz_offset()))}
                    </span>
                </div>
            </article>
        }
    };
    view! {
        <section class="pl-flex-col pl-status-section" aria-labelledby="pl-status-heading" data-testid="ProjectStatus">
            <div class="pl-flex pl-items-center" style="gap:var(--spacing-2)">
                <Heading level=2 size=HeadingSize::Md>
                    <span id="pl-status-heading">"Project status"</span>
                </Heading>
                <Show when=move || !read_only.get() && !composing.get()>
                    <Button variant=ButtonVariant::Outline size=ButtonSize::Xs class="pl-ml-auto" on:click=move |_| open_composer()>
                        <Icon icon=IconName::Plus size=IconSize::Xs />
                        "Post update"
                    </Button>
                </Show>
            </div>
            <Show when=move || composing.get()>
                <form class="pl-status-composer" on:submit=move |ev| {
                    ev.prevent_default();
                    post();
                }>
                    <div class="pl-status-composer__choices" role="radiogroup" aria-label="Status">
                        {STATUSES
                            .into_iter()
                            .map(|s| {
                                let (label, modifier) = status_label(s);
                                view! {
                                    <button
                                        type="button"
                                        role="radio"
                                        class=format!("pl-status pl-status--{modifier} pl-status--choice")
                                        aria-checked=move || (status.get() == s).to_string()
                                        on:click=move |_| status.set(s.to_owned())
                                    >
                                        <span class="pl-status__dot" aria-hidden="true"></span>
                                        {label}
                                    </button>
                                }
                            })
                            .collect_view()}
                    </div>
                    <Input value=title placeholder="Summary (optional)" attr:maxlength="255" attr:aria-label="Summary" />
                    <Textarea value=note rows=3 placeholder="What's the progress, and what's in the way?" />
                    <div class="pl-flex" style="gap:var(--spacing-2);justify-content:flex-end">
                        <Button variant=ButtonVariant::Outline size=ButtonSize::Xs on:click=move |_| composing.set(false)>"Cancel"</Button>
                        <Button palette=Palette::Teal size=ButtonSize::Xs r#type="submit" loading=saving>"Post"</Button>
                    </div>
                </form>
            </Show>
            {move || {
                let list = updates.get();
                match list.split_first() {
                    None => {
                        view! {
                            <p class="pl-text pl-text--sm pl-plan-muted">
                                "No status yet. Post an update to tell the team how the project is going."
                            </p>
                        }
                            .into_any()
                    }
                    Some((latest, rest)) => {
                        let rest = rest.to_vec();
                        let n = rest.len();
                        view! {
                            {item(latest.clone(), true)}
                            <Show when=move || { n > 0 }>
                                <button type="button" class="pl-text-link pl-text--xs" on:click=move |_| show_all.update(|v| *v = !*v)>
                                    {move || if show_all.get() { "Hide earlier updates".to_owned() } else { format!("Show {n} earlier update{}", if n == 1 { "" } else { "s" }) }}
                                </button>
                            </Show>
                            <Show when=move || show_all.get()>
                                {rest.clone().into_iter().map(|s| item(s, false)).collect_view()}
                            </Show>
                        }
                            .into_any()
                    }
                }
            }}
        </section>
    }
}
