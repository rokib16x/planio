//! Uploads in progress: one tray (bottom right) lists every upload of the tab
//! with its progress and a cancel button, wherever it was started (task
//! detail, list rows, board cards, editors).
//!
//! [`attach_files_to_task`] is the standalone "attach these files to that
//! task" flow used by drops on list rows and board cards and by pasted images
//! in editors: it creates an attachment story (like the task detail's attach
//! button) and uploads the files to it through `POST /api/files`.

use leptos::prelude::*;
use wasm_bindgen::JsValue;

use crate::{
    components::ui::{ButtonSize, ButtonVariant, Icon, IconButton, IconName, IconSize},
    state::entities::TaskFile,
};

/// An upload in progress (shown inline, e.g. in the task detail's attachments).
#[derive(Debug, Clone, PartialEq)]
pub struct Upload {
    pub key: u64,
    pub name: String,
    pub progress: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub enum TrayState {
    Uploading,
    Done,
    Failed(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct TrayItem {
    pub key: u64,
    pub name: String,
    /// Where it goes ("Attaching to <task>").
    pub target: String,
    pub progress: u32,
    pub state: TrayState,
}

/// The tab's uploads. `Copy`; provided once by the app shell.
#[derive(Clone, Copy)]
pub struct UploadTray {
    pub items: RwSignal<Vec<TrayItem>>,
    #[cfg_attr(not(feature = "hydrate"), allow(dead_code))]
    xhrs: StoredValue<Vec<(u64, send_wrapper::SendWrapper<JsValue>)>>,
}

impl UploadTray {
    fn new() -> Self {
        Self {
            items: RwSignal::new(Vec::new()),
            xhrs: StoredValue::new(Vec::new()),
        }
    }

    /// Cancel an upload in progress.
    pub fn cancel(&self, key: u64) {
        #[cfg(feature = "hydrate")]
        if let Some(x) = self
            .xhrs
            .try_update_value(|v| v.iter().position(|(k, _)| *k == key).map(|i| v.remove(i)))
            .flatten()
        {
            super::js::pl_media_abort(&x.1);
        }
        self.items.update(|v| v.retain(|i| i.key != key));
    }

    pub fn dismiss(&self, key: u64) {
        self.items.update(|v| v.retain(|i| i.key != key));
    }
}

/// Provide the tray (app shell).
pub fn provide_uploads() -> UploadTray {
    let t = UploadTray::new();
    provide_context(t);
    t
}

/// The tray from context (a detached one outside the shell).
pub fn use_uploads() -> UploadTray {
    use_context::<UploadTray>().unwrap_or_else(UploadTray::new)
}

fn next_key() -> u64 {
    thread_local! {
        static NEXT: std::cell::Cell<u64> = const { std::cell::Cell::new(1) };
    }
    NEXT.with(|n| {
        let k = n.get();
        n.set(k + 1);
        k
    })
}

/// The error message of a failed upload response.
pub fn error_message(status: u16, body: &str) -> String {
    serde_json::from_str::<serde_json::Value>(body)
        .ok()
        .and_then(|v| v.get("error").and_then(|e| e.as_str()).map(str::to_owned))
        .unwrap_or_else(|| {
            if status == 0 {
                "The connection was interrupted.".into()
            } else if status == 413 {
                "The file is too large.".into()
            } else {
                format!("Upload failed ({status})")
            }
        })
}

/// Upload `file` to `url` with `fields`, tracked in the tray (and in
/// `inline` when given). `on_done(Ok(body))` / `Err(message)`; a cancelled
/// upload reports `Err("cancelled")`. Returns the upload's key.
#[allow(unused_variables)]
pub fn start_upload(
    tray: UploadTray,
    url: &str,
    fields: Vec<(&str, String)>,
    file: JsValue,
    target: String,
    inline: Option<RwSignal<Vec<Upload>>>,
    on_done: impl FnOnce(Result<String, String>) + 'static,
) -> u64 {
    let key = next_key();
    #[cfg(feature = "hydrate")]
    {
        use wasm_bindgen::closure::Closure;

        use crate::features::editor::bindings as b;
        let name = b::pl_file_name(&file);
        tray.items.update(|v| {
            v.push(TrayItem {
                key,
                name: name.clone(),
                target,
                progress: 0,
                state: TrayState::Uploading,
            })
        });
        if let Some(i) = inline {
            i.update(|u| {
                u.push(Upload {
                    key,
                    name: name.clone(),
                    progress: 0,
                })
            });
        }
        let obj = js_sys::Object::new();
        for (k, v) in fields {
            b::set(&obj, k, &JsValue::from_str(&v));
        }
        let progress = Closure::<dyn Fn(f64)>::new(move |p: f64| {
            let p = p.clamp(0.0, 100.0) as u32;
            tray.items.try_update(|v| {
                if let Some(x) = v.iter_mut().find(|x| x.key == key) {
                    x.progress = p;
                }
            });
            if let Some(i) = inline {
                i.try_update(|u| {
                    if let Some(x) = u.iter_mut().find(|x| x.key == key) {
                        x.progress = p;
                    }
                });
            }
        });
        let progress_js: JsValue = progress.as_ref().clone();
        let done = Closure::once_into_js(move |status: u16, body: String| {
            drop(progress);
            tray.xhrs.try_update_value(|v| v.retain(|(k, _)| *k != key));
            if let Some(i) = inline {
                i.try_update(|u| u.retain(|x| x.key != key));
            }
            let cancelled = status == 0 && body.contains("cancelled");
            let result = if (200..300).contains(&status) {
                Ok(body)
            } else if cancelled {
                Err("cancelled".to_owned())
            } else {
                Err(error_message(status, &body))
            };
            let still_listed = tray
                .items
                .try_update(|v| {
                    let Some(x) = v.iter_mut().find(|x| x.key == key) else {
                        return false;
                    };
                    x.progress = 100;
                    x.state = match &result {
                        Ok(_) => TrayState::Done,
                        Err(e) => TrayState::Failed(e.clone()),
                    };
                    true
                })
                .unwrap_or(false);
            if still_listed && result.is_ok() {
                set_timeout(
                    move || {
                        tray.items.try_update(|v| v.retain(|x| x.key != key));
                    },
                    std::time::Duration::from_millis(2500),
                );
            }
            on_done(result);
        });
        let xhr = super::js::pl_media_upload(url, &obj.into(), &file, &progress_js, &done);
        tray.xhrs
            .update_value(|v| v.push((key, send_wrapper::SendWrapper::new(xhr))));
    }
    key
}

/// Upload `files` to an existing story (`feed_id`) of a task. Each stored
/// file is put in the entity store (`on_file` per input index), then
/// `on_all(stored)` runs once.
#[allow(unused_variables, clippy::too_many_arguments)]
pub fn upload_to_feed(
    task_id: String,
    feed_id: String,
    project_id: String,
    request_id: String,
    files: Vec<JsValue>,
    inline: Option<RwSignal<Vec<Upload>>>,
    on_file: impl Fn(usize, Result<TaskFile, String>) + 'static,
    on_all: impl FnOnce(Vec<TaskFile>) + 'static,
) {
    #[cfg(feature = "hydrate")]
    {
        use std::{cell::RefCell, rc::Rc};

        let tray = use_uploads();
        let e = use_context::<crate::state::entities::EntityState>();
        let toasts = crate::components::ui::use_toasts();
        let target = e
            .and_then(|e| untrack(|| e.tasks.with(&task_id, |t| t.map(|t| t.name.clone()))))
            .filter(|n| !n.is_empty())
            .map(|n| format!("Attaching to “{n}”"))
            .unwrap_or_else(|| "Attaching to the task".into());
        let total = files.len();
        let state = Rc::new(RefCell::new((total, Vec::<TaskFile>::new(), Some(on_all))));
        let on_file = Rc::new(on_file);
        if total == 0 {
            if let Some(f) = state.borrow_mut().2.take() {
                f(Vec::new());
            }
            return;
        }
        for (index, file) in files.into_iter().enumerate() {
            let mut fields = vec![
                ("taskId", task_id.clone()),
                ("taskFeedId", feed_id.clone()),
                ("requestId", request_id.clone()),
            ];
            if !project_id.is_empty() {
                fields.push(("projectId", project_id.clone()));
            }
            let name = crate::features::editor::bindings::pl_file_name(&file);
            let (state, on_file) = (state.clone(), on_file.clone());
            start_upload(
                tray,
                "/api/files",
                fields,
                file,
                target.clone(),
                inline,
                move |res| {
                    let parsed = res.and_then(|body| {
                        serde_json::from_str::<TaskFile>(&body).map_err(|e| e.to_string())
                    });
                    match &parsed {
                        Ok(f) => {
                            if let Some(e) = e {
                                e.task_files.upsert(f.clone());
                            }
                            state.borrow_mut().1.push(f.clone());
                        }
                        Err(msg) if msg == "cancelled" => {}
                        Err(msg) => {
                            toasts.error(format!("Couldn't attach {name}"), msg.clone());
                        }
                    }
                    on_file(index, parsed);
                    let finished = {
                        let mut s = state.borrow_mut();
                        s.0 -= 1;
                        (s.0 == 0).then(|| (std::mem::take(&mut s.1), s.2.take()))
                    };
                    if let Some((stored, Some(f))) = finished {
                        f(stored);
                    }
                },
            );
        }
    }
}

/// Attach `files` to a task from anywhere: create an attachment story, upload
/// the files to it (tray progress, cancel), drop the story again if nothing
/// was stored. `on_file(index, result)` per file.
#[allow(unused_variables)]
pub fn attach_files_to_task(
    task_id: String,
    files: Vec<JsValue>,
    on_file: impl Fn(usize, Result<TaskFile, String>) + 'static,
) {
    #[cfg(feature = "hydrate")]
    {
        use serde::Deserialize;
        use serde_json::json;

        use crate::{
            api::gql,
            features::task_detail::graphql as gq,
            realtime::request_id,
            state::{
                entities::{EntityState, TaskFeed},
                global::GlobalState,
            },
        };
        if files.is_empty() {
            return;
        }
        let g = use_context::<GlobalState>();
        let e = use_context::<EntityState>();
        let toasts = crate::components::ui::use_toasts();
        let tray = use_uploads();
        let me = g.and_then(|g| untrack(|| g.me_id())).unwrap_or_default();
        let workspace_id = g
            .and_then(|g| untrack(|| g.workspace_id()))
            .unwrap_or_default();
        // The task's first project (task files are filed under one).
        let project_id = e
            .and_then(|e| {
                untrack(|| {
                    e.project_tasks
                        .all()
                        .into_iter()
                        .find(|pt| pt.task_id == task_id)
                        .map(|pt| pt.project_id)
                })
            })
            .unwrap_or_default();
        let rid = request_id();
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Created {
            create_task_feed: TaskFeed,
        }
        let owner = Owner::current();
        leptos::task::spawn_local(async move {
            let created = gql::<Created>(
                gq::CREATE_TASK_FEED,
                json!({ "input": {
                    "taskId": task_id, "teammateId": me,
                    "description": { "type": "doc", "content": [] },
                    "workspaceId": workspace_id, "requestId": rid,
                } }),
            )
            .await;
            let feed = match created {
                Ok(d) => d.create_task_feed,
                Err(err) => {
                    let err = crate::api::handle_error(err);
                    toasts.error("Couldn't attach the files", err.to_string());
                    for i in 0..files.len() {
                        on_file(i, Err(err.to_string()));
                    }
                    return;
                }
            };
            if let Some(e) = e {
                e.task_feeds.upsert(feed.clone());
            }
            let feed_id = feed.id.clone();
            let run = move || {
                let rid2 = rid.clone();
                upload_to_feed(
                    task_id,
                    feed_id.clone(),
                    project_id,
                    rid,
                    files,
                    None,
                    on_file,
                    move |stored| {
                        if stored.is_empty() {
                            // Nothing stored: remove the empty story again.
                            if let Some(e) = e {
                                e.task_feeds.remove(&feed_id);
                            }
                            leptos::task::spawn_local(async move {
                                let _ = gql::<serde_json::Value>(
                                    gq::DELETE_TASK_FEED,
                                    json!({ "input": { "id": feed_id, "workspaceId": workspace_id, "requestId": rid2 } }),
                                )
                                .await;
                            });
                        }
                    },
                );
            };
            match owner {
                Some(o) => o.with(run),
                None => run(),
            }
            let _ = tray;
        });
    }
}

/// Upload images pasted or dropped into a workspace message
/// (`POST /api/media/images`, `purpose=message_image`): tray progress and
/// cancel, a toast per failure. `on_file(index, Ok((src, name)))` per file.
#[allow(unused_variables)]
pub fn upload_message_images(
    workspace_id: String,
    files: Vec<JsValue>,
    on_file: impl Fn(usize, Result<(String, String), String>) + 'static,
) {
    #[cfg(feature = "hydrate")]
    {
        use std::rc::Rc;

        #[derive(serde::Deserialize)]
        struct Uploaded {
            src: String,
        }
        let tray = use_uploads();
        let toasts = crate::components::ui::use_toasts();
        let on_file = Rc::new(on_file);
        for (index, file) in files.into_iter().enumerate() {
            let name = crate::features::editor::bindings::pl_file_name(&file);
            let on_file = on_file.clone();
            start_upload(
                tray,
                "/api/media/images",
                vec![
                    ("purpose", "message_image".to_owned()),
                    ("workspaceId", workspace_id.clone()),
                ],
                file,
                "Adding to the message".to_owned(),
                None,
                move |res| {
                    let parsed = res.and_then(|body| {
                        serde_json::from_str::<Uploaded>(&body)
                            .map(|u| (u.src, name.clone()))
                            .map_err(|e| e.to_string())
                    });
                    match &parsed {
                        Err(msg) if msg == "cancelled" => {}
                        Err(msg) => {
                            toasts.error(format!("Couldn't add {name}"), msg.clone());
                        }
                        Ok(_) => {}
                    }
                    on_file(index, parsed);
                },
            );
        }
    }
}

/// The tray: uploads of this tab with progress and cancel.
#[component]
pub fn UploadTrayView() -> impl IntoView {
    let tray = use_uploads();
    view! {
        <Show when=move || tray.items.with(|v| !v.is_empty())>
            <div class="pl-upload-tray" role="status" aria-live="polite" data-pl-layer="upload-tray">
                <div class="pl-upload-tray__head">
                    {move || {
                        let (n, busy) = tray.items.with(|v| {
                            (v.len(), v.iter().filter(|i| i.state == TrayState::Uploading).count())
                        });
                        if busy > 0 {
                            format!("Uploading {busy} of {n} file{}", if n == 1 { "" } else { "s" })
                        } else {
                            "Uploads".to_owned()
                        }
                    }}
                </div>
                <For each=move || tray.items.get() key=|i| (i.key, i.progress, format!("{:?}", i.state)) let:item>
                    {
                        let key = item.key;
                        let failed = match &item.state {
                            TrayState::Failed(m) => Some(m.clone()),
                            _ => None,
                        };
                        let done = item.state == TrayState::Done;
                        let uploading = item.state == TrayState::Uploading;
                        view! {
                            <div class="pl-upload-tray__item" data-state=if failed.is_some() { "failed" } else if done { "done" } else { "uploading" }>
                                <Icon
                                    icon=if failed.is_some() { IconName::InfoCircle } else if done { IconName::CheckCircle } else { IconName::FileBlank }
                                    size=IconSize::Lg
                                    color=if failed.is_some() { "alert" } else if done { "teal.500" } else { "fg.muted" }
                                />
                                <div class="pl-upload-tray__text">
                                    <p class="pl-upload-tray__name" title=item.name.clone()>{item.name.clone()}</p>
                                    {match failed.clone() {
                                        Some(m) => view! { <p class="pl-upload-tray__error">{m}</p> }.into_any(),
                                        None => view! {
                                            <p class="pl-upload-tray__target">{item.target.clone()}</p>
                                            <div class="pl-progress" role="progressbar" aria-valuenow=item.progress.to_string() aria-valuemin="0" aria-valuemax="100">
                                                <div class="pl-progress__range" style=format!("width:{}%", item.progress.max(3))></div>
                                            </div>
                                        }.into_any(),
                                    }}
                                </div>
                                <IconButton
                                    label=if uploading { "Cancel upload" } else { "Dismiss" }
                                    variant=ButtonVariant::Ghost
                                    size=ButtonSize::Sm
                                    on:click=move |_| {
                                        if uploading { tray.cancel(key) } else { tray.dismiss(key) }
                                    }
                                >
                                    <Icon icon=IconName::X inherit=true />
                                </IconButton>
                            </div>
                        }
                    }
                </For>
            </div>
        </Show>
    }
}
