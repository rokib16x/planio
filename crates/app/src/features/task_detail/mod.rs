//! Task detail: the drawer (`…/task/:taskId` over My Tasks
//! and project lists), the modal (home; also "Full screen") and the side panel
//! (inbox). Header actions, the form (name, assignee, due date, projects, priority,
//! tags, description, subtasks, attachments), the feed (stories, comments) and the
//! footer (comment composer, collaborators).
//!
//! Data: the `Task` query loads the task (SSR, then hydrated) and is normalized
//! into the shared stores (`state::entities`), so lists and the drawer stay in
//! sync. Edits are optimistic ([`data::Cmd`]); live updates come from
//! [`live::use_task_detail_subscriptions`].

pub mod attachments;
pub mod data;
pub mod feed;
pub mod footer;
pub mod form;
pub mod graphql;
pub mod header;
pub mod live;
pub mod search;
pub mod time;

use leptos::{ev, html, prelude::*};
use serde::Deserialize;
use serde_json::json;
use wasm_bindgen::JsCast;

use self::{
    attachments::Upload,
    data::{Cmd, fetch_task, put_task},
    footer::Footer,
    form::Form,
    header::Header,
    live::{FileSubscriptions, use_task_detail_subscriptions},
};
use crate::{
    api::{Connection, gql},
    components::ui::{Button, ButtonSize, ButtonVariant, Icon, IconName, Skeleton},
    features::file_viewer::{FileViewerModal, use_file_viewer},
    state::entities::DeletedTask,
};

/// How the task detail is presented.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Drawer: a 42rem panel on the right, below the header (lists, boards).
    Drawer,
    /// Modal: centered dialog (home, calendar, files).
    Modal,
    /// Side panel: the inbox's right column.
    Side,
}

/// Shared state of one open task detail. `Copy`.
#[derive(Clone, Copy)]
pub struct Ctx {
    pub task_id: Signal<String>,
    pub feed_id: Signal<Option<String>>,
    /// The route the detail sits on, without `/task/...` (e.g. `/my_tasks`, `/projects/1`, ``).
    pub base: Signal<String>,
    pub body_ref: NodeRef<html::Div>,
    pub projects_input: RwSignal<bool>,
    pub tags_input: RwSignal<bool>,
    pub expanded: RwSignal<bool>,
    pub mode: StoredValue<Mode>,
    pub close: Callback<()>,
    /// Stories that exist only to hold files still being uploaded / composed.
    pub hidden_feeds: RwSignal<Vec<String>>,
    /// Uploads started from the header / attachment box.
    pub uploads: RwSignal<Vec<Upload>>,
    navigate: Callback<String>,
    e: crate::state::entities::EntityState,
}

impl Ctx {
    /// The task's first project (uploads are filed under it).
    pub fn first_project_id(&self) -> String {
        let id = self.task_id.get_untracked();
        let e = self.e;
        untrack(|| {
            e.project_tasks
                .all()
                .into_iter()
                .find(|p| p.task_id == id)
                .map(|p| p.project_id)
        })
        .unwrap_or_default()
    }

    pub fn task_path(&self, task_id: &str, feed_id: Option<&str>) -> String {
        let base = self.base.get_untracked();
        match feed_id {
            Some(f) => format!("{base}/task/{task_id}/feed/{f}"),
            None => format!("{base}/task/{task_id}"),
        }
    }

    /// Absolute URL (for "Copy link").
    pub fn task_url(&self, task_id: &str, feed_id: Option<&str>) -> String {
        let origin = {
            #[cfg(feature = "hydrate")]
            {
                window().location().origin().unwrap_or_default()
            }
            #[cfg(not(feature = "hydrate"))]
            {
                String::new()
            }
        };
        format!("{origin}{}", self.task_path(task_id, feed_id))
    }

    /// Open another task in the same detail.
    pub fn open_task(&self, task_id: &str) {
        self.navigate.run(self.task_path(task_id, None));
    }

    /// Ids of the task's attached files, oldest first.
    pub fn task_file_ids(&self) -> Vec<String> {
        let id = self.task_id.get();
        let e = self.e;
        let mut v: Vec<_> = e
            .task_files
            .all()
            .into_iter()
            .filter(|f| f.task_id == id)
            .collect();
        v.sort_by(|a, b| a.created_at.cmp(&b.created_at));
        v.into_iter().map(|f| f.id).collect()
    }

    /// Scroll the body so that the element `id` is in view.
    #[allow(unused_variables)]
    pub fn scroll_to(&self, id: &str) {
        let body = self.body_ref;
        let id = id.to_owned();
        set_timeout(
            move || {
                if let (Some(b), Some(el)) =
                    (body.get_untracked(), document().get_element_by_id(&id))
                    && let Ok(el) = el.dyn_into::<web_sys::HtmlElement>()
                {
                    b.set_scroll_top((el.offset_top() - 72 - 57).max(0));
                }
            },
            std::time::Duration::from_millis(50),
        );
    }

    pub fn scroll_to_bottom(&self) {
        let body = self.body_ref;
        set_timeout(
            move || {
                if let Some(b) = body.get_untracked() {
                    b.set_scroll_top(b.scroll_height());
                }
            },
            std::time::Duration::from_millis(50),
        );
    }
}

/// Close when a pointerdown lands outside `target` and outside overlay layers
/// (menus, popovers, tooltips, dialogs, editor menus).
pub fn use_click_outside<E>(target: NodeRef<E>, on_outside: impl Fn() + Clone + 'static)
where
    E: leptos::html::ElementType,
    E::Output: JsCast + Clone + 'static,
{
    use_click_outside_except(target, "", on_outside);
}

/// [`use_click_outside`] that also ignores elements matching `extra` (a selector).
pub fn use_click_outside_except<E>(
    target: NodeRef<E>,
    extra: &'static str,
    on_outside: impl Fn() + Clone + 'static,
) where
    E: leptos::html::ElementType,
    E::Output: JsCast + Clone + 'static,
{
    let handle = StoredValue::new(None::<WindowListenerHandle>);
    Effect::new(move |_| {
        let on_outside = on_outside.clone();
        let h = window_event_listener(ev::pointerdown, move |e| {
            let Some(t) = e
                .target()
                .and_then(|t| t.dyn_into::<web_sys::Element>().ok())
            else {
                return;
            };
            if !t.is_connected() {
                return;
            }
            let inside = target
                .get_untracked()
                .map(|el| {
                    el.unchecked_ref::<web_sys::Element>()
                        .contains(Some(t.unchecked_ref()))
                })
                .unwrap_or(true);
            if inside {
                return;
            }
            let layers = "[data-pl-layer], .pl-editor-menu, .pl-editor-hovercard, .pl-toaster, .pl-file-viewer";
            if t.closest(layers).ok().flatten().is_some() {
                return;
            }
            if !extra.is_empty() && t.closest(extra).ok().flatten().is_some() {
                return;
            }
            on_outside();
        });
        if let Some(old) = handle.try_update_value(|v| v.replace(h)).flatten() {
            old.remove();
        }
    });
    on_cleanup(move || {
        if let Some(h) = handle.try_update_value(Option::take).flatten() {
            h.remove();
        }
    });
}

const DELETED_TASKS: &str = "query DeletedTasks($where: DeletedTaskWhereInput) {
  deletedTasks(where: $where) {
    edges {
      node {
        id
        taskId
        workspaceId
        createdAt
        updatedAt
      }
    }
  }
}";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DeletedTasksData {
    deleted_tasks: Connection<DeletedTask>,
}

/// The task detail for `task_id`. `on_close` returns to the underlying view.
#[component]
pub fn TaskDetailView(
    #[prop(into)] task_id: Signal<String>,
    #[prop(into)] feed_id: Signal<Option<String>>,
    #[prop(into)] base: Signal<String>,
    mode: Mode,
    on_close: Callback<()>,
    on_navigate: Callback<String>,
) -> impl IntoView {
    let cmd = Cmd::new();
    provide_context(cmd);
    let viewer = use_file_viewer();
    use_task_detail_subscriptions(cmd);
    let expanded = RwSignal::new(false);

    let panel = NodeRef::<html::Div>::new();
    // Files dropped or pasted anywhere on the detail are attached to the task
    // (images dropped/pasted into an editor are taken by the editor first).
    let file_drop = crate::features::media::drop::DropTarget::new();
    let attach_files = move |files: Vec<wasm_bindgen::JsValue>| {
        if !files.is_empty() {
            crate::features::media::uploads::attach_files_to_task(
                task_id.get_untracked(),
                files,
                |_, _| {},
            );
        }
    };
    if mode == Mode::Drawer {
        use_click_outside_except(
            panel,
            "[data-task-list], .pl-task-view, .pl-page__body",
            move || {
                if !viewer.open.get_untracked() {
                    on_close.run(());
                }
            },
        );
    }
    if mode == Mode::Modal {
        let h = StoredValue::new(None::<WindowListenerHandle>);
        Effect::new(move |_| {
            let l = window_event_listener(ev::keydown, move |e| {
                if e.key() == "Escape" && !viewer.open.get_untracked() && !e.default_prevented() {
                    on_close.run(());
                }
            });
            h.set_value(Some(l));
        });
        on_cleanup(move || {
            if let Some(l) = h.try_update_value(Option::take).flatten() {
                l.remove();
            }
        });
    }

    let panel_class = move || match (mode, expanded.get()) {
        (_, true) => "pl-td-panel pl-td-panel--expanded",
        (Mode::Drawer, _) => "pl-td-panel pl-td-panel--drawer",
        (Mode::Side, _) => "pl-td-panel pl-td-panel--side",
        (Mode::Modal, _) => "pl-td-panel pl-td-panel--modal",
    };
    // One pane per task id: opening another task builds a fresh pane (no DOM reuse
    // across tasks), so editors and other DOM-bound pieces start clean.
    view! {
        <Show when=move || mode == Mode::Modal || expanded.get()>
            <div class="pl-td-backdrop" on:click=move |_| on_close.run(())></div>
        </Show>
        <div
            class="pl-td-root"
            data-mode=match mode {
                Mode::Drawer => "drawer",
                Mode::Modal => "modal",
                Mode::Side => "side",
            }
            data-expanded=move || expanded.get().then_some("")
        >
            <div
                node_ref=panel
                class=panel_class
                role="dialog"
                aria-label="Task detail"
                data-testid="TaskDetail"
                data-file-drop=move || file_drop.active.get().then_some("")
                on:dragenter=move |ev| file_drop.enter(&ev)
                on:dragover=move |ev| file_drop.over(&ev)
                on:dragleave=move |ev| file_drop.leave(&ev)
                on:drop=move |ev| attach_files(file_drop.drop(&ev))
                on:paste=move |ev| attach_files(crate::features::media::drop::pasted_files(&ev))
            >
                <crate::features::media::drop::DropOverlay target=file_drop label="Drop files to attach them to this task" />
                <For each=move || [task_id.get()] key=|id| id.clone() let:id>
                    <TaskPane
                        task_id=id
                        feed_id=feed_id
                        base=base
                        mode=mode
                        expanded=expanded
                        on_close=on_close
                        on_navigate=on_navigate
                    />
                </For>
            </div>
        </div>
        <FileViewerModal />
    }
}

/// The detail of one task (header, body, footer).
#[component]
fn TaskPane(
    task_id: String,
    feed_id: Signal<Option<String>>,
    base: Signal<String>,
    mode: Mode,
    expanded: RwSignal<bool>,
    on_close: Callback<()>,
    on_navigate: Callback<String>,
) -> impl IntoView {
    let cmd = expect_context::<Cmd>();
    let ctx = Ctx {
        task_id: Signal::stored(task_id.clone()),
        feed_id,
        base,
        body_ref: NodeRef::new(),
        projects_input: RwSignal::new(false),
        tags_input: RwSignal::new(false),
        expanded,
        mode: StoredValue::new(mode),
        close: on_close,
        hidden_feeds: RwSignal::new(Vec::new()),
        uploads: RwSignal::new(Vec::new()),
        navigate: on_navigate,
        e: cmd.e,
    };
    provide_context(ctx);
    // Images pasted or dropped into the description and comments become
    // attachments of this task; its link attachments are loaded too.
    provide_context(crate::features::editor::InlineImages::Task(ctx.task_id));
    crate::features::media::links::load_task_links(task_id.clone());

    // Whether the task is deleted (for the banner).
    {
        let id = task_id.clone();
        Effect::new(move |_| {
            if id.is_empty() {
                return;
            }
            let e = cmd.e;
            let id = id.clone();
            leptos::task::spawn_local(async move {
                if let Ok(d) =
                    gql::<DeletedTasksData>(DELETED_TASKS, json!({ "where": { "taskID": id } }))
                        .await
                {
                    e.deleted_tasks.upsert_many(d.deleted_tasks.into_nodes());
                }
            });
        });
    }

    let task = Resource::new(move || task_id.clone(), fetch_task);
    view! {
        <Suspense fallback=|| view! { <Loading /> }>
            {move || Suspend::new(async move {
                match task.await {
                    Ok(Some(t)) => {
                        untrack(|| put_task(&cmd.e, &cmd.g, &t, true));
                        view! {
                            <Header loading=false />
                            <div class="pl-td-separator"></div>
                            <div class="pl-td-body" node_ref=ctx.body_ref>
                                <Info />
                                <Form />
                            </div>
                            <Footer />
                            <FileSubscriptions task_id=ctx.task_id />
                        }
                            .into_any()
                    }
                    Ok(None) => view! { <Missing text="This task doesn't exist or you don't have access to it." /> }.into_any(),
                    Err(e) => view! { <Missing text=format!("Couldn't load the task: {e}") /> }.into_any(),
                }
            })}
        </Suspense>
    }
}

#[component]
fn Loading() -> impl IntoView {
    view! {
        <Header loading=true />
        <div class="pl-td-separator"></div>
        <div class="pl-td-body">
            <Skeleton h="44px" />
            <div class="pl-td-skeleton-lines">
                <Skeleton h="16px" w="60%" class="pl-td-skeleton-line" />
                <Skeleton h="16px" w="50%" class="pl-td-skeleton-line" />
                <Skeleton h="16px" w="40%" class="pl-td-skeleton-line" />
                <Skeleton h="16px" w="45%" class="pl-td-skeleton-line" />
            </div>
        </div>
        <div class="pl-td-footer">
            <div class="pl-td-skeleton-row">
                <Skeleton w="24px" h="24px" circle=true />
                <Skeleton h="36px" class="pl-flex-1" style="margin-left:var(--spacing-2)" />
            </div>
            <div class="pl-td-skeleton-row" style="margin-left:var(--spacing-8);margin-top:var(--spacing-4)">
                <Skeleton h="36px" class="pl-flex-1" />
            </div>
        </div>
    }
}

#[component]
fn Missing(#[prop(into)] text: String) -> impl IntoView {
    let ctx = expect_context::<Ctx>();
    view! {
        <div class="pl-td-header">
            <div class="pl-td-header__left"></div>
            <button type="button" class="pl-button pl-icon-button pl-button--ghost pl-button--sm" aria-label="Close button" on:click=move |_| ctx.close.run(())>
                <Icon icon=IconName::X color="fg.muted" />
            </button>
        </div>
        <div class="pl-td-missing">{text}</div>
    }
}

/// Deleted banner or the visibility note.
#[component]
fn Info() -> impl IntoView {
    let ctx = expect_context::<Ctx>();
    let cmd = expect_context::<Cmd>();
    let deleted = Memo::new(move |_| {
        let id = ctx.task_id.get();
        cmd.e.deleted_tasks.all().iter().any(|d| d.task_id == id)
    });
    view! {
        {move || {
            if deleted.get() {
                view! {
                    <div class="pl-td-info pl-td-info--deleted">
                        <Icon icon=IconName::Trash color="alert" />
                        <span class="pl-td-info__text">"This task is deleted"</span>
                        <Button
                            variant=ButtonVariant::Outline
                            size=ButtonSize::Xs
                            class="pl-td-info__undelete"
                            on:click=move |_| cmd.undelete_task(&ctx.task_id.get_untracked())
                        >
                            "Undelete"
                        </Button>
                    </div>
                }
                    .into_any()
            } else {
                view! {
                    <div class="pl-td-info">
                        <Icon icon=IconName::LockAlt color="fg.muted" />
                        <span class="pl-td-info__text">
                            "This task is visible to its collaborators and members to My workspace"
                        </span>
                    </div>
                }
                    .into_any()
            }
        }}
    }
}
