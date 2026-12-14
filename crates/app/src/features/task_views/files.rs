//! Files view: every attachment of the scope's tasks (files and link
//! attachments) as cards (image previews inline), split into 2 columns (3 on
//! 2xl screens).

use leptos::prelude::*;
use leptos_router::hooks::use_navigate;

use super::{TaskScope, ctx::use_view};
use crate::{
    components::ui::{Icon, IconSize, Skeleton},
    features::{
        media::{links::LinkCard, store::is_link_id, thumb, use_media},
        task::file_viewer::{FileViewer, FileViewerModal, file_icon, file_kind},
    },
};

#[component]
pub fn FilesView() -> impl IntoView {
    let ctx = use_view();
    let es = ctx.es;
    let viewer = FileViewer::new();
    // Link attachments of the scope (loaded per scope, kept live by the store).
    let loaded_links = RwSignal::new(Vec::<String>::new());
    let media = use_media();
    Effect::new(move |_| {
        let (project, teammate) = match ctx.scope.get() {
            TaskScope::Project(p) => (Some(p), None),
            TaskScope::MyTasks => (
                None,
                use_context::<crate::state::global::GlobalState>()
                    .and_then(|g| untrack(|| g.me_id())),
            ),
        };
        crate::features::media::links::load_workspace_links(project, teammate, move |ids| {
            loaded_links.try_set(ids);
        });
    });
    let link_ids = Memo::new(move |_| {
        let task_ids: Vec<String> = ctx.scope_rows().into_iter().map(|(t, _)| t.id).collect();
        let Some(m) = media else { return Vec::new() };
        let loaded = loaded_links.get();
        let mut links: Vec<_> = m
            .links
            .all()
            .into_iter()
            .filter(|l| task_ids.contains(&l.task_id) || loaded.contains(&l.id))
            .collect();
        links.sort_by(|a, b| a.created_at.cmp(&b.created_at));
        links.into_iter().map(|l| l.id).collect::<Vec<_>>()
    });
    // Attachments of the scope's tasks.
    let file_ids = Memo::new(move |_| {
        let task_ids: Vec<String> = ctx.scope_rows().into_iter().map(|(t, _)| t.id).collect();
        let pid = match ctx.scope.get() {
            TaskScope::Project(p) => Some(p),
            TaskScope::MyTasks => None,
        };
        let mut files: Vec<_> = es
            .task_files
            .all()
            .into_iter()
            .filter(|f| {
                task_ids.contains(&f.task_id) || pid.as_ref().is_some_and(|p| *p == f.project_id)
            })
            .collect();
        files.sort_by(|a, b| a.created_at.cmp(&b.created_at));
        let mut ids = files.into_iter().map(|f| f.id).collect::<Vec<_>>();
        ids.extend(link_ids.get());
        ids
    });
    let columns = RwSignal::new(2usize);
    #[cfg(feature = "hydrate")]
    {
        let update = move || {
            let w = window()
                .inner_width()
                .ok()
                .and_then(|v| v.as_f64())
                .unwrap_or(0.0);
            columns.set(if w >= 1536.0 { 3 } else { 2 });
        };
        update();
        let h = window_event_listener(leptos::ev::resize, move |_| update());
        on_cleanup(move || h.remove());
    }
    view! {
        <div class="pl-tasks-files" data-testid="TasksFiles">
            <div class="pl-tasks-files__content">
                {move || {
                    if !ctx.loaded.get() {
                        return view! {
                            <div class="pl-tasks-files__columns">
                                {(0..2).map(|_| view! {
                                    <div class="pl-tasks-files__column">
                                        {(0..2).map(|_| view! {
                                            <div class="pl-file-card">
                                                <div class="pl-file-card__head">
                                                    <Skeleton w="36px" h="36px" />
                                                    <div style="flex:1;margin-left:16px;display:flex;flex-direction:column;gap:8px">
                                                        <Skeleton h="14px" w="60%" />
                                                        <Skeleton h="12px" w="40%" />
                                                    </div>
                                                </div>
                                            </div>
                                        }).collect_view()}
                                    </div>
                                }).collect_view()}
                            </div>
                        }
                        .into_any();
                    }
                    let ids = file_ids.get();
                    if ids.is_empty() {
                        return view! {
                            <div class="pl-tasks-files__empty">
                                <img src="/images/key_resources_1.svg" alt="Picture of empty files" width="300" />
                                <p>"All attachments to tasks & messages in this project will appear here"</p>
                            </div>
                        }
                        .into_any();
                    }
                    let n = columns.get();
                    let size = ids.len().div_ceil(n).max(1);
                    view! {
                        <div class="pl-tasks-files__columns">
                            {ids
                                .chunks(size)
                                .map(|chunk| {
                                    let chunk = chunk.to_vec();
                                    view! {
                                        <div class="pl-tasks-files__column">
                                            {chunk.into_iter().map(|id| {
                                                if is_link_id(&id) {
                                                    let open_id = id.clone();
                                                    view! {
                                                        <div class="pl-file-card pl-file-card--link">
                                                            <LinkCard
                                                                link_id=id
                                                                large=true
                                                                on_open=Callback::new(move |_: String| viewer.show(file_ids.get_untracked(), open_id.clone()))
                                                            />
                                                        </div>
                                                    }.into_any()
                                                } else {
                                                    view! { <FileCard file_id=id viewer=viewer /> }.into_any()
                                                }
                                            }).collect_view()}
                                        </div>
                                    }
                                })
                                .collect_view()}
                        </div>
                    }
                    .into_any()
                }}
            </div>
        </div>
        <FileViewerModal viewer=viewer />
    }
}

#[component]
fn FileCard(file_id: String, viewer: FileViewer) -> impl IntoView {
    let ctx = use_view();
    let es = ctx.es;
    let navigate = use_navigate();
    let id = StoredValue::new(file_id);
    let file = Memo::new(move |_| {
        es.task_files
            .with(&id.get_value(), |f| f.cloned())
            .unwrap_or_default()
    });
    let task_name = move || {
        let tid = file.with(|f| f.task_id.clone());
        es.tasks
            .with(&tid, |t| t.map(|t| t.name.clone()))
            .unwrap_or_default()
    };
    let kind = move || file.with(|f| file_kind(&es, &f.file_type_id, &f.src));
    let media = use_media();
    let open_viewer = move |_| {
        let tid = file.with_untracked(|f| f.task_id.clone());
        let mut ids: Vec<String> = es
            .task_files
            .all()
            .into_iter()
            .filter(|f| f.task_id == tid)
            .map(|f| f.id)
            .collect();
        if let Some(m) = media {
            ids.extend(untrack(|| m.task_links(&tid)).into_iter().map(|l| l.id));
        }
        viewer.show(ids, id.get_value());
    };
    view! {
        <div class="pl-file-card" on:click=open_viewer>
            <div class="pl-file-card__head">
                {move || view! { <Icon icon=file_icon(kind()) color="fg.muted" size=IconSize::Xl2 /> }}
                <div class="pl-file-card__text">
                    <span class="pl-file-card__name pl-truncate">{move || file.with(|f| f.name.clone())}</span>
                    <a
                        class="pl-link pl-link--hover pl-file-card__task"
                        href="#"
                        on:click=move |e| {
                            e.prevent_default();
                            e.stop_propagation();
                            navigate(&ctx.task_path(&file.with_untracked(|f| f.task_id.clone())), Default::default());
                        }
                    >
                        {task_name}
                    </a>
                </div>
            </div>
            {move || (kind() == "IMAGE").then(|| view! {
                <div class="pl-separator"></div>
                <img class="pl-file-card__image" src=file.with(|f| thumb(&f.src, 1024)) alt=file.with(|f| f.name.clone()) loading="lazy" />
            })}
        </div>
    }
}
