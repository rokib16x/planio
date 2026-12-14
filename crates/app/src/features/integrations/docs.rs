//! Docs: the project "Docs" tab, workspace docs (`/docs`) and the docs list
//! in the project overview's key resources.
//!
//! A page tree on the left, the selected doc (`?doc=<id>`) on the right with
//! the shared ProseMirror editor (mentions, inline images as workspace media).
//! Saves are queued (one in flight, carrying the version it was based on);
//! a save based on an older version than the server's answers `CONFLICT`,
//! and the doc shows "Reload" / "Overwrite". Saves by others arrive on
//! `docChanged` and replace the content unless it has unsaved edits (then a
//! banner offers to reload). Version history: list, preview, restore.

use std::time::Duration;

use leptos::{
    leptos_dom::helpers::{TimeoutHandle, set_timeout_with_handle},
    prelude::*,
    task::spawn_local,
};
use leptos_router::hooks::{use_location, use_query_map};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{fetch, graphql as q, when};
use crate::{
    components::ui::{
        Button, ButtonSize, ButtonVariant, Dialog, DialogBody, DialogCloseButton, DialogHeader,
        Icon, IconButton, IconName, IconSize, Palette, Spinner, SpinnerSize, use_toasts,
    },
    features::{
        collab::common::CollabPage,
        editor::{
            DescriptionToolbar, Editor, EditorHandle, EditorPlaceholder, InlineImages, RichText,
            default_doc,
        },
    },
    realtime::{request_id, use_subscription},
    state::global::GlobalState,
};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocRow {
    pub id: String,
    pub workspace_id: String,
    pub project_id: Option<String>,
    pub parent_id: Option<String>,
    pub title: String,
    #[serde(default)]
    pub body: Value,
    pub position: f64,
    pub version: i32,
    pub updated_by: Option<String>,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DocVersion {
    id: String,
    version: i32,
    title: String,
    body: Value,
    created_by: Option<String>,
    created_at: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DocsChangedData {
    #[allow(dead_code)]
    docs_changed: Value,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DocChangedData {
    doc_changed: DocRow,
}

fn title_or_untitled(t: &str) -> String {
    if t.trim().is_empty() {
        "Untitled".to_owned()
    } else {
        t.to_owned()
    }
}

fn person_name(g: GlobalState, id: &Option<String>) -> String {
    id.as_deref()
        .and_then(|i| g.person(i))
        .map(|p| p.name)
        .unwrap_or_else(|| "someone".into())
}

/// Depth of each doc in tree order (parents come first).
fn depths(docs: &[DocRow]) -> Vec<usize> {
    let mut out: Vec<usize> = Vec::with_capacity(docs.len());
    for (i, d) in docs.iter().enumerate() {
        let depth = d
            .parent_id
            .as_ref()
            .and_then(|p| docs[..i].iter().position(|x| x.id == *p))
            .map(|pi| out[pi] + 1)
            .unwrap_or(0);
        out.push(depth.min(6));
    }
    out
}

/// The project "Docs" tab.
#[component]
pub fn ProjectDocsTab(#[prop(into)] project_id: Signal<String>) -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let ws = Signal::derive(move || g.workspace_id().unwrap_or_default());
    let project = Signal::derive(move || Some(project_id.get()));
    let archived = Signal::derive(move || g.is_archived(&project_id.get()));
    view! { <DocsView workspace_id=ws project_id=project read_only=archived /> }
}

/// `/docs`: the workspace's own docs.
#[component]
pub fn WorkspaceDocsPage() -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let ws = Signal::derive(move || g.workspace_id().unwrap_or_default());
    view! {
        <leptos_meta::Title text="Docs | Planio" />
        <CollabPage title="Docs" icon=IconName::OutlineFileText testid="WorkspaceDocs">
            <DocsView workspace_id=ws project_id=Signal::derive(|| None) read_only=Signal::derive(|| false) />
        </CollabPage>
    }
}

/// The tree + editor (project or workspace docs).
#[component]
pub fn DocsView(
    workspace_id: Signal<String>,
    project_id: Signal<Option<String>>,
    read_only: Signal<bool>,
) -> impl IntoView {
    let toasts = use_toasts();
    let query = use_query_map();
    let location = use_location();
    let navigate = crate::nav::stored_navigate();
    let refresh = RwSignal::new(0u32);
    provide_context(InlineImages::Workspace(workspace_id));
    let docs = Resource::new(
        move || (workspace_id.get(), project_id.get(), refresh.get()),
        |(ws, p, _)| async move {
            if ws.is_empty() {
                return Ok(vec![]);
            }
            fetch::<Vec<DocRow>>(q::DOCS, "docs", json!({ "w": ws, "p": p })).await
        },
    );
    use_subscription::<DocsChangedData, _, _>(
        q::DOCS_CHANGED,
        move || {
            let ws = workspace_id.get();
            (!ws.is_empty()).then(|| json!({ "w": ws, "r": request_id() }))
        },
        move |_| refresh.update(|n| *n += 1),
    );
    let selected = Memo::new(move |_| query.with(|q| q.get("doc")));
    let select = move |id: Option<String>| {
        let path = location.pathname.get_untracked();
        let href = match id {
            Some(id) => format!("{path}?doc={id}"),
            None => path,
        };
        navigate.with_value(|n| n(&href, Default::default()));
    };
    let create = move |parent: Option<String>| {
        let (ws, p) = (workspace_id.get_untracked(), project_id.get_untracked());
        spawn_local(async move {
            match fetch::<DocRow>(
                q::CREATE_DOC,
                "createDoc",
                json!({ "i": { "workspaceId": ws, "projectId": p, "parentId": parent, "title": "",
                               "body": default_doc(), "requestId": request_id() } }),
            )
            .await
            {
                Ok(d) => {
                    refresh.update(|n| *n += 1);
                    select(Some(d.id));
                }
                Err(e) => {
                    toasts.error("Couldn't create the doc", e);
                }
            }
        });
    };
    // `?new=1` (palette "Create workspace doc").
    Effect::new(move |done: Option<bool>| {
        if done == Some(true) {
            return true;
        }
        if query.with(|q| q.get("new").is_some()) && !workspace_id.get().is_empty() {
            create(None);
            return true;
        }
        false
    });

    view! {
        <div class="pl-docs" data-testid="DocsView">
            <aside class="pl-docs__tree" aria-label="Pages">
                <div class="pl-docs__tree-head">
                    <span class="pl-docs__tree-title">"Pages"</span>
                    <Show when=move || !read_only.get()>
                        <IconButton label="New doc" variant=ButtonVariant::Ghost size=ButtonSize::Xs on:click=move |_| create(None)>
                            <Icon icon=IconName::Plus size=IconSize::Sm />
                        </IconButton>
                    </Show>
                </div>
                <Suspense fallback=|| view! { <div class="pl-docs__loading"><Spinner size=SpinnerSize::Sm /></div> }>
                    {move || Suspend::new(async move {
                        let list = docs.await.unwrap_or_default();
                        if list.is_empty() {
                            return view! {
                                <div class="pl-docs__tree-empty">
                                    <p>"No docs yet."</p>
                                    <Show when=move || !read_only.get()>
                                        <Button size=ButtonSize::Sm palette=Palette::Teal on:click=move |_| create(None)>
                                            "Write the first doc"
                                        </Button>
                                    </Show>
                                </div>
                            }
                            .into_any();
                        }
                        let depth = depths(&list);
                        list.into_iter()
                            .zip(depth)
                            .map(|(d, depth)| {
                                let id = d.id.clone();
                                let id2 = d.id.clone();
                                let id3 = d.id.clone();
                                view! {
                                    <div
                                        class="pl-docs__node"
                                        style=format!("padding-left:calc(var(--spacing-2) + {}px)", depth * 14)
                                        data-selected=move || (selected.get().as_deref() == Some(id.as_str())).then_some("")
                                    >
                                        <a
                                            class="pl-docs__node-link"
                                            href=move || format!("{}?doc={}", location.pathname.get(), id2)
                                        >
                                            <Icon icon=IconName::OutlineFileText size=IconSize::Xs color="fg.muted" />
                                            <span class="pl-truncate">{title_or_untitled(&d.title)}</span>
                                        </a>
                                        <Show when=move || !read_only.get()>
                                            {
                                                let id3 = id3.clone();
                                                view! {
                                                    <button
                                                        type="button"
                                                        class="pl-docs__node-add"
                                                        title="Add a sub-page"
                                                        aria-label="Add a sub-page"
                                                        on:click=move |_| create(Some(id3.clone()))
                                                    >
                                                        <Icon icon=IconName::Plus size=IconSize::Xs />
                                                    </button>
                                                }
                                            }
                                        </Show>
                                    </div>
                                }
                            })
                            .collect_view()
                            .into_any()
                    })}
                </Suspense>
            </aside>
            <section class="pl-docs__main">
                {move || match selected.get() {
                    Some(id) => view! {
                        <DocEditor
                            doc_id=id
                            read_only=read_only
                            on_deleted=Callback::new(move |_| {
                                refresh.update(|n| *n += 1);
                                select(None);
                            })
                            on_renamed=Callback::new(move |_| refresh.update(|n| *n += 1))
                        />
                    }
                    .into_any(),
                    None => view! {
                        <div class="pl-docs__placeholder">
                            <Icon icon=IconName::OutlineFileText size=IconSize::Xl2 color="fg.subtle" />
                            <p class="pl-text pl-text--md pl-text--medium">"Project briefs, specs, meeting notes"</p>
                            <p class="pl-text pl-text--sm" style="color:var(--fg-muted)">
                                "Pick a page on the left, or start a new one."
                            </p>
                            <Show when=move || !read_only.get()>
                                <Button size=ButtonSize::Sm palette=Palette::Teal on:click=move |_| create(None)>
                                    <Icon icon=IconName::Plus size=IconSize::Xs />
                                    "New doc"
                                </Button>
                            </Show>
                        </div>
                    }
                    .into_any(),
                }}
            </section>
        </div>
    }
}

/// What still has to be saved.
#[derive(Clone, Default)]
struct Pending {
    title: Option<String>,
    body: Option<Value>,
}

/// One doc: title, editor, save queue, live updates and versions.
#[component]
fn DocEditor(
    doc_id: String,
    read_only: Signal<bool>,
    on_deleted: Callback<()>,
    on_renamed: Callback<()>,
) -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let toasts = use_toasts();
    let id = StoredValue::new(doc_id.clone());
    let loaded = Resource::new(
        move || id.get_value(),
        |id| async move { fetch::<DocRow>(q::DOC, "doc", json!({ "id": id })).await },
    );
    let title = RwSignal::new(String::new());
    let body = RwSignal::new(default_doc());
    let version = RwSignal::new(0i32);
    let updated_by = RwSignal::new(None::<String>);
    let updated_at = RwSignal::new(String::new());
    let pending = StoredValue::new(Pending::default());
    let in_flight = RwSignal::new(false);
    let conflict = RwSignal::new(None::<String>);
    let remote = RwSignal::new(None::<DocRow>);
    let saved_at = RwSignal::new(None::<String>);
    let title_timer = StoredValue::new(None::<TimeoutHandle>);
    let handle = EditorHandle::new();
    let versions_open = RwSignal::new(false);

    let apply = move |d: DocRow| {
        title.set(d.title.clone());
        body.set(d.body.clone());
        version.set(d.version);
        updated_by.set(d.updated_by.clone());
        updated_at.set(d.updated_at.clone());
    };

    // Run queued saves one at a time.
    fn flush(
        id: StoredValue<String>,
        pending: StoredValue<Pending>,
        in_flight: RwSignal<bool>,
        version: RwSignal<i32>,
        conflict: RwSignal<Option<String>>,
        after: impl Fn(DocRow) + Copy + 'static,
        force: bool,
    ) {
        if in_flight.get_untracked() || (conflict.get_untracked().is_some() && !force) {
            return;
        }
        let p = pending.get_value();
        if p.title.is_none() && p.body.is_none() {
            return;
        }
        pending.set_value(Pending::default());
        in_flight.set(true);
        let base = version.get_untracked();
        spawn_local(async move {
            let r = fetch::<DocRow>(
                q::UPDATE_DOC,
                "updateDoc",
                json!({ "i": { "id": id.get_value(), "title": p.title, "body": p.body, "baseVersion": base,
                               "force": force, "requestId": request_id() } }),
            )
            .await;
            in_flight.set(false);
            match r {
                Ok(d) => {
                    conflict.set(None);
                    after(d);
                    flush(id, pending, in_flight, version, conflict, after, false);
                }
                Err(e) => {
                    // Put the edits back (merged under newer ones).
                    pending.update_value(|cur| {
                        if cur.title.is_none() {
                            cur.title = p.title;
                        }
                        if cur.body.is_none() {
                            cur.body = p.body;
                        }
                    });
                    conflict.set(Some(if e.contains("newer version") {
                        e.trim_start_matches("conflict: ").to_owned()
                    } else {
                        format!("Couldn't save: {e}")
                    }));
                }
            }
        });
    }
    let after = move |d: DocRow| {
        let renamed = untrack(|| title.get()) != d.title || version.get_untracked() <= 1;
        version.set(d.version);
        updated_by.set(d.updated_by.clone());
        updated_at.set(d.updated_at.clone());
        saved_at.set(Some(d.updated_at));
        if renamed {
            on_renamed.run(());
        }
    };
    let save = move |force: bool| flush(id, pending, in_flight, version, conflict, after, force);

    use_subscription::<DocChangedData, _, _>(
        q::DOC_CHANGED,
        move || Some(json!({ "id": id.get_value(), "r": request_id() })),
        move |d| {
            let d = d.doc_changed;
            if d.version <= version.get_untracked() {
                return;
            }
            let dirty = pending.with_value(|p| p.title.is_some() || p.body.is_some());
            if dirty || in_flight.get_untracked() || handle.focused.get_untracked() {
                remote.set(Some(d));
            } else {
                apply(d);
            }
        },
    );

    let reload = move || {
        spawn_local(async move {
            match fetch::<DocRow>(q::DOC, "doc", json!({ "id": id.get_value() })).await {
                Ok(d) => {
                    pending.set_value(Pending::default());
                    conflict.set(None);
                    remote.set(None);
                    handle.set_doc(&d.body);
                    apply(d);
                }
                Err(e) => {
                    toasts.error("Couldn't reload the doc", e);
                }
            }
        });
    };
    let delete = move || {
        #[cfg(feature = "hydrate")]
        if !window()
            .confirm_with_message("Delete this doc and its sub-pages?")
            .unwrap_or(false)
        {
            return;
        }
        spawn_local(async move {
            match fetch::<Value>(
                q::DELETE_DOC,
                "deleteDoc",
                json!({ "i": { "id": id.get_value(), "requestId": request_id() } }),
            )
            .await
            {
                Ok(_) => on_deleted.run(()),
                Err(e) => {
                    toasts.error("Couldn't delete the doc", e);
                }
            }
        });
    };

    view! {
        <Suspense fallback=|| view! { <div class="pl-docs__loading"><Spinner /></div> }>
            {move || Suspend::new(async move {
                match loaded.await {
                    Err(e) => view! { <div class="pl-docs__placeholder"><p>{format!("This doc isn't available ({e}).")}</p></div> }.into_any(),
                    Ok(d) => {
                        if version.get_untracked() == 0 {
                            apply(d);
                        }
                        let editable = Signal::derive(move || !read_only.get());
                        view! {
                            <article class="pl-doc" data-testid="Doc">
                                <header class="pl-doc__header">
                                    <input
                                        class="pl-doc__title"
                                        aria-label="Doc title"
                                        placeholder="Untitled"
                                        prop:value=move || title.get()
                                        readonly=move || read_only.get()
                                        on:input=move |ev| {
                                            let v = event_target_value(&ev);
                                            title.set(v.clone());
                                            pending.update_value(|p| p.title = Some(v));
                                            if let Some(h) = title_timer.get_value() {
                                                h.clear();
                                            }
                                            if let Ok(h) = set_timeout_with_handle(move || save(false), Duration::from_millis(700)) {
                                                title_timer.set_value(Some(h));
                                            }
                                        }
                                        on:keydown=move |ev| {
                                            if ev.key() == "Enter" {
                                                ev.prevent_default();
                                                handle.focus();
                                            }
                                        }
                                    />
                                    <div class="pl-doc__meta">
                                        <span>
                                            {move || format!("Last edited by {} · {}", person_name(g, &updated_by.get()), when(&updated_at.get()))}
                                        </span>
                                        <span class="pl-doc__status" aria-live="polite">
                                            {move || if in_flight.get() { "Saving…".to_owned() } else if saved_at.get().is_some() { "Saved".to_owned() } else { String::new() }}
                                        </span>
                                        <span class="pl-flex-1"></span>
                                        <Button size=ButtonSize::Xs variant=ButtonVariant::Ghost on:click=move |_| versions_open.set(true)>
                                            <Icon icon=IconName::Time size=IconSize::Xs />
                                            "Version history"
                                        </Button>
                                        <Show when=move || !read_only.get()>
                                            <IconButton label="Delete doc" variant=ButtonVariant::Ghost size=ButtonSize::Xs on:click=move |_| delete()>
                                                <Icon icon=IconName::Trash size=IconSize::Xs />
                                            </IconButton>
                                        </Show>
                                    </div>
                                </header>
                                {move || conflict.get().map(|msg| view! {
                                    <div class="pl-doc__banner" data-kind="conflict" role="alert">
                                        <Icon icon=IconName::InfoCircle size=IconSize::Sm />
                                        <span class="pl-flex-1">{msg}" Your changes are not saved."</span>
                                        <Button size=ButtonSize::Xs variant=ButtonVariant::Outline on:click=move |_| reload()>"Reload theirs"</Button>
                                        <Button size=ButtonSize::Xs palette=Palette::Red on:click=move |_| save(true)>"Overwrite with mine"</Button>
                                    </div>
                                })}
                                {move || remote.get().map(|r| view! {
                                    <div class="pl-doc__banner" data-kind="remote" role="status">
                                        <Icon icon=IconName::InfoCircle size=IconSize::Sm />
                                        <span class="pl-flex-1">{format!("{} saved a newer version.", person_name(g, &r.updated_by))}</span>
                                        <Button size=ButtonSize::Xs variant=ButtonVariant::Outline on:click=move |_| reload()>"Reload"</Button>
                                    </div>
                                })}
                                <Show when=move || !read_only.get()>
                                    <div class="pl-doc__toolbar">
                                        <DescriptionToolbar handle=handle />
                                    </div>
                                </Show>
                                <div class="pl-doc__body">
                                    <EditorPlaceholder handle=handle text="Write something… type @ to mention a teammate, paste an image to add it." />
                                    <Editor
                                        value=Signal::from(body)
                                        editable=editable
                                        handle=handle
                                        class="pl-doc__editor"
                                        on_change=Callback::new(move |v: Value| {
                                            pending.update_value(|p| p.body = Some(v));
                                            save(false);
                                        })
                                    />
                                </div>
                            </article>
                            <VersionsDialog
                                open=versions_open
                                doc_id=id.get_value()
                                read_only=read_only
                                on_restored=Callback::new(move |d: DocRow| {
                                    handle.set_doc(&d.body);
                                    pending.set_value(Pending::default());
                                    conflict.set(None);
                                    apply(d);
                                    on_renamed.run(());
                                })
                            />
                        }
                        .into_any()
                    }
                }
            })}
        </Suspense>
    }
}

#[component]
fn VersionsDialog(
    open: RwSignal<bool>,
    doc_id: String,
    read_only: Signal<bool>,
    on_restored: Callback<DocRow>,
) -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let toasts = use_toasts();
    let id = StoredValue::new(doc_id);
    let list = RwSignal::new(Vec::<DocVersion>::new());
    let picked = RwSignal::new(None::<usize>);
    let load = move || {
        spawn_local(async move {
            match fetch::<Vec<DocVersion>>(
                q::DOC_VERSIONS,
                "docVersions",
                json!({ "id": id.get_value() }),
            )
            .await
            {
                Ok(v) => {
                    picked.set((!v.is_empty()).then_some(0));
                    list.set(v);
                }
                Err(e) => {
                    toasts.error("Couldn't load the versions", e);
                }
            }
        });
    };
    Effect::new(move |_| {
        if open.get() {
            load();
        }
    });
    let restore = move |vid: String| {
        spawn_local(async move {
            match fetch::<DocRow>(
                q::RESTORE_VERSION,
                "restoreDocVersion",
                json!({ "i": { "docId": id.get_value(), "versionId": vid, "requestId": request_id() } }),
            )
            .await
            {
                Ok(d) => {
                    open.set(false);
                    toasts.success("", "The version was restored. The previous content is in the history.");
                    on_restored.run(d);
                }
                Err(e) => {
                    toasts.error("Couldn't restore the version", e);
                }
            }
        });
    };
    let save_now = move || {
        spawn_local(async move {
            match fetch::<Value>(
                q::SAVE_VERSION,
                "saveDocVersion",
                json!({ "id": id.get_value() }),
            )
            .await
            {
                Ok(_) => load(),
                Err(e) => {
                    toasts.error("Couldn't save a version", e);
                }
            }
        });
    };
    view! {
        <Dialog open=open size="xl" class="pl-doc-versions">
            <DialogHeader>"Version history"</DialogHeader>
            <DialogCloseButton />
            <DialogBody>
                <div class="pl-doc-versions__layout">
                    <div class="pl-doc-versions__list">
                        <Show when=move || !read_only.get()>
                            <Button size=ButtonSize::Xs variant=ButtonVariant::Outline full_width=true on:click=move |_| save_now()>
                                "Save current version"
                            </Button>
                        </Show>
                        {move || {
                            let v = list.get();
                            if v.is_empty() {
                                return view! { <p class="pl-settings__hint">"No saved versions yet. Versions are kept as people edit."</p> }.into_any();
                            }
                            v.into_iter()
                                .enumerate()
                                .map(|(i, ver)| view! {
                                    <button
                                        type="button"
                                        class="pl-doc-versions__item"
                                        data-selected=move || (picked.get() == Some(i)).then_some("")
                                        on:click=move |_| picked.set(Some(i))
                                    >
                                        <span class="pl-text--sm pl-text--medium">{format!("Version {}", ver.version)}</span>
                                        <span class="pl-doc-versions__who">{format!("{} · {}", person_name(g, &ver.created_by), when(&ver.created_at))}</span>
                                    </button>
                                })
                                .collect_view()
                                .into_any()
                        }}
                    </div>
                    <div class="pl-doc-versions__preview">
                        {move || {
                            let Some(v) = picked.get().and_then(|i| list.with(|l| l.get(i).cloned())) else {
                                return view! { <p class="pl-settings__hint">"Pick a version to preview it."</p> }.into_any();
                            };
                            let vid = v.id.clone();
                            view! {
                                <div class="pl-doc-versions__preview-head">
                                    <h3 class="pl-doc-versions__title">{title_or_untitled(&v.title)}</h3>
                                    <Show when=move || !read_only.get()>
                                        {
                                            let vid = vid.clone();
                                            view! {
                                                <Button size=ButtonSize::Sm palette=Palette::Teal on:click=move |_| restore(vid.clone())>
                                                    "Restore this version"
                                                </Button>
                                            }
                                        }
                                    </Show>
                                </div>
                                <RichText value=Signal::derive(move || v.body.clone()) class="pl-doc-versions__body" />
                            }
                            .into_any()
                        }}
                    </div>
                </div>
            </DialogBody>
        </Dialog>
    }
}

/// The docs of a project in its overview's key resources.
#[component]
pub fn ProjectDocsResources(#[prop(into)] project_id: Signal<String>) -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let docs = Resource::new(
        move || (g.workspace_id(), project_id.get()),
        |(ws, p)| async move {
            match ws {
                Some(ws) => fetch::<Vec<DocRow>>(q::DOCS, "docs", json!({ "w": ws, "p": p }))
                    .await
                    .unwrap_or_default(),
                None => vec![],
            }
        },
    );
    view! {
        <div class="pl-docs-resources" data-testid="ProjectDocsResources">
            <div class="pl-docs-resources__head">
                <span class="pl-text pl-text--md pl-text--medium">"Docs"</span>
                <a class="pl-text-link pl-text--sm" href=move || format!("/projects/{}/docs", project_id.get())>"Open Docs"</a>
            </div>
            <Suspense fallback=|| ()>
                {move || Suspend::new(async move {
                    let list = docs.await;
                    if list.is_empty() {
                        return view! {
                            <p class="pl-settings__hint">"Write a brief or spec in the Docs tab; it shows up here."</p>
                        }
                        .into_any();
                    }
                    list.into_iter()
                        .filter(|d| d.parent_id.is_none())
                        .take(6)
                        .map(|d| {
                            let href = format!("/projects/{}/docs?doc={}", project_id.get_untracked(), d.id);
                            view! {
                                <a class="pl-docs-resources__item" href=href>
                                    <Icon icon=IconName::OutlineFileText size=IconSize::Sm color="fg.muted" />
                                    <span class="pl-truncate">{title_or_untitled(&d.title)}</span>
                                    <span class="pl-docs-resources__when">{when(&d.updated_at)}</span>
                                </a>
                            }
                        })
                        .collect_view()
                        .into_any()
                })}
            </Suspense>
        </div>
    }
}
