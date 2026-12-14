//! File viewer: a full-screen dark modal that pages through a task's
//! attachments: files and link attachments.
//!
//! - Images: zoom (buttons, `+`/`-`/`0`, wheel, double-click), pan by dragging
//!   when zoomed, rotate (`r`), shown through their 1024 px thumbnail until
//!   zoomed past it.
//! - PDFs: the browser's PDF viewer (fetched as a blob so the server's
//!   `attachment` disposition doesn't force a download) with page navigation
//!   and "Open in new tab" for the full-page viewer.
//! - Text: as text. Links: their preview with "Open link".
//! - Header: download, open in new tab, copy link, add feedback (posts a comment
//!   on the task that references the file), delete (with Undo), close.
//! - Thumbnails along the bottom; ←/→ (and Home/End) to move, Escape to close.
//!
//! ```ignore
//! let viewer = use_file_viewer();           // provided once per page (idempotent)
//! viewer.show(ids, clicked_id);             // task file ids and/or link ids
//! view! { <FileViewerModal /> }             // render once near the root of the feature
//! ```

// Browser-only code is compiled out of the server build.
#![cfg_attr(not(feature = "hydrate"), allow(unused, dead_code))]

use std::{cell::RefCell, collections::HashMap};

use leptos::{ev, html, portal::Portal, prelude::*};
use serde::Deserialize;
use serde_json::json;

use crate::{
    components::ui::{
        Button, ButtonSize, ButtonVariant, Icon, IconButton, IconName, IconSize, Palette, Spinner,
        Tooltip, TooltipSize, use_toasts,
    },
    features::media::{
        download_url,
        store::{TaskLink, is_link_id},
        thumb, use_media,
    },
    realtime::request_id,
    state::{
        entities::{EntityState, TaskFile, parse_time},
        global::GlobalState,
    },
};

/// `FileTypeCode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileKind {
    Image,
    Pdf,
    Text,
}

thread_local! {
    static FILE_TYPE_CODES: RefCell<HashMap<String, FileKind>> = RefCell::new(HashMap::new());
}

/// Remember a `FileType`'s `typeCode` (from `fileType { typeCode }` in query results).
pub fn register_file_type(id: &str, type_code: &str) {
    let kind = match type_code {
        "IMAGE" => FileKind::Image,
        "PDF" => FileKind::Pdf,
        _ => FileKind::Text,
    };
    FILE_TYPE_CODES.with(|m| {
        m.borrow_mut().insert(id.to_owned(), kind);
    });
}

/// Kind from a MIME type or file name (uploads, unknown file types).
pub fn kind_from_name(name: &str) -> FileKind {
    let lower = name.to_ascii_lowercase();
    let lower = lower.split('?').next().unwrap_or_default();
    let ext = lower.rsplit('.').next().unwrap_or_default();
    match ext {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "bmp" | "avif" => FileKind::Image,
        "pdf" => FileKind::Pdf,
        _ => FileKind::Text,
    }
}

pub fn file_kind(f: &TaskFile) -> FileKind {
    FILE_TYPE_CODES
        .with(|m| m.borrow().get(&f.file_type_id).copied())
        .unwrap_or_else(|| kind_from_name(if f.src.is_empty() { &f.name } else { &f.src }))
}

/// Icon for a file kind.
pub fn file_icon(kind: FileKind) -> IconName {
    match kind {
        FileKind::Image => IconName::ImageAlt,
        FileKind::Pdf => IconName::OutlineFilePdf,
        FileKind::Text => IconName::OutlineFileText,
    }
}

/// Display name of a file kind ("Image", "PDF", …).
pub fn file_type_name(kind: FileKind) -> &'static str {
    match kind {
        FileKind::Image => "Image",
        FileKind::Pdf => "PDF",
        FileKind::Text => "Attachment",
    }
}

/// The last path segment of a seeded `name` like `/seed/files/sample.pdf`.
pub fn display_name(name: &str) -> String {
    name.rsplit('/').next().unwrap_or(name).to_owned()
}

/// Upload time of a file: "Nov 21, at 9:05 am".
pub fn format_created_at(s: &str) -> String {
    let Some(t) = parse_time(s) else {
        return String::new();
    };
    let local = crate::features::task_detail::time::to_local(t);
    let p = crate::components::ui::dates::date_prefs();
    format!(
        "{}, at {}",
        p.short_date(local.date()),
        p.time(local.time())
    )
}

/// Viewer state. `Copy`.
#[derive(Clone, Copy)]
pub struct FileViewer {
    pub open: RwSignal<bool>,
    pub ids: RwSignal<Vec<String>>,
    pub current: RwSignal<String>,
}

impl Default for FileViewer {
    fn default() -> Self {
        Self::new()
    }
}

impl FileViewer {
    /// A viewer not shared through context (e.g. the Files view's own).
    pub fn new() -> Self {
        Self {
            open: RwSignal::new(false),
            ids: RwSignal::new(Vec::new()),
            current: RwSignal::new(String::new()),
        }
    }

    pub fn show(&self, ids: Vec<String>, current: String) {
        self.ids.set(ids);
        self.current.set(current);
        self.open.set(true);
    }

    pub fn close(&self) {
        self.open.set(false);
    }

    fn step(&self, delta: isize) {
        let ids = self.ids.get_untracked();
        if ids.is_empty() {
            return;
        }
        let cur = self.current.get_untracked();
        let i = ids.iter().position(|x| *x == cur).unwrap_or(0) as isize;
        let n = ids.len() as isize;
        let next = (i + delta).rem_euclid(n) as usize;
        self.current.set(ids[next].clone());
    }

    fn jump(&self, last: bool) {
        let ids = self.ids.get_untracked();
        let pick = if last { ids.last() } else { ids.first() };
        if let Some(id) = pick {
            self.current.set(id.clone());
        }
    }

    /// Drop an id (deleted) and move to its neighbour, closing when empty.
    fn forget(&self, id: &str) {
        let ids = self.ids.get_untracked();
        let i = ids.iter().position(|x| x == id).unwrap_or(0);
        let rest: Vec<String> = ids.into_iter().filter(|x| x != id).collect();
        if rest.is_empty() {
            self.close();
        } else {
            self.current.set(rest[i.min(rest.len() - 1)].clone());
        }
        self.ids.set(rest);
    }
}

/// The viewer from context, providing it on first use.
pub fn use_file_viewer() -> FileViewer {
    use_context::<FileViewer>().unwrap_or_else(|| {
        let v = FileViewer::new();
        provide_context(v);
        v
    })
}

/// What the viewer shows for an id.
#[derive(Debug, Clone, PartialEq)]
enum Item {
    File(TaskFile),
    Link(TaskLink),
}

impl Item {
    fn name(&self) -> String {
        match self {
            Item::File(f) => display_name(&f.name),
            Item::Link(l) => l.title.clone(),
        }
    }
    fn created_at(&self) -> String {
        match self {
            Item::File(f) => f.created_at.clone(),
            Item::Link(l) => l.created_at.clone(),
        }
    }
    fn task_id(&self) -> String {
        match self {
            Item::File(f) => f.task_id.clone(),
            Item::Link(l) => l.task_id.clone(),
        }
    }
    fn is_image(&self) -> bool {
        matches!(self, Item::File(f) if file_kind(f) == FileKind::Image)
    }
}

/// Absolute URL of a same-origin path.
#[allow(unused_variables)]
fn absolute(path: &str) -> String {
    #[cfg(feature = "hydrate")]
    if path.starts_with('/') {
        return format!("{}{path}", window().location().origin().unwrap_or_default());
    }
    path.to_owned()
}

#[allow(unused_variables)]
fn open_tab(url: &str) {
    #[cfg(feature = "hydrate")]
    crate::features::media::js::pl_media_open(url);
}

/// Zoom/rotate/pan of the image on stage.
#[derive(Debug, Clone, Copy, PartialEq)]
struct View {
    zoom: f64,
    rotate: i32,
    x: f64,
    y: f64,
}

impl Default for View {
    fn default() -> Self {
        Self {
            zoom: 1.0,
            rotate: 0,
            x: 0.0,
            y: 0.0,
        }
    }
}

impl View {
    fn zoomed(self, z: f64) -> Self {
        let zoom = z.clamp(0.25, 8.0);
        if zoom <= 1.0 {
            Self {
                zoom,
                x: 0.0,
                y: 0.0,
                ..self
            }
        } else {
            Self { zoom, ..self }
        }
    }
}

#[component]
pub fn FileViewerModal(
    /// A viewer other than the one in context (e.g. the Files view's).
    #[prop(optional)]
    viewer: Option<FileViewer>,
) -> impl IntoView {
    let viewer = viewer.unwrap_or_else(use_file_viewer);
    let e = expect_context::<EntityState>();
    let media = use_media();
    let toasts = use_toasts();
    let item = Memo::new(move |_| {
        let id = viewer.current.get();
        if is_link_id(&id) {
            media.and_then(|m| m.links.get(&id)).map(Item::Link)
        } else {
            e.task_files.get(&id).map(Item::File)
        }
    });
    let view_state = RwSignal::new(View::default());
    let pdf_page = RwSignal::new(1u32);
    let feedback_open = RwSignal::new(false);
    // Reset per item.
    Effect::new(move |_| {
        viewer.current.track();
        view_state.set(View::default());
        pdf_page.set(1);
        feedback_open.set(false);
    });
    let zoom_by = move |f: f64| view_state.update(|v| *v = v.zoomed(v.zoom * f));

    let download = move || {
        if let Some(Item::File(f)) = item.get_untracked() {
            #[cfg(feature = "hydrate")]
            {
                use wasm_bindgen::JsCast;
                if let Ok(a) = document().create_element("a") {
                    let _ = a.set_attribute("href", &download_url(&f.src));
                    let _ = a.set_attribute("download", &display_name(&f.name));
                    if let Some(body) = document().body() {
                        let _ = body.append_child(&a);
                        if let Ok(el) = a.clone().dyn_into::<web_sys::HtmlElement>() {
                            el.click();
                        }
                        let _ = body.remove_child(&a);
                    }
                }
            }
            let _ = f;
        }
    };
    let open_new_tab = move || match item.get_untracked() {
        Some(Item::Link(l)) => open_tab(&l.url),
        Some(Item::File(f)) => match file_kind(&f) {
            FileKind::Image => open_tab(&f.src),
            kind => {
                // PDFs and text are served as attachments: open a blob instead.
                #[cfg(feature = "hydrate")]
                crate::features::editor::bindings::fetch_object_url(
                    &f.src,
                    if kind == FileKind::Pdf {
                        "application/pdf"
                    } else {
                        "text/plain;charset=utf-8"
                    },
                    |u| {
                        if !u.is_empty() {
                            open_tab(&u);
                        }
                    },
                );
                let _ = kind;
            }
        },
        None => {}
    };
    let copy_link = move || {
        let url = match item.get_untracked() {
            Some(Item::Link(l)) => l.url,
            Some(Item::File(f)) => absolute(&f.src),
            None => return,
        };
        #[cfg(feature = "hydrate")]
        crate::features::editor::bindings::copy_to_clipboard(&url, move |ok| {
            if ok {
                toasts.success(
                    "Link copied to your clipboard",
                    "Only members of this workspace can open it.",
                );
            } else {
                toasts.error("Couldn't copy the link", "");
            }
        });
        let _ = url;
    };
    let delete = move || match item.get_untracked() {
        Some(Item::Link(l)) => {
            let id = l.id.clone();
            crate::features::media::links::delete_link(l);
            viewer.forget(&id);
        }
        Some(Item::File(f)) => {
            let id = f.id.clone();
            delete_file(e, f);
            viewer.forget(&id);
        }
        None => {}
    };

    // Keyboard: navigation, zoom, rotate (not while typing feedback).
    let handle = StoredValue::new(None::<WindowListenerHandle>);
    Effect::new(move |_| {
        if viewer.open.get() {
            let h = window_event_listener(ev::keydown, move |ev| {
                let typing = ev
                    .target()
                    .and_then(|t| {
                        use wasm_bindgen::JsCast;
                        t.dyn_into::<web_sys::Element>().ok()
                    })
                    .is_some_and(|el| matches!(el.tag_name().as_str(), "TEXTAREA" | "INPUT"));
                if typing {
                    if ev.key() == "Escape" {
                        feedback_open.set(false);
                    }
                    return;
                }
                let image = item.get_untracked().is_some_and(|i| i.is_image());
                match ev.key().as_str() {
                    "Escape" => viewer.close(),
                    "ArrowRight" => viewer.step(1),
                    "ArrowLeft" => viewer.step(-1),
                    "Home" => viewer.jump(false),
                    "End" => viewer.jump(true),
                    "+" | "=" if image => zoom_by(1.25),
                    "-" | "_" if image => zoom_by(0.8),
                    "0" if image => view_state.set(View::default()),
                    "r" | "R" if image => view_state.update(|v| v.rotate = (v.rotate + 90) % 360),
                    _ => return,
                }
                ev.prevent_default();
            });
            handle.set_value(Some(h));
        } else if let Some(h) = handle.try_update_value(Option::take).flatten() {
            h.remove();
        }
    });
    on_cleanup(move || {
        if let Some(h) = handle.try_update_value(Option::take).flatten() {
            h.remove();
        }
    });

    let is_file = move || matches!(item.get(), Some(Item::File(_)));
    let is_image = move || item.get().is_some_and(|i| i.is_image());
    let is_pdf =
        move || matches!(item.get(), Some(Item::File(f)) if file_kind(&f) == FileKind::Pdf);

    view! {
        <Show when=move || viewer.open.get()>
            <Portal>
                <div class="pl-file-viewer pl-dark" role="dialog" aria-modal="true" aria-label="File viewer" data-pl-layer="file-viewer">
                    <div class="pl-file-viewer__header">
                        <div class="pl-file-viewer__titles">
                            <p class="pl-file-viewer__name">{move || item.get().map(|i| i.name()).unwrap_or_default()}</p>
                            <p class="pl-file-viewer__date">{move || item.get().map(|i| format_created_at(&i.created_at())).unwrap_or_default()}</p>
                        </div>
                        <div class="pl-file-viewer__actions">
                            <Show when=is_image>
                                <div class="pl-file-viewer__zoom" role="group" aria-label="Zoom">
                                    <ViewerTool label="Zoom out (−)" on_click=Callback::new(move |_| zoom_by(0.8))>
                                        <ToolSvg d="M5 11h12" />
                                    </ViewerTool>
                                    <button type="button" class="pl-file-viewer__zoom-level" title="Fit (0)" on:click=move |_| view_state.set(View::default())>
                                        {move || format!("{}%", (view_state.get().zoom * 100.0).round())}
                                    </button>
                                    <ViewerTool label="Zoom in (+)" on_click=Callback::new(move |_| zoom_by(1.25))>
                                        <ToolSvg d="M5 11h12M11 5v12" />
                                    </ViewerTool>
                                    <ViewerTool label="Rotate (R)" on_click=Callback::new(move |_| view_state.update(|v| v.rotate = (v.rotate + 90) % 360))>
                                        <ToolSvg d="M19 12a7 7 0 1 1-2.05-4.95M19 4v4h-4" />
                                    </ViewerTool>
                                </div>
                            </Show>
                            <Show when=is_pdf>
                                <div class="pl-file-viewer__zoom" role="group" aria-label="Pages">
                                    <ViewerTool label="Previous page" on_click=Callback::new(move |_| pdf_page.update(|p| *p = (*p).saturating_sub(1).max(1)))>
                                        <Icon icon=IconName::ChevronLeft inherit=true />
                                    </ViewerTool>
                                    <label class="pl-file-viewer__page">
                                        "Page "
                                        <input
                                            type="number"
                                            min="1"
                                            prop:value=move || pdf_page.get().to_string()
                                            on:change=move |ev| {
                                                if let Ok(n) = event_target_value(&ev).parse::<u32>() {
                                                    pdf_page.set(n.max(1));
                                                }
                                            }
                                        />
                                    </label>
                                    <ViewerTool label="Next page" on_click=Callback::new(move |_| pdf_page.update(|p| *p += 1))>
                                        <Icon icon=IconName::ChevronRight inherit=true />
                                    </ViewerTool>
                                </div>
                            </Show>
                            <Show when=is_file>
                                <Button variant=ButtonVariant::Ghost light_bg=true on:click=move |_| download()>
                                    <Icon icon=IconName::Download inherit=true />
                                    "Download"
                                </Button>
                            </Show>
                            <ViewerTool label="Open in new tab" on_click=Callback::new(move |_| open_new_tab())>
                                <Icon icon=IconName::LinkExternal inherit=true />
                            </ViewerTool>
                            <ViewerTool label="Copy link" on_click=Callback::new(move |_| copy_link())>
                                <Icon icon=IconName::Link inherit=true />
                            </ViewerTool>
                            <Button variant=ButtonVariant::Ghost light_bg=true on:click=move |_| feedback_open.update(|o| *o = !*o)>
                                <Icon icon=IconName::CommentDots inherit=true />
                                "Add Feedback"
                            </Button>
                            <ViewerTool label="Delete" on_click=Callback::new(move |_| delete())>
                                <Icon icon=IconName::Trash inherit=true />
                            </ViewerTool>
                        </div>
                        <div class="pl-file-viewer__close">
                            <IconButton label="Close viewer (Esc)" variant=ButtonVariant::Ghost light=true on:click=move |_| viewer.close()>
                                <Icon icon=IconName::X size=IconSize::Lg inherit=true />
                            </IconButton>
                        </div>
                    </div>
                    <Show when=move || feedback_open.get()>
                        <Feedback item=item open=feedback_open />
                    </Show>
                    <div class="pl-file-viewer__body">
                        <button
                            type="button"
                            class="pl-file-viewer__chevron pl-file-viewer__chevron--left"
                            aria-label="Previous file (←)"
                            on:click=move |_| viewer.step(-1)
                        >
                            <Icon icon=IconName::ChevronLeft size=IconSize::Xl2 inherit=true />
                        </button>
                        <div class="pl-file-viewer__stage">
                            {move || item.get().map(|i| match i {
                                Item::File(f) => view! { <Preview file=f view=view_state page=pdf_page /> }.into_any(),
                                Item::Link(l) => view! { <LinkPreview link=l /> }.into_any(),
                            })}
                        </div>
                        <button
                            type="button"
                            class="pl-file-viewer__chevron pl-file-viewer__chevron--right"
                            aria-label="Next file (→)"
                            on:click=move |_| viewer.step(1)
                        >
                            <Icon icon=IconName::ChevronRight size=IconSize::Xl2 inherit=true />
                        </button>
                    </div>
                    <div class="pl-file-viewer__thumbs">
                        <For each=move || viewer.ids.get() key=|id| id.clone() let:id>
                            {
                                let tid = StoredValue::new(id.clone());
                                let thumb_item = move || {
                                    let id = tid.get_value();
                                    if is_link_id(&id) {
                                        media.and_then(|m| m.links.get(&id)).map(Item::Link)
                                    } else {
                                        e.task_files.get(&id).map(Item::File)
                                    }
                                };
                                let sel_id = id.clone();
                                let click_id = id.clone();
                                view! {
                                    <button
                                        type="button"
                                        class="pl-file-viewer__thumb"
                                        title=move || thumb_item().map(|i| i.name()).unwrap_or_default()
                                        data-selected=move || (viewer.current.get() == sel_id).then_some("")
                                        on:click=move |_| viewer.current.set(click_id.clone())
                                    >
                                        {move || {
                                            thumb_item().map(|i| match i {
                                                Item::File(f) => match file_kind(&f) {
                                                    FileKind::Image => view! { <img src=thumb(&f.src, 64) alt="" /> }.into_any(),
                                                    k => view! { <Icon icon=file_icon(k) color="teal.500" /> }.into_any(),
                                                },
                                                Item::Link(l) => match l.image_src.or(l.favicon_src) {
                                                    Some(src) => view! { <img src=thumb(&src, 64) alt="" /> }.into_any(),
                                                    None => view! { <Icon icon=IconName::Link color="teal.500" /> }.into_any(),
                                                },
                                            })
                                        }}
                                    </button>
                                }
                            }
                        </For>
                    </div>
                </div>
            </Portal>
        </Show>
    }
}

/// An icon button in the viewer's header, with a tooltip.
#[component]
fn ViewerTool(
    #[prop(into)] label: String,
    on_click: Callback<()>,
    children: Children,
) -> impl IntoView {
    view! {
        <Tooltip content=label.clone() size=TooltipSize::Sm open_delay=300>
            <IconButton label=label.clone() variant=ButtonVariant::Ghost light=true on:click=move |_| on_click.run(())>
                {children()}
            </IconButton>
        </Tooltip>
    }
}

/// A small stroked icon (zoom, rotate) not in the icon set.
#[component]
fn ToolSvg(d: &'static str) -> impl IntoView {
    view! {
        <svg class="pl-file-viewer__svg" viewBox="0 0 22 22" width="20" height="20" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
            <path d=d />
        </svg>
    }
}

/// Delete a task file from the viewer (outside the task detail's commands):
/// `deleteTaskFile` with Undo (`undeleteTaskFile`).
#[allow(unused_variables)]
fn delete_file(e: EntityState, f: TaskFile) {
    #[cfg(feature = "hydrate")]
    {
        use crate::features::task_detail::graphql as gq;
        let toasts = use_toasts();
        let ws = use_context::<GlobalState>()
            .and_then(|g| untrack(|| g.workspace_id()))
            .unwrap_or_default();
        let rid = request_id();
        e.task_files.remove(&f.id);
        leptos::task::spawn_local(async move {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct D {
                delete_task_file: TaskFile,
            }
            let res = crate::api::gql::<D>(
                gq::DELETE_TASK_FILE,
                json!({ "input": { "id": f.id, "workspaceId": ws, "requestId": rid } }),
            )
            .await;
            match res {
                Ok(d) => {
                    let gone = d.delete_task_file;
                    let name = display_name(&gone.name);
                    toasts.undo(format!("{name} is deleted from this task"), move || {
                        let g = gone.clone();
                        let (ws, rid) = (ws.clone(), rid.clone());
                        leptos::task::spawn_local(async move {
                            let input = json!({ "input": {
                                "id": g.id, "name": g.name, "src": g.src, "taskId": g.task_id,
                                "projectId": g.project_id, "taskFeedId": g.task_feed_id,
                                "fileTypeId": g.file_type_id, "attached": g.attached,
                                "createdAt": g.created_at, "updatedAt": g.updated_at,
                                "workspaceId": ws, "requestId": rid,
                            } });
                            if crate::api::gql::<serde_json::Value>(gq::UNDELETE_TASK_FILE, input)
                                .await
                                .is_ok()
                            {
                                e.task_files.upsert(g);
                            }
                        });
                    });
                }
                Err(err) => {
                    e.task_files.upsert(f);
                    toasts.error(
                        "Couldn't delete the file",
                        crate::api::handle_error(err).to_string(),
                    );
                }
            }
        });
    }
}

/// "Add Feedback": a comment on the task about this file (images are quoted
/// inline).
#[component]
fn Feedback(item: Memo<Option<Item>>, open: RwSignal<bool>) -> impl IntoView {
    let text = RwSignal::new(String::new());
    let busy = RwSignal::new(false);
    let area = NodeRef::<html::Textarea>::new();
    let toasts = use_toasts();
    let g = use_context::<GlobalState>();
    let e = use_context::<EntityState>();
    Effect::new(move |_| {
        if let Some(el) = area.get() {
            let _ = el.focus();
        }
    });
    let post = move || {
        let body = text.get_untracked().trim().to_owned();
        let Some(it) = item.get_untracked() else {
            return;
        };
        if body.is_empty() || busy.get_untracked() {
            return;
        }
        busy.set(true);
        let name = it.name();
        let mut content = vec![json!({ "type": "paragraph", "content": [
            { "type": "text", "text": "Feedback on " },
            { "type": "text", "text": name, "marks": [{ "type": "bold" }] },
            { "type": "text", "text": ": " },
            { "type": "text", "text": body },
        ] })];
        match &it {
            Item::File(f) if it.is_image() => content.push(json!({ "type": "paragraph", "content": [
                { "type": "image", "attrs": { "src": f.src, "fileId": f.id, "alt": display_name(&f.name) } }
            ] })),
            Item::Link(l) => content.push(json!({ "type": "paragraph", "content": [
                { "type": "text", "text": l.url, "marks": [{ "type": "link", "attrs": { "href": l.url } }] }
            ] })),
            _ => {}
        }
        let input = json!({ "input": {
            "taskId": it.task_id(),
            "teammateId": g.and_then(|g| untrack(|| g.me_id())).unwrap_or_default(),
            "description": { "type": "doc", "content": content },
            "workspaceId": g.and_then(|g| untrack(|| g.workspace_id())).unwrap_or_default(),
            "requestId": request_id(),
        } });
        #[cfg(feature = "hydrate")]
        leptos::task::spawn_local(async move {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct D {
                create_task_feed: crate::state::entities::TaskFeed,
            }
            match crate::api::gql::<D>(
                crate::features::task_detail::graphql::CREATE_TASK_FEED,
                input,
            )
            .await
            {
                Ok(d) => {
                    if let Some(e) = e {
                        e.task_feeds.upsert(d.create_task_feed);
                    }
                    text.try_set(String::new());
                    open.try_set(false);
                    toasts.success("Feedback posted", "It's a comment on the task.");
                }
                Err(err) => {
                    toasts.error(
                        "Couldn't post the feedback",
                        crate::api::handle_error(err).to_string(),
                    );
                }
            }
            busy.try_set(false);
        });
        #[cfg(not(feature = "hydrate"))]
        let _ = (input, e);
    };
    view! {
        <div class="pl-file-viewer__feedback">
            <textarea
                node_ref=area
                class="pl-file-viewer__feedback-input"
                rows="3"
                placeholder="What do you think? Your feedback is posted as a comment on the task."
                prop:value=move || text.get()
                on:input=move |ev| text.set(event_target_value(&ev))
                on:keydown=move |ev| {
                    if ev.key() == "Enter" && (ev.meta_key() || ev.ctrl_key()) {
                        ev.prevent_default();
                        post();
                    }
                }
            ></textarea>
            <div class="pl-file-viewer__feedback-actions">
                <Button variant=ButtonVariant::Ghost light_bg=true size=ButtonSize::Sm on:click=move |_| open.set(false)>"Cancel"</Button>
                <Button
                    palette=Palette::Teal
                    size=ButtonSize::Sm
                    loading=busy
                    disabled=Signal::derive(move || text.with(|t| t.trim().is_empty()))
                    on:click=move |_| post()
                >
                    "Post feedback"
                </Button>
            </div>
        </div>
    }
}

#[component]
fn Preview(file: TaskFile, view: RwSignal<View>, page: RwSignal<u32>) -> impl IntoView {
    match file_kind(&file) {
        FileKind::Image => {
            view! { <ZoomImage src=file.src.clone() name=display_name(&file.name) view=view /> }
                .into_any()
        }
        FileKind::Pdf => view! { <PdfPreview src=file.src.clone() page=page /> }.into_any(),
        FileKind::Text => {
            view! { <TextPreview src=file.src.clone() name=display_name(&file.name) /> }.into_any()
        }
    }
}

/// An image with zoom, pan and rotation. Shows the 1024 px thumbnail until
/// zoomed in, then the original.
#[component]
fn ZoomImage(src: String, name: String, view: RwSignal<View>) -> impl IntoView {
    let drag = StoredValue::new(None::<(f64, f64, f64, f64)>);
    let full = src.clone();
    let shown = move || {
        if view.get().zoom > 1.0 {
            full.clone()
        } else {
            thumb(&src, 1024)
        }
    };
    view! {
        <div
            class="pl-file-viewer__zoomer"
            data-zoomed=move || (view.get().zoom > 1.0).then_some("")
            on:wheel=move |ev: ev::WheelEvent| {
                ev.prevent_default();
                let f = if ev.delta_y() < 0.0 { 1.1 } else { 1.0 / 1.1 };
                view.update(|v| *v = v.zoomed(v.zoom * f));
            }
            on:dblclick=move |_| view.update(|v| *v = if v.zoom > 1.0 { View { rotate: v.rotate, ..View::default() } } else { v.zoomed(2.0) })
            on:pointerdown=move |ev: ev::PointerEvent| {
                let v = view.get_untracked();
                if v.zoom <= 1.0 {
                    return;
                }
                ev.prevent_default();
                drag.set_value(Some((f64::from(ev.client_x()), f64::from(ev.client_y()), v.x, v.y)));
                #[cfg(feature = "hydrate")]
                {
                    use wasm_bindgen::JsCast;
                    if let Some(el) = ev.current_target().and_then(|t| t.dyn_into::<web_sys::Element>().ok()) {
                        let _ = el.set_pointer_capture(ev.pointer_id());
                    }
                }
            }
            on:pointermove=move |ev: ev::PointerEvent| {
                if let Some((sx, sy, x, y)) = drag.get_value() {
                    let (dx, dy) = (f64::from(ev.client_x()) - sx, f64::from(ev.client_y()) - sy);
                    view.update(|v| {
                        v.x = x + dx;
                        v.y = y + dy;
                    });
                }
            }
            on:pointerup=move |_| drag.set_value(None)
            on:pointercancel=move |_| drag.set_value(None)
        >
            <img
                class="pl-file-viewer__image"
                src=shown
                alt=name
                draggable="false"
                style=move || {
                    let v = view.get();
                    format!("transform:translate({}px,{}px) scale({}) rotate({}deg)", v.x, v.y, v.zoom, v.rotate)
                }
            />
        </div>
    }
}

/// A link attachment: preview image, title, description, "Open link".
#[component]
fn LinkPreview(link: TaskLink) -> impl IntoView {
    let url = link.url.clone();
    view! {
        <div class="pl-file-viewer__link">
            {link.image_src.clone().map(|s| view! { <img class="pl-file-viewer__link-image" src=thumb(&s, 1024) alt="" /> })}
            <div class="pl-file-viewer__link-text">
                <p class="pl-file-viewer__link-site">
                    {link.favicon_src.clone().map(|f| view! { <img src=f alt="" width="16" height="16" /> })}
                    {crate::features::media::links::provider_label(&link)}
                </p>
                <p class="pl-file-viewer__link-title">{link.title.clone()}</p>
                {(!link.description.is_empty()).then(|| view! { <p class="pl-file-viewer__link-desc">{link.description.clone()}</p> })}
                <p class="pl-file-viewer__link-url">{link.url.clone()}</p>
                <Button palette=Palette::Teal on:click=move |_| open_tab(&url)>
                    <Icon icon=IconName::LinkExternal inherit=true />
                    "Open link"
                </Button>
            </div>
        </div>
    }
}

#[component]
fn PdfPreview(src: String, page: RwSignal<u32>) -> impl IntoView {
    let url = RwSignal::new(None::<String>);
    #[cfg(feature = "hydrate")]
    {
        let s = src.clone();
        crate::features::editor::bindings::fetch_object_url(&s, "application/pdf", move |u| {
            url.try_set(Some(u));
        });
        on_cleanup(move || {
            if let Some(Some(u)) = url.try_get_untracked()
                && !u.is_empty()
            {
                crate::features::editor::bindings::pl_revoke_object_url(&u);
            }
        });
    }
    let _ = &src;
    view! {
        {move || match url.get() {
            None => view! { <Spinner /> }.into_any(),
            Some(u) if u.is_empty() => view! { <NoPreview name="This PDF couldn't be loaded".to_owned() /> }.into_any(),
            // Changing the fragment makes the browser's viewer jump to the page.
            Some(u) => view! { <iframe class="pl-file-viewer__pdf" src=move || format!("{u}#page={}", page.get()) title="PDF preview"></iframe> }.into_any(),
        }}
    }
}

#[component]
fn TextPreview(src: String, name: String) -> impl IntoView {
    let text = RwSignal::new(None::<(String, bool)>);
    #[cfg(feature = "hydrate")]
    crate::features::editor::bindings::fetch_text(&src, move |t, ok| {
        text.try_set(Some((t, ok)));
    });
    let _ = &src;
    view! {
        {move || match text.get() {
            None => view! { <Spinner /> }.into_any(),
            Some((_, false)) => view! { <NoPreview name=name.clone() /> }.into_any(),
            Some((t, true)) => view! { <pre class="pl-file-viewer__text">{t}</pre> }.into_any(),
        }}
    }
}

#[component]
fn NoPreview(name: String) -> impl IntoView {
    view! {
        <div class="pl-file-viewer__none">
            <Icon icon=IconName::FileBlank size=IconSize::Xl3 inherit=true />
            <p class="pl-file-viewer__none-title">"We're not able to preview this file"</p>
            <p class="pl-file-viewer__none-name">{name}</p>
        </div>
    }
}
