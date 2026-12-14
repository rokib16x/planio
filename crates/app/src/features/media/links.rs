//! Link attachments in the UI: loading, "Attach a link" (with a server-side
//! preview), cloud pickers, link cards with their menu (open, copy, cover,
//! delete with Undo).

use leptos::{html, prelude::*};
use serde::Deserialize;
use serde_json::json;

use super::store::{AttachmentProvider, MediaState, TASK_LINK_FIELDS, TaskLink, thumb, use_media};
use crate::{
    components::ui::{
        Button, ButtonSize, ButtonVariant, Dialog, DialogBody, DialogCloseButton, DialogFooter,
        DialogHeader, DialogTitle, Icon, IconButton, IconName, IconSize, Menu, MenuItem,
        MenuTrigger, Palette, Placement, Spinner, use_toasts,
    },
    realtime::request_id,
    state::global::GlobalState,
};

fn task_links_query() -> String {
    format!(
        "query TaskLinks($taskId: ID!) {{ taskLinks(taskId: $taskId) {{ {TASK_LINK_FIELDS} }} }}"
    )
}
fn workspace_links_query() -> String {
    format!(
        "query WorkspaceTaskLinks($workspaceId: ID!, $projectId: ID, $teammateId: ID) {{ workspaceTaskLinks(workspaceId: $workspaceId, projectId: $projectId, teammateId: $teammateId) {{ {TASK_LINK_FIELDS} }} }}"
    )
}
fn create_link_mutation() -> String {
    format!(
        "mutation CreateTaskLink($input: CreateTaskLinkInput!) {{ createTaskLink(input: $input) {{ {TASK_LINK_FIELDS} }} }}"
    )
}
fn delete_link_mutation() -> String {
    format!(
        "mutation DeleteTaskLink($input: DeleteTaskLinkInput!) {{ deleteTaskLink(input: $input) {{ {TASK_LINK_FIELDS} }} }}"
    )
}
fn undelete_link_mutation() -> String {
    format!(
        "mutation UndeleteTaskLink($input: DeleteTaskLinkInput!) {{ undeleteTaskLink(input: $input) {{ {TASK_LINK_FIELDS} }} }}"
    )
}
const LINK_PREVIEW: &str = "query LinkPreview($url: String!, $workspaceId: ID!) { linkPreview(url: $url, workspaceId: $workspaceId) { url title description siteName } }";

#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Preview {
    pub url: String,
    pub title: String,
    pub description: String,
    pub site_name: String,
}

/// Load a task's links into the store.
#[allow(unused_variables)]
pub fn load_task_links(task_id: String) {
    #[cfg(feature = "hydrate")]
    if let Some(m) = use_media() {
        leptos::task::spawn_local(async move {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct D {
                task_links: Vec<TaskLink>,
            }
            if let Ok(d) =
                crate::api::gql::<D>(&task_links_query(), json!({ "taskId": task_id })).await
            {
                m.links.upsert_many(d.task_links);
            }
        });
    }
}

/// Load the links of a project's tasks or of a teammate's My Tasks; `on_ids`
/// gets their ids (newest first).
#[allow(unused_variables)]
pub fn load_workspace_links(
    project_id: Option<String>,
    teammate_id: Option<String>,
    on_ids: impl FnOnce(Vec<String>) + 'static,
) {
    #[cfg(feature = "hydrate")]
    {
        let (Some(m), Some(g)) = (use_media(), use_context::<GlobalState>()) else {
            return;
        };
        let Some(ws) = untrack(|| g.workspace_id()) else {
            return;
        };
        leptos::task::spawn_local(async move {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct D {
                workspace_task_links: Vec<TaskLink>,
            }
            if let Ok(d) = crate::api::gql::<D>(
                &workspace_links_query(),
                json!({ "workspaceId": ws, "projectId": project_id, "teammateId": teammate_id }),
            )
            .await
            {
                let ids = d
                    .workspace_task_links
                    .iter()
                    .map(|l| l.id.clone())
                    .collect();
                m.links.upsert_many(d.workspace_task_links);
                on_ids(ids);
            }
        });
    }
}

/// `createTaskLink`; the new link goes into the store.
#[allow(unused_variables, clippy::too_many_arguments)]
pub fn create_link(
    task_id: String,
    url: String,
    title: Option<String>,
    provider: &'static str,
    thumbnail_url: Option<String>,
    on_done: impl FnOnce(Result<TaskLink, String>) + 'static,
) {
    #[cfg(feature = "hydrate")]
    {
        let m = use_media();
        let ws = use_context::<GlobalState>()
            .and_then(|g| untrack(|| g.workspace_id()))
            .unwrap_or_default();
        let rid = request_id();
        leptos::task::spawn_local(async move {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct D {
                create_task_link: TaskLink,
            }
            let res = crate::api::gql::<D>(
                &create_link_mutation(),
                json!({ "input": {
                    "taskId": task_id, "workspaceId": ws, "url": url, "title": title,
                    "provider": provider, "thumbnailUrl": thumbnail_url, "requestId": rid,
                } }),
            )
            .await;
            match res {
                Ok(d) => {
                    if let Some(m) = m {
                        m.links.upsert(d.create_task_link.clone());
                    }
                    on_done(Ok(d.create_task_link));
                }
                Err(e) => on_done(Err(crate::api::handle_error(e).to_string())),
            }
        });
    }
}

/// `deleteTaskLink` with "… removed" + Undo.
#[allow(unused_variables)]
pub fn delete_link(link: TaskLink) {
    #[cfg(feature = "hydrate")]
    {
        let Some(m) = use_media() else { return };
        let toasts = use_toasts();
        let rid = request_id();
        m.links.remove(&link.id);
        leptos::task::spawn_local(async move {
            let input = json!({ "input": { "id": link.id, "workspaceId": link.workspace_id, "requestId": rid } });
            match crate::api::gql::<serde_json::Value>(&delete_link_mutation(), input.clone()).await
            {
                Ok(_) => {
                    let restore = link.clone();
                    toasts.undo(
                        format!("{} is removed from this task", link.title),
                        move || {
                            let (restore, input) = (restore.clone(), input.clone());
                            m.links.upsert(restore);
                            leptos::task::spawn_local(async move {
                                let _ = crate::api::gql::<serde_json::Value>(
                                    &undelete_link_mutation(),
                                    input,
                                )
                                .await;
                            });
                        },
                    );
                }
                Err(e) => {
                    m.links.upsert(link);
                    toasts.error(
                        "Couldn't remove the link",
                        crate::api::handle_error(e).to_string(),
                    );
                }
            }
        });
    }
}

/// Set (or clear) a task's board cover.
#[allow(unused_variables)]
pub fn set_task_cover(task_id: String, src: Option<String>) {
    #[cfg(feature = "hydrate")]
    {
        let Some(m) = use_media() else { return };
        let toasts = use_toasts();
        let rid = request_id();
        let prev = m.task_cover(&task_id);
        m.task_covers.update(|c| match &src {
            Some(s) => {
                c.insert(task_id.clone(), s.clone());
            }
            None => {
                c.remove(&task_id);
            }
        });
        leptos::task::spawn_local(async move {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct D {
                set_task_cover: super::store::WorkspaceMedia,
            }
            match crate::api::gql::<D>(
                &super::store::set_task_cover_mutation(),
                json!({ "input": { "taskId": task_id, "src": src, "requestId": rid } }),
            )
            .await
            {
                Ok(d) => m.apply(d.set_task_cover),
                Err(e) => {
                    m.task_covers.update(|c| match prev {
                        Some(p) => {
                            c.insert(task_id, p);
                        }
                        None => {
                            c.remove(&task_id);
                        }
                    });
                    toasts.error(
                        "Couldn't change the cover",
                        crate::api::handle_error(e).to_string(),
                    );
                }
            }
        });
    }
}

/// A file picked in a cloud picker.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Picked {
    pub url: String,
    pub name: String,
    pub thumbnail_url: String,
}

/// GraphQL `LinkProvider` of a provider id.
pub fn provider_enum(id: &str) -> &'static str {
    match id {
        "dropbox" => "DROPBOX",
        "google_drive" => "GOOGLE_DRIVE",
        "box" => "BOX",
        "onedrive" => "ONEDRIVE",
        _ => "LINK",
    }
}

/// Open a provider's picker (call from a click handler); `on_picked` gets the
/// chosen files (empty when cancelled). Errors are toasted.
#[allow(unused_variables)]
pub fn open_picker(p: &AttachmentProvider, on_picked: impl FnOnce(Vec<Picked>) + 'static) {
    #[cfg(feature = "hydrate")]
    {
        use wasm_bindgen::{JsValue, closure::Closure};
        let toasts = use_toasts();
        let name = p.name.clone();
        let done = Closure::once_into_js(move |items: JsValue, error: String| {
            if items.is_null() || items.is_undefined() {
                toasts.error(format!("Couldn't open {name}"), error);
                return;
            }
            let v = crate::features::editor::bindings::from_js(&items);
            on_picked(serde_json::from_value(v).unwrap_or_default());
        });
        let key = p.client_id.clone().unwrap_or_default();
        match p.id.as_str() {
            "dropbox" => super::js::pl_media_dropbox(&key, &done),
            "google_drive" => super::js::pl_media_google(
                &key,
                p.api_key.as_deref().unwrap_or_default(),
                p.app_id.as_deref().unwrap_or_default(),
                &done,
            ),
            "box" => super::js::pl_media_box(&key, &done),
            "onedrive" => super::js::pl_media_onedrive(
                &key,
                p.endpoint_hint.as_deref().unwrap_or_default(),
                &done,
            ),
            _ => {}
        }
    }
}

/// Pick files in a cloud picker and attach them to a task as links.
pub fn attach_from_picker(
    p: &AttachmentProvider,
    task_id: String,
    on_link: impl Fn(TaskLink) + 'static,
) {
    let provider = provider_enum(&p.id);
    let toasts = use_toasts();
    let on_link = std::rc::Rc::new(on_link);
    let owner = Owner::current();
    open_picker(p, move |items| {
        let inner = owner.clone();
        let run = move || {
            for it in items {
                let on_link = on_link.clone();
                let inner = inner.clone();
                let thumb = (!it.thumbnail_url.is_empty()).then_some(it.thumbnail_url);
                let name = it.name.clone();
                create_link(
                    task_id.clone(),
                    it.url,
                    Some(it.name),
                    provider,
                    thumb,
                    move |r| match r {
                        Ok(l) => match &inner {
                            Some(o) => o.with(|| on_link(l)),
                            None => on_link(l),
                        },
                        Err(e) => {
                            toasts.error(format!("Couldn't attach {name}"), e);
                        }
                    },
                );
            }
        };
        match owner {
            Some(o) => o.with(run),
            None => run(),
        }
    });
}

/// The cloud picker menu items: enabled when configured, otherwise disabled
/// with a tooltip that says what needs configuring. `on_pick(provider)`.
#[component]
pub fn ProviderMenuItems(#[prop(into)] on_pick: Callback<AttachmentProvider>) -> impl IntoView {
    let m = use_media();
    if let Some(m) = m {
        m.load_providers();
    }
    let ids = [
        ("dropbox", "Dropbox"),
        ("google_drive", "Google Drive"),
        ("box", "Box"),
        ("onedrive", "OneDrive/SharePoint"),
    ];
    ids.into_iter()
        .map(|(id, label)| {
            let p = Signal::derive(move || m.and_then(|m| m.provider(id)));
            let configured =
                Signal::derive(move || p.with(|p| p.as_ref().is_some_and(|p| p.configured)));
            let hint = Signal::derive(move || {
                p.with(|p| {
                    p.as_ref()
                        .map(|p| p.hint.clone())
                        .unwrap_or_else(|| format!("{label} needs to be configured on the server."))
                })
            });
            view! {
                <span
                    class="pl-provider-item"
                    title=move || (!configured.get()).then(|| hint.get())
                    data-configured=move || configured.get().then_some("")
                >
                    <MenuItem
                        disabled=Signal::derive(move || !configured.get())
                        on_select=move || {
                            if let Some(p) = p.get_untracked() {
                                on_pick.run(p);
                            }
                        }
                    >
                        {label}
                    </MenuItem>
                </span>
            }
        })
        .collect_view()
}

/// "Attach a link": URL, live preview, attach.
#[component]
pub fn AttachLinkDialog(
    open: RwSignal<bool>,
    #[prop(into)] task_id: Signal<String>,
    #[prop(into, optional)] on_attached: Option<Callback<TaskLink>>,
) -> impl IntoView {
    let url = RwSignal::new(String::new());
    let preview = RwSignal::new(None::<Result<Preview, String>>);
    let loading = RwSignal::new(false);
    let busy = RwSignal::new(false);
    let input_ref = NodeRef::<html::Input>::new();
    let seq = StoredValue::new(0u64);
    Effect::new(move |_| {
        if open.get() {
            url.set(String::new());
            preview.set(None);
            busy.set(false);
            request_animation_frame(move || {
                if let Some(el) = input_ref.get_untracked() {
                    let _ = el.focus();
                }
            });
        }
    });
    #[cfg(feature = "hydrate")]
    Effect::new(move |_| {
        let u = url.get().trim().to_owned();
        seq.update_value(|s| *s += 1);
        let mine = seq.get_value();
        if u.len() < 4 || !u.contains('.') {
            preview.set(None);
            loading.set(false);
            return;
        }
        let ws = use_context::<GlobalState>()
            .and_then(|g| untrack(|| g.workspace_id()))
            .unwrap_or_default();
        loading.set(true);
        set_timeout(
            move || {
                if seq.try_get_value() != Some(mine) {
                    return;
                }
                leptos::task::spawn_local(async move {
                    #[derive(Deserialize)]
                    #[serde(rename_all = "camelCase")]
                    struct D {
                        link_preview: Preview,
                    }
                    let r =
                        crate::api::gql::<D>(LINK_PREVIEW, json!({ "url": u, "workspaceId": ws }))
                            .await;
                    if seq.try_get_value() != Some(mine) {
                        return;
                    }
                    loading.try_set(false);
                    preview.try_set(Some(r.map(|d| d.link_preview).map_err(|e| e.to_string())));
                });
            },
            std::time::Duration::from_millis(450),
        );
    });
    let _ = seq;
    let toasts = use_toasts();
    let attach = move || {
        let u = url.get_untracked().trim().to_owned();
        if u.is_empty() || busy.get_untracked() {
            return;
        }
        busy.set(true);
        create_link(task_id.get_untracked(), u, None, "LINK", None, move |r| {
            busy.try_set(false);
            match r {
                Ok(l) => {
                    open.try_set(false);
                    if let Some(cb) = on_attached {
                        cb.run(l);
                    }
                }
                Err(e) => {
                    toasts.error("Couldn't attach the link", e);
                }
            }
        });
    };
    view! {
        <Dialog open=open size="sm" class="pl-attach-link">
            <DialogHeader>
                <DialogTitle>"Attach a link"</DialogTitle>
                <DialogCloseButton />
            </DialogHeader>
            <DialogBody>
                <form on:submit=move |ev| { ev.prevent_default(); attach(); }>
                    <label class="pl-attach-link__label" for="pl-attach-link-url">"Link"</label>
                    <input
                        id="pl-attach-link-url"
                        node_ref=input_ref
                        class="pl-input pl-input--md pl-attach-link__input"
                        type="url"
                        inputmode="url"
                        placeholder="https://"
                        autocomplete="off"
                        prop:value=move || url.get()
                        on:input=move |ev| url.set(event_target_value(&ev))
                    />
                </form>
                <div class="pl-attach-link__preview" aria-live="polite">
                    {move || {
                        if loading.get() {
                            return view! { <div class="pl-attach-link__loading"><Spinner /> "Fetching a preview…"</div> }.into_any();
                        }
                        match preview.get() {
                            None => view! { <p class="pl-attach-link__hint">"Paste a link to a page, document or file. Planio shows its title and preview image."</p> }.into_any(),
                            Some(Err(e)) => view! { <p class="pl-attach-link__error">{e}" You can still attach it."</p> }.into_any(),
                            Some(Ok(p)) => view! {
                                <div class="pl-link-card pl-link-card--preview">
                                    <Icon icon=IconName::Link color="fg.muted" />
                                    <div class="pl-link-card__text">
                                        <p class="pl-link-card__title">{p.title.clone()}</p>
                                        <p class="pl-link-card__site">{p.site_name.clone()}</p>
                                        {(!p.description.is_empty()).then(|| view! { <p class="pl-link-card__desc">{p.description.clone()}</p> })}
                                    </div>
                                </div>
                            }.into_any(),
                        }
                    }}
                </div>
            </DialogBody>
            <DialogFooter>
                <Button variant=ButtonVariant::Outline size=ButtonSize::Sm on:click=move |_| open.set(false)>"Cancel"</Button>
                <Button
                    palette=Palette::Teal
                    size=ButtonSize::Sm
                    loading=busy
                    disabled=Signal::derive(move || url.with(|u| u.trim().is_empty()))
                    on:click=move |_| attach()
                >
                    "Attach link"
                </Button>
            </DialogFooter>
        </Dialog>
    }
}

/// Label of a link's source.
pub fn provider_label(l: &TaskLink) -> String {
    match l.provider.as_str() {
        "DROPBOX" => "Dropbox".into(),
        "GOOGLE_DRIVE" => "Google Drive".into(),
        "BOX" => "Box".into(),
        "ONEDRIVE" => "OneDrive".into(),
        _ => {
            if l.site_name.is_empty() {
                "Link".into()
            } else {
                l.site_name.clone()
            }
        }
    }
}

/// A link attachment: favicon, title, source, preview image; click opens it
/// (or `on_open` when given, e.g. the viewer); menu: open, copy, cover, remove.
#[component]
pub fn LinkCard(
    #[prop(into)] link_id: String,
    #[prop(into, optional)] on_open: Option<Callback<String>>,
    /// Show "Use as cover" (boards).
    #[prop(optional)]
    cover_action: bool,
    #[prop(optional)] large: bool,
) -> impl IntoView {
    let m: Option<MediaState> = use_media();
    let id = StoredValue::new(link_id);
    let link = Signal::derive(move || m.and_then(|m| m.links.get(&id.get_value())));
    let menu_open = RwSignal::new(false);
    let toasts = use_toasts();
    let open_link = move || {
        if let Some(l) = link.get_untracked() {
            #[cfg(feature = "hydrate")]
            super::js::pl_media_open(&l.url);
            let _ = l;
        }
    };
    view! {
        {move || link.get().map(|l| {
            let image = l.image_src.clone();
            let favicon = l.favicon_src.clone();
            let source = provider_label(&l);
            let title = l.title.clone();
            let url = l.url.clone();
            let lid = l.id.clone();
            let href = url.clone();
            view! {
                <div
                    class=if large { "pl-link-card pl-link-card--lg" } else { "pl-link-card" }
                    role="link"
                    tabindex="0"
                    title=href
                    on:click=move |_| match on_open {
                        Some(cb) => cb.run(lid.clone()),
                        None => open_link(),
                    }
                    on:keydown=move |ev| if ev.key() == "Enter" { open_link() }
                >
                    {match favicon {
                        Some(f) => view! { <img class="pl-link-card__favicon" src=f alt="" /> }.into_any(),
                        None => view! { <span class="pl-link-card__favicon pl-link-card__favicon--icon"><Icon icon=IconName::Link size=IconSize::Md color="fg.muted" /></span> }.into_any(),
                    }}
                    <div class="pl-link-card__text">
                        <p class="pl-link-card__title">{title}</p>
                        <p class="pl-link-card__site">{source}</p>
                    </div>
                    {image.map(|src| view! { <img class="pl-link-card__image" src=thumb(&src, 256) alt="" loading="lazy" /> })}
                    <div class="pl-link-card__menu" on:click=|ev| ev.stop_propagation()>
                        <Menu open=menu_open placement=Placement::BottomEnd>
                            <MenuTrigger slot>
                                <IconButton label="Link actions" variant=ButtonVariant::Ghost size=ButtonSize::Xs>
                                    <Icon icon=IconName::DotsHorizontalRounded inherit=true />
                                </IconButton>
                            </MenuTrigger>
                            <MenuItem on_select=move || open_link()>"Open link"</MenuItem>
                            <MenuItem on_select={
                                let url = url.clone();
                                move || {
                                    #[cfg(feature = "hydrate")]
                                    crate::features::editor::bindings::copy_to_clipboard(&url, move |ok| {
                                        if ok {
                                            toasts.success("Link copied", "");
                                        }
                                    });
                                    let _ = (&url, toasts);
                                }
                            }>"Copy link"</MenuItem>
                            {cover_action.then(|| {
                                let l2 = l.clone();
                                view! {
                                    <MenuItem
                                        disabled=l.image_src.is_none()
                                        on_select=move || set_task_cover(l2.task_id.clone(), l2.image_src.clone())
                                    >"Use preview as cover"</MenuItem>
                                }
                            })}
                            <MenuItem class="pl-menu-item--alert" on_select={
                                let l = l.clone();
                                move || delete_link(l.clone())
                            }>"Remove link"</MenuItem>
                        </Menu>
                    </div>
                </div>
            }
        })}
    }
}
