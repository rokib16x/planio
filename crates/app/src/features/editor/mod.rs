//! Rich text editing (task descriptions and comments) on ProseMirror.
//!
//! [`Editor`] wraps the vendored ProseMirror adapter
//! (`public/vendor/prosemirror/planio-editor.js`). It is SSR-safe: the server renders
//! the document's read-only HTML ([`render::doc_to_html`]); after hydration the
//! browser loads the adapter (dynamic `import()`, once) and mounts ProseMirror in
//! place. Edits are reported through `on_change` after a 500 ms debounce (flushed on
//! blur/unmount). Documents are stored as ProseMirror JSON.
//!
//! Images pasted or dropped into an editor inside an [`InlineImages`] context
//! are uploaded and inserted as inline `image` nodes: the task detail uploads
//! them as attachments of the task, workspace messages as `message_image`
//! objects of the workspace (`POST /api/media/images`). Clicking an inline
//! image opens the file viewer (task files) or the image.
//!
//! An [`EditorHandle`] connects an editor with its toolbar ([`DescriptionToolbar`],
//! [`FormatButton`], [`AtMentionButton`], [`EmojiButton`]) and placeholder
//! ([`EditorPlaceholder`]). `@` opens the mention menu (teammates, tasks, projects,
//! the workspace; `mentions` query), `:` the emoji menu.
//!
//! ```ignore
//! let h = EditorHandle::new();
//! <Editor value=doc on_change=move |v| save(v) handle=h />
//! <EditorPlaceholder handle=h text="Add more detail to this task..." />
//! <DescriptionToolbar handle=h />
//! ```

#[cfg(feature = "hydrate")]
pub mod bindings;
pub mod render;

#[cfg(feature = "hydrate")]
use std::time::Duration;

use leptos::{html, portal::Portal, prelude::*};
use send_wrapper::SendWrapper;
use serde::Deserialize;
use serde_json::{Value, json};
use wasm_bindgen::JsValue;

pub use render::{MentionInfo, doc_text, doc_to_html, is_doc_empty};

#[cfg(feature = "hydrate")]
use crate::api::gql;
use crate::{
    components::ui::{
        Avatar, AvatarSize, Button, ButtonSize, ButtonVariant, Icon, IconButton, IconName, Input,
        InputSize, Palette, Placement, Popover, PopoverTrigger, Spinner, SpinnerSize, Tooltip,
        TooltipSize, cx, token,
    },
    state::{entities::EntityState, global::GlobalState},
};

/// Where images pasted or dropped into editors go. Provided by the task
/// detail and the workspace messages; editors without it don't take images.
#[derive(Clone, Copy)]
pub enum InlineImages {
    /// Attachments of this task.
    Task(Signal<String>),
    /// Message images of this workspace (only its members can load them).
    Workspace(Signal<String>),
}

/// Open an inline image: the file viewer over the task's images when the file
/// is known, else the image in a new tab.
#[allow(unused_variables)]
pub fn open_inline_image(
    viewer: Option<crate::features::file_viewer::FileViewer>,
    e: Option<EntityState>,
    src: &str,
    file_id: &str,
) {
    use crate::features::file_viewer::{FileKind, file_kind};
    let file = e.and_then(|e| {
        if file_id.is_empty() {
            let path = src.split('?').next().unwrap_or_default();
            untrack(|| e.task_files.all().into_iter().find(|f| f.src == path))
        } else {
            untrack(|| e.task_files.get(file_id))
        }
    });
    if let (Some(viewer), Some(e), Some(f)) = (viewer, e, file) {
        let ids: Vec<String> = untrack(|| {
            let mut all: Vec<_> = e
                .task_files
                .all()
                .into_iter()
                .filter(|x| x.task_id == f.task_id && file_kind(x) == FileKind::Image)
                .collect();
            all.sort_by(|a, b| a.created_at.cmp(&b.created_at));
            all.into_iter().map(|x| x.id).collect()
        });
        viewer.show(ids, f.id);
    } else if cfg!(feature = "hydrate") && render::is_local_image_src(src) {
        #[cfg(feature = "hydrate")]
        crate::features::media::js::pl_media_open(src.split('?').next().unwrap_or_default());
    }
}

/// `getDefaultDescription()`.
pub fn default_doc() -> Value {
    json!({ "type": "doc", "content": [{ "type": "paragraph", "content": null }] })
}

/// Mention kinds (`Mention.type`).
pub mod mention_type {
    pub const TEAMMATE: i64 = 1;
    pub const TASK: i64 = 2;
    pub const PROJECT: i64 = 3;
    pub const WORKSPACE: i64 = 4;
}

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
}";

/// A task mention's id is a project task id; resolve it to the task.
#[cfg(feature = "hydrate")]
const PROJECT_TASK_FOR_MENTION: &str = "query ProjectTask($where: ProjectTaskWhereInput) {
  projectTask(where: $where) {
    id
    taskId
    projectId
    projectTaskSectionId
    task {
      id
      name
      completed
    }
    createdAt
    updatedAt
  }
}";

/// Toolbar-relevant editor state (reported by the adapter after each transaction).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ToolbarState {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strikethrough: bool,
    pub bullet_list: bool,
    pub ordered_list: bool,
    pub link: bool,
    pub can_sink: bool,
    pub can_lift: bool,
    pub selection_empty: bool,
    pub empty: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct MentionItem {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: i64,
    pub text: String,
    pub title: String,
    pub subtitle: String,
    pub href: String,
    pub completed: bool,
    pub image: String,
    pub project_id: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct MentionMenuState {
    pub open: bool,
    pub query: String,
    pub x: f64,
    pub y: f64,
    pub index: usize,
    pub items: Vec<MentionItem>,
    pub loading: bool,
}

/// Connects an [`Editor`] with toolbars and menus. `Copy`.
#[derive(Clone, Copy)]
pub struct EditorHandle {
    #[cfg_attr(not(feature = "hydrate"), allow(dead_code))]
    js: StoredValue<Option<SendWrapper<JsValue>>>,
    pub state: RwSignal<ToolbarState>,
    pub focused: RwSignal<bool>,
    pub ready: RwSignal<bool>,
    pub mention: RwSignal<MentionMenuState>,
    /// Open link prompt at (x, y).
    pub link: RwSignal<Option<(f64, f64)>>,
}

impl Default for EditorHandle {
    fn default() -> Self {
        Self::new()
    }
}

impl EditorHandle {
    pub fn new() -> Self {
        Self {
            js: StoredValue::new(None),
            state: RwSignal::new(ToolbarState {
                empty: true,
                selection_empty: true,
                ..Default::default()
            }),
            focused: RwSignal::new(false),
            ready: RwSignal::new(false),
            mention: RwSignal::new(MentionMenuState::default()),
            link: RwSignal::new(None),
        }
    }

    #[cfg_attr(not(feature = "hydrate"), allow(dead_code))]
    fn with_js<R>(&self, f: impl FnOnce(&JsValue) -> R) -> Option<R> {
        self.js
            .try_with_value(|v| v.as_ref().map(|h| f(h)))
            .flatten()
    }

    #[allow(unused_variables)]
    fn call(&self, method: &str, arg: &JsValue) -> Option<JsValue> {
        #[cfg(feature = "hydrate")]
        {
            self.with_js(|h| bindings::pl_editor_call(h, method, arg))
        }
        #[cfg(not(feature = "hydrate"))]
        {
            None
        }
    }

    /// Run a toolbar command (`bold`, `italic`, `underline`, `strikethrough`,
    /// `bulletList`, `orderedList`, `sink`, `lift`, `link` (href), `unlink`,
    /// `atMention`, `emojiPicker`, `insertText`, `insertMention` ({id,type})).
    #[allow(unused_variables)]
    pub fn command(&self, name: &str, arg: JsValue) -> bool {
        #[cfg(feature = "hydrate")]
        {
            self.with_js(|h| bindings::pl_editor_command(h, name, &arg))
                .and_then(|v| v.as_bool())
                .unwrap_or(false)
        }
        #[cfg(not(feature = "hydrate"))]
        {
            false
        }
    }

    pub fn run(&self, name: &str) -> bool {
        self.command(name, JsValue::UNDEFINED)
    }

    pub fn focus(&self) {
        self.call("focus", &JsValue::UNDEFINED);
    }

    pub fn blur(&self) {
        self.call("blur", &JsValue::UNDEFINED);
    }

    /// Fire a pending `on_change` now.
    pub fn flush(&self) {
        self.call("flush", &JsValue::UNDEFINED);
    }

    #[allow(unused_variables)]
    pub fn set_doc(&self, doc: &Value) {
        #[cfg(feature = "hydrate")]
        self.call("setDoc", &bindings::to_js(doc));
    }

    /// The current document (falls back to the default doc before mounting).
    pub fn doc(&self) -> Value {
        #[cfg(feature = "hydrate")]
        {
            self.call("getDoc", &JsValue::UNDEFINED)
                .map(|v| bindings::from_js(&v))
                .filter(|v| !v.is_null())
                .unwrap_or_else(default_doc)
        }
        #[cfg(not(feature = "hydrate"))]
        {
            default_doc()
        }
    }

    pub fn set_editable(&self, editable: bool) {
        self.call("setEditable", &JsValue::from_bool(editable));
    }

    pub fn refresh_mentions(&self) {
        self.call("refreshMentions", &JsValue::UNDEFINED);
    }

    /// Bottom-left of the current selection (viewport coordinates).
    pub fn selection_point(&self) -> (f64, f64) {
        #[cfg(feature = "hydrate")]
        {
            let v = self
                .call("selectionRect", &JsValue::UNDEFINED)
                .unwrap_or(JsValue::UNDEFINED);
            let get = |k: &str| {
                js_sys::Reflect::get(&v, &JsValue::from_str(k))
                    .ok()
                    .and_then(|x| x.as_f64())
                    .unwrap_or(0.0)
            };
            (get("x"), get("y"))
        }
        #[cfg(not(feature = "hydrate"))]
        {
            (0.0, 0.0)
        }
    }

    /// Pick a mention (from the menu): replaces the `@query` with a mention node.
    #[allow(unused_variables)]
    pub fn insert_mention(&self, id: &str, kind: i64) {
        #[cfg(feature = "hydrate")]
        {
            let arg = js_sys::Object::new();
            bindings::set(&arg, "id", &JsValue::from_str(id));
            bindings::set(&arg, "type", &JsValue::from_str(&kind.to_string()));
            self.command("insertMention", arg.into());
        }
        self.mention.update(|m| m.open = false);
    }

    /// Clear the document (e.g. after posting a comment).
    pub fn clear(&self) {
        self.set_doc(&default_doc());
    }
}

/// Resolve a mention for display (teammate email, task/project/workspace name).
pub fn mention_info(id: &str, kind: &str) -> MentionInfo {
    mention_info_in(
        use_context::<GlobalState>(),
        use_context::<EntityState>(),
        id,
        kind,
    )
}

/// [`mention_info`] with explicit stores (for callbacks that run outside the reactive owner).
pub fn mention_info_in(
    g: Option<GlobalState>,
    e: Option<EntityState>,
    id: &str,
    kind: &str,
) -> MentionInfo {
    let kind: i64 = kind.parse().unwrap_or(0);
    match kind {
        mention_type::TEAMMATE => {
            let from_global = g.and_then(|g| {
                g.teammates
                    .with_untracked_entity(id, |t| (t.name.clone(), t.email.clone()))
            });
            let from_entities = || {
                e.and_then(|e| {
                    e.teammates
                        .with_untracked_entity(id, |t| (t.name.clone(), t.email.clone()))
                })
            };
            match from_global.or_else(from_entities) {
                Some((name, email)) => MentionInfo {
                    text: if email.is_empty() {
                        name.clone()
                    } else {
                        email.clone()
                    },
                    title: name,
                    subtitle: email,
                    ..Default::default()
                },
                None => MentionInfo {
                    text: "...".into(),
                    ..Default::default()
                },
            }
        }
        mention_type::PROJECT => {
            let p = g.and_then(|g| g.projects.with_untracked_entity(id, |p| p.name.clone()));
            match p {
                Some(name) => MentionInfo {
                    text: name.clone(),
                    title: name,
                    href: format!("/projects/{id}/list"),
                    color: g.map(|g| token(&g.project_color(id))).unwrap_or_default(),
                    ..Default::default()
                },
                None => MentionInfo {
                    text: "...".into(),
                    ..Default::default()
                },
            }
        }
        mention_type::WORKSPACE => {
            let w = g.and_then(|g| {
                g.workspace
                    .with_untracked(|w| w.as_ref().map(|w| (w.id.clone(), w.name.clone())))
            });
            match w {
                Some((wid, name)) => MentionInfo {
                    text: name.clone(),
                    title: name,
                    href: format!("/workspaces/{wid}/overview"),
                    ..Default::default()
                },
                None => MentionInfo {
                    text: "...".into(),
                    ..Default::default()
                },
            }
        }
        mention_type::TASK => {
            let resolved = e.and_then(|e| {
                let pt = e
                    .project_tasks
                    .with_untracked_entity(id, |pt| (pt.task_id.clone(), pt.project_id.clone()))?;
                let name = e.tasks.with_untracked_entity(&pt.0, |t| t.name.clone())?;
                Some((name, pt))
            });
            match resolved {
                Some((name, (task_id, project_id))) => MentionInfo {
                    text: name.clone(),
                    title: name,
                    href: format!("/projects/{project_id}/task/{task_id}"),
                    ..Default::default()
                },
                None => {
                    if let Some(e) = e {
                        request_task_mention(e, id.to_owned());
                    }
                    MentionInfo {
                        text: "...".into(),
                        ..Default::default()
                    }
                }
            }
        }
        _ => MentionInfo::default(),
    }
}

/// Untracked single-entity read on any store.
trait UntrackedEntity<T> {
    fn with_untracked_entity<R>(&self, id: &str, f: impl FnOnce(&T) -> R) -> Option<R>;
}

impl<T: Send + Sync + 'static> UntrackedEntity<T> for crate::state::EntityStore<T> {
    fn with_untracked_entity<R>(&self, id: &str, f: impl FnOnce(&T) -> R) -> Option<R> {
        untrack(|| self.with(id, |t| t.map(f)))
    }
}

thread_local! {
    static REQUESTED_TASK_MENTIONS: std::cell::RefCell<std::collections::HashSet<String>> = Default::default();
}

#[cfg(feature = "hydrate")]
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProjectTaskMentionData {
    project_task: Option<ProjectTaskMention>,
}

#[cfg(feature = "hydrate")]
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProjectTaskMention {
    #[serde(flatten)]
    project_task: crate::state::entities::ProjectTask,
    task: Option<crate::state::entities::Task>,
}

/// Load a mentioned project task (+ its task) into the stores, once per id.
#[allow(unused_variables)]
fn request_task_mention(e: EntityState, id: String) {
    #[cfg(feature = "hydrate")]
    {
        let first = REQUESTED_TASK_MENTIONS.with(|r| r.borrow_mut().insert(id.clone()));
        if !first {
            return;
        }
        leptos::task::spawn_local(async move {
            let res = gql::<ProjectTaskMentionData>(
                PROJECT_TASK_FOR_MENTION,
                json!({ "where": { "id": id } }),
            )
            .await;
            if let Ok(ProjectTaskMentionData {
                project_task: Some(pt),
            }) = res
            {
                if let Some(t) = pt.task
                    && !e.tasks.contains(&t.id)
                {
                    e.tasks.upsert(t);
                }
                e.project_tasks.upsert(pt.project_task);
            }
        });
    }
}

#[cfg(feature = "hydrate")]
#[derive(Deserialize)]
struct MentionsData {
    mentions: Vec<MentionItem>,
}

/// The editor. `value` is the document; when it changes from outside (e.g. a live
/// update) while the editor is not focused, the editor shows the new document.
#[component]
pub fn Editor(
    #[prop(into)] value: Signal<Value>,
    #[prop(into, optional)] on_change: Option<Callback<Value>>,
    #[prop(into, optional)] editable: Option<Signal<bool>>,
    #[prop(optional)] handle: Option<EditorHandle>,
    #[prop(optional)] debounce: Option<u32>,
    #[prop(optional)] autofocus: bool,
    #[prop(into, optional)] class: String,
) -> impl IntoView {
    let handle = handle.unwrap_or_default();
    let editable = editable.unwrap_or_else(|| Signal::from(true));
    let mount_ref = NodeRef::<html::Div>::new();
    let initial = value.get_untracked();
    handle
        .state
        .update_untracked(|s| s.empty = is_doc_empty(&initial));
    let static_html = doc_to_html(&initial, &mention_info);
    let last = StoredValue::new(initial);
    let _ = (debounce, autofocus, on_change, mount_ref, last);

    #[cfg(feature = "hydrate")]
    {
        use wasm_bindgen::{closure::Closure, prelude::*};
        /// JS closures that must live as long as the editor.
        type KeptClosures = Option<SendWrapper<Vec<Box<dyn std::any::Any>>>>;
        let keep: StoredValue<KeptClosures> = StoredValue::new(None);
        let g = use_context::<GlobalState>();
        let e = use_context::<EntityState>();
        let host: StoredValue<Option<SendWrapper<web_sys::Element>>> = StoredValue::new(None);
        let inline_images = use_context::<InlineImages>();
        let viewer = use_context::<crate::features::file_viewer::FileViewer>();
        let owner = Owner::current();

        Effect::new(move |_| {
            let Some(el) = mount_ref.get() else { return };
            // Already mounted in this element (a parent re-render may hand us a reused element).
            let mounted_here = host.with_value(|h| {
                h.as_ref()
                    .is_some_and(|h| el.contains(Some(h.unchecked_ref::<web_sys::Node>())))
            });
            if mounted_here {
                return;
            }
            if let Some(old) = handle.js.try_update_value(Option::take).flatten() {
                bindings::pl_editor_call(&old, "destroy", &JsValue::UNDEFINED);
            }
            el.set_inner_html("");
            let Ok(target) = document().create_element("div") else {
                return;
            };
            target.set_class_name("pl-editor__host");
            let _ = el.append_child(&target);
            host.set_value(Some(SendWrapper::new(target.clone())));
            let opts = js_sys::Object::new();
            bindings::set(
                &opts,
                "editable",
                &JsValue::from_bool(editable.get_untracked()),
            );
            bindings::set(
                &opts,
                "debounce",
                &JsValue::from_f64(f64::from(debounce.unwrap_or(500))),
            );
            let mut closures: Vec<Box<dyn std::any::Any>> = Vec::new();

            let on_change_cb = Closure::<dyn Fn(JsValue)>::new(move |v: JsValue| {
                let doc = bindings::from_js(&v);
                last.try_set_value(doc.clone());
                if let Some(cb) = on_change {
                    let _ = cb.try_run(doc);
                }
            });
            bindings::set(&opts, "onChange", on_change_cb.as_ref());
            closures.push(Box::new(on_change_cb));

            let on_focus = Closure::<dyn Fn()>::new(move || {
                handle.focused.try_set(true);
            });
            bindings::set(&opts, "onFocus", on_focus.as_ref());
            closures.push(Box::new(on_focus));
            let on_blur = Closure::<dyn Fn()>::new(move || {
                handle.focused.try_set(false);
            });
            bindings::set(&opts, "onBlur", on_blur.as_ref());
            closures.push(Box::new(on_blur));

            let on_state = Closure::<dyn Fn(JsValue)>::new(move |v: JsValue| {
                if let Ok(s) = serde_json::from_value::<ToolbarState>(bindings::from_js(&v)) {
                    handle.state.try_set(s);
                }
            });
            bindings::set(&opts, "onState", on_state.as_ref());
            closures.push(Box::new(on_state));

            let render_mention = Closure::<dyn Fn(String, String) -> JsValue>::new(
                move |id: String, kind: String| {
                    let info = mention_info_in(g, e, &id, &kind);
                    let o = js_sys::Object::new();
                    bindings::set(&o, "text", &JsValue::from_str(&info.text));
                    bindings::set(&o, "title", &JsValue::from_str(&info.title));
                    bindings::set(&o, "subtitle", &JsValue::from_str(&info.subtitle));
                    if !info.href.is_empty() {
                        bindings::set(&o, "href", &JsValue::from_str(&info.href));
                    }
                    if !info.color.is_empty() {
                        bindings::set(&o, "color", &JsValue::from_str(&info.color));
                    }
                    o.into()
                },
            );
            bindings::set(&opts, "renderMention", render_mention.as_ref());
            closures.push(Box::new(render_mention));

            let on_mention = Closure::<dyn Fn(JsValue)>::new(move |v: JsValue| {
                let get = |k: &str| {
                    js_sys::Reflect::get(&v, &JsValue::from_str(k)).unwrap_or(JsValue::UNDEFINED)
                };
                let open = get("open").as_bool().unwrap_or(false);
                let query = get("query").as_string().unwrap_or_default();
                let x = get("x").as_f64().unwrap_or(0.0);
                let y = get("y").as_f64().unwrap_or(0.0);
                handle.mention.try_update(|m| {
                    if open {
                        if !m.open {
                            m.x = x;
                            m.y = y;
                            m.index = 0;
                        }
                        if m.query != query {
                            m.index = 0;
                        }
                        m.open = true;
                        m.query = query;
                    } else {
                        m.open = false;
                    }
                });
            });
            bindings::set(&opts, "onMention", on_mention.as_ref());
            closures.push(Box::new(on_mention));

            let on_mention_key = Closure::<dyn Fn(String) -> bool>::new(move |key: String| {
                let Some(m) = handle.mention.try_get_untracked() else {
                    return false;
                };
                if !m.open {
                    return false;
                }
                let n = m.items.len();
                match key.as_str() {
                    "ArrowDown" => {
                        handle
                            .mention
                            .update(|m| m.index = if n == 0 { 0 } else { (m.index + 1) % n });
                    }
                    "ArrowUp" => {
                        handle
                            .mention
                            .update(|m| m.index = if n == 0 { 0 } else { (m.index + n - 1) % n });
                    }
                    "Enter" => {
                        if let Some(item) = m.items.get(m.index).cloned() {
                            handle.insert_mention(&item.id, item.kind);
                        }
                    }
                    "Escape" => handle.mention.update(|m| m.open = false),
                    _ => return false,
                }
                true
            });
            bindings::set(&opts, "onMentionKey", on_mention_key.as_ref());
            closures.push(Box::new(on_mention_key));

            let on_ready = Closure::<dyn Fn()>::new(move || {
                handle.ready.try_set(true);
                if autofocus {
                    handle.focus();
                }
            });
            bindings::set(&opts, "onReady", on_ready.as_ref());
            closures.push(Box::new(on_ready));

            let on_image =
                Closure::<dyn Fn(String, String)>::new(move |src: String, file_id: String| {
                    open_inline_image(viewer, e, &src, &file_id);
                });
            bindings::set(&opts, "onImageClick", on_image.as_ref());
            closures.push(Box::new(on_image));

            if let Some(target) = inline_images {
                let owner = owner.clone();
                let upload = Closure::<dyn Fn(JsValue, JsValue)>::new(
                    move |files: JsValue, ids: JsValue| {
                        let files: Vec<JsValue> = js_sys::Array::from(&files).iter().collect();
                        let ids: Vec<String> = js_sys::Array::from(&ids)
                            .iter()
                            .filter_map(|v| v.as_string())
                            .collect();
                        // Each upload reports (src, task file id, alt) or an error.
                        let report =
                            move |i: usize, r: Result<(String, String, String), String>| {
                                let arg = js_sys::Object::new();
                                bindings::set(
                                    &arg,
                                    "id",
                                    &JsValue::from_str(
                                        ids.get(i).map(String::as_str).unwrap_or_default(),
                                    ),
                                );
                                match r {
                                    Ok((src, file_id, alt)) => {
                                        bindings::set(&arg, "src", &JsValue::from_str(&src));
                                        bindings::set(&arg, "fileId", &JsValue::from_str(&file_id));
                                        bindings::set(&arg, "alt", &JsValue::from_str(&alt));
                                        handle.command("imageUploaded", arg.into());
                                    }
                                    Err(_) => {
                                        handle.command("imageFailed", arg.into());
                                    }
                                }
                            };
                        let run =
                            move || match target {
                                InlineImages::Task(task_id) => {
                                    crate::features::media::uploads::attach_files_to_task(
                                        task_id.get_untracked(),
                                        files,
                                        move |i,
                                              r: Result<
                                            crate::state::entities::TaskFile,
                                            String,
                                        >| {
                                            report(i, r.map(|f| (f.src, f.id, f.name)))
                                        },
                                    )
                                }
                                InlineImages::Workspace(ws) => {
                                    crate::features::media::uploads::upload_message_images(
                                        ws.get_untracked(),
                                        files,
                                        move |i, r| {
                                            report(i, r.map(|(src, alt)| (src, String::new(), alt)))
                                        },
                                    )
                                }
                            };
                        match &owner {
                            Some(o) => o.with(run),
                            None => run(),
                        }
                    },
                );
                bindings::set(&opts, "uploadImages", upload.as_ref());
                closures.push(Box::new(upload));
            }

            let h = bindings::pl_editor_create(&target, &bindings::to_js(&last.get_value()), &opts);
            handle.js.set_value(Some(SendWrapper::new(h)));
            keep.set_value(Some(SendWrapper::new(closures)));
        });

        // External document changes.
        Effect::new(move |_| {
            let v = value.get();
            if handle.focused.get_untracked() {
                return;
            }
            if last.with_value(|l| *l != v) {
                last.set_value(v.clone());
                handle.set_doc(&v);
                handle.state.update(|s| s.empty = is_doc_empty(&v));
            }
        });

        Effect::new(move |prev: Option<bool>| {
            let ed = editable.get();
            if prev.is_some_and(|p| p != ed) {
                handle.set_editable(ed);
            }
            ed
        });

        // Mention labels follow the stores (names, project colors, loaded tasks).
        Effect::new(move |_| {
            if !handle.ready.get() {
                return;
            }
            if let Some(g) = g {
                g.teammates.len();
                g.projects.all();
                g.workspace.track();
            }
            if let Some(e) = e {
                e.project_tasks.len();
                e.teammates.len();
                e.tasks.len();
            }
            handle.refresh_mentions();
        });

        // Mention search (debounced).
        let seq = StoredValue::new(0u64);
        let search = Memo::new(move |_| {
            handle
                .mention
                .try_with(|m| (m.open, m.query.clone()))
                .unwrap_or_default()
        });
        Effect::new(move |_| {
            let (open, query) = search.get();
            if !open {
                return;
            }
            let Some(workspace_id) = g.and_then(|g| g.workspace_id()) else {
                return;
            };
            seq.update_value(|s| *s += 1);
            let mine = seq.get_value();
            handle.mention.update(|m| m.loading = true);
            set_timeout(
                move || {
                    if seq.try_get_value() != Some(mine) {
                        return;
                    }
                    leptos::task::spawn_local(async move {
                        let res = gql::<MentionsData>(
                            MENTION,
                            json!({ "where": { "workspaceId": workspace_id, "query": query, "limit": 10 } }),
                        )
                        .await;
                        if seq.try_get_value() != Some(mine) {
                            return;
                        }
                        let items = res.map(|d| d.mentions).unwrap_or_default();
                        handle.mention.try_update(|m| {
                            m.items = items;
                            m.loading = false;
                            if m.index >= m.items.len() {
                                m.index = 0;
                            }
                        });
                    });
                },
                Duration::from_millis(250),
            );
        });

        on_cleanup(move || {
            if let Some(h) = handle.js.try_update_value(Option::take).flatten() {
                bindings::pl_editor_call(&h, "destroy", &JsValue::UNDEFINED);
            }
            handle.ready.try_set(false);
            handle.mention.try_update(|m| m.open = false);
            if let Some(c) = keep.try_update_value(Option::take).flatten() {
                drop(c);
            }
        });
    }

    view! {
        <div class=cx(["pl-editor", &class]) data-editable=move || editable.get().then_some("")>
            <div node_ref=mount_ref class="pl-editor__mount">
                <div class="ProseMirror pl-prosemirror" inner_html=static_html></div>
            </div>
        </div>
        <MentionMenu handle=handle />
        <LinkPrompt handle=handle />
    }
}

/// Read-only rich text without an editor (cheap; used for previews).
#[component]
pub fn RichText(
    #[prop(into)] value: Signal<Value>,
    #[prop(into, optional)] class: String,
) -> impl IntoView {
    let viewer = use_context::<crate::features::file_viewer::FileViewer>();
    let e = use_context::<EntityState>();
    view! {
        <div
            class=cx(["pl-editor", &class])
            on:click=move |ev| {
                use wasm_bindgen::JsCast;
                let Some(img) = ev
                    .target()
                    .and_then(|t| t.dyn_into::<web_sys::Element>().ok())
                    .filter(|el| el.class_list().contains("pl-inline-image"))
                else {
                    return;
                };
                ev.prevent_default();
                let src = img.get_attribute("data-src").unwrap_or_default();
                let id = img.get_attribute("data-file-id").unwrap_or_default();
                open_inline_image(viewer, e, &src, &id);
            }
        >
            <div class="ProseMirror pl-prosemirror" inner_html=move || doc_to_html(&value.get(), &mention_info)></div>
        </div>
    }
}

/// The editor placeholder: shown while the document is empty.
#[component]
pub fn EditorPlaceholder(
    handle: EditorHandle,
    #[prop(into)] text: String,
    #[prop(into, optional)] hidden: Signal<bool>,
    #[prop(into, optional)] class: String,
) -> impl IntoView {
    view! {
        <Show when=move || handle.state.try_with(|s| s.empty).unwrap_or(false) && !hidden.get()>
            <div class=cx(["pl-editor-placeholder", &class])>{text.clone()}</div>
        </Show>
    }
}

/// One toolbar icon button.
#[component]
pub fn ToolButton(
    handle: EditorHandle,
    #[prop(into)] label: String,
    #[prop(into)] tooltip: String,
    icon: IconName,
    /// Command run on mousedown (keeps the editor focused).
    #[prop(into)]
    command: String,
    #[prop(optional)] active: Option<fn(&ToolbarState) -> bool>,
    #[prop(optional)] enabled: Option<fn(&ToolbarState) -> bool>,
    #[prop(optional)] size: Option<ButtonSize>,
    #[prop(optional)] no_tooltip: bool,
    /// Custom action instead of `command`.
    #[prop(into, optional)]
    on_press: Option<Callback<()>>,
) -> impl IntoView {
    let is_active = move || active.is_some_and(|f| handle.state.try_with(f).unwrap_or(false));
    let is_disabled =
        Signal::derive(move || enabled.is_some_and(|f| !handle.state.try_with(f).unwrap_or(true)));
    let button = view! {
        <IconButton
            label=label
            variant=ButtonVariant::Ghost
            size=size.unwrap_or(ButtonSize::Sm)
            palette=Palette::Teal
            class="pl-editor-tool"
            disabled=is_disabled
            attr:data-active=move || is_active().then_some("")
            on:mousedown=move |ev: leptos::ev::MouseEvent| {
                ev.prevent_default();
                if is_disabled.get_untracked() {
                    return;
                }
                match on_press {
                    Some(cb) => cb.run(()),
                    None => {
                        handle.run(&command);
                    }
                }
            }
        >
            <Icon icon=icon color="fg.muted" />
        </IconButton>
    };
    if no_tooltip {
        button.into_any()
    } else {
        view! {
            <Tooltip content=tooltip size=TooltipSize::Sm open_delay=500>
                {button}
            </Tooltip>
        }
        .into_any()
    }
}

macro_rules! tool {
    ($name:ident, $label:literal, $tip:literal, $icon:expr, $cmd:literal, active = $active:expr) => {
        #[component]
        pub fn $name(
            handle: EditorHandle,
            #[prop(optional)] size: Option<ButtonSize>,
            #[prop(optional)] no_tooltip: bool,
        ) -> impl IntoView {
            view! {
                <ToolButton
                    handle=handle
                    label=$label
                    tooltip=$tip
                    icon=$icon
                    command=$cmd
                    active=$active
                    size=size.unwrap_or(ButtonSize::Sm)
                    no_tooltip=no_tooltip
                />
            }
        }
    };
    ($name:ident, $label:literal, $tip:literal, $icon:expr, $cmd:literal, enabled = $enabled:expr) => {
        #[component]
        pub fn $name(
            handle: EditorHandle,
            #[prop(optional)] size: Option<ButtonSize>,
            #[prop(optional)] no_tooltip: bool,
        ) -> impl IntoView {
            view! {
                <ToolButton
                    handle=handle
                    label=$label
                    tooltip=$tip
                    icon=$icon
                    command=$cmd
                    enabled=$enabled
                    size=size.unwrap_or(ButtonSize::Sm)
                    no_tooltip=no_tooltip
                />
            }
        }
    };
}

tool!(
    BoldButton,
    "bold",
    "Bold\n(⌘+b)",
    IconName::Bold,
    "bold",
    active = |s: &ToolbarState| s.bold
);
tool!(
    ItalicButton,
    "italic",
    "Italic\n(⌘+i)",
    IconName::Italic,
    "italic",
    active = |s: &ToolbarState| s.italic
);
tool!(
    UnderlineButton,
    "underline",
    "Underline\n(⌘+u)",
    IconName::Underline,
    "underline",
    active = |s: &ToolbarState| s.underline
);
tool!(
    StrikethroughButton,
    "strikethrough",
    "Strikethrough\n(⌘+⇧+S)",
    IconName::Strikethrough,
    "strikethrough",
    active = |s: &ToolbarState| s.strikethrough
);
tool!(
    BulletListButton,
    "bullet list",
    "Bullet List\n(⌘+⇧+8)",
    IconName::ListUl,
    "bulletList",
    active = |s: &ToolbarState| s.bullet_list
);
tool!(
    OrderedListButton,
    "ordered list",
    "Ordered List\n(⌘+⇧+7)",
    IconName::ListOl,
    "orderedList",
    active = |s: &ToolbarState| s.ordered_list
);
tool!(
    IncreaseIndentButton,
    "Increase list indent",
    "Increase list indent\n(⌘+[)",
    IconName::RightIndent,
    "sink",
    enabled = |s: &ToolbarState| s.can_sink
);
tool!(
    DecreaseIndentButton,
    "Decrease list indent",
    "Decrease list indent\n(⌘+])",
    IconName::LeftIndent,
    "lift",
    enabled = |s: &ToolbarState| s.can_lift
);

/// Link: removes an active link, else asks for a URL (the link dialog).
#[component]
pub fn LinkButton(
    handle: EditorHandle,
    #[prop(optional)] size: Option<ButtonSize>,
    #[prop(optional)] no_tooltip: bool,
) -> impl IntoView {
    view! {
        <ToolButton
            handle=handle
            label="link"
            tooltip="Link\n(⌘+k)"
            icon=IconName::Link
            command="link"
            active=|s: &ToolbarState| s.link
            enabled=|s: &ToolbarState| s.link || !s.selection_empty
            size=size.unwrap_or(ButtonSize::Sm)
            no_tooltip=no_tooltip
            on_press=Callback::new(move |_| {
                if handle.state.with_untracked(|s| s.link) {
                    handle.run("unlink");
                } else {
                    handle.link.set(Some(handle.selection_point()));
                }
            })
        />
    }
}

#[component]
pub fn AtMentionButton(handle: EditorHandle) -> impl IntoView {
    view! {
        <ToolButton handle=handle label="At mention" tooltip="At-Mention" icon=IconName::At command="atMention" />
    }
}

#[component]
pub fn EmojiButton(handle: EditorHandle) -> impl IntoView {
    view! { <ToolButton handle=handle label="emoji" tooltip="Emoji" icon=IconName::EmojiHappy command="emojiPicker" /> }
}

/// The description toolbar (below the task description).
#[component]
pub fn DescriptionToolbar(handle: EditorHandle) -> impl IntoView {
    view! {
        <BoldButton handle=handle />
        <ItalicButton handle=handle />
        <UnderlineButton handle=handle />
        <StrikethroughButton handle=handle />
        <BulletListButton handle=handle />
        <OrderedListButton handle=handle />
        <IncreaseIndentButton handle=handle />
        <DecreaseIndentButton handle=handle />
        <LinkButton handle=handle />
        <span class="pl-editor-toolbar__separator"></span>
        <AtMentionButton handle=handle />
        <EmojiButton handle=handle />
    }
}

/// The text-format popover used by comment editors.
#[component]
pub fn FormatButton(handle: EditorHandle) -> impl IntoView {
    let open = RwSignal::new(false);
    let any_active = move || {
        handle
            .state
            .try_with(|s| {
                s.bold
                    || s.italic
                    || s.underline
                    || s.strikethrough
                    || s.bullet_list
                    || s.ordered_list
            })
            .unwrap_or(false)
    };
    view! {
        <Popover open=open placement=Placement::Top auto_width=true content_class="pl-editor-format">
            <PopoverTrigger slot>
                <IconButton
                    label="format"
                    variant=ButtonVariant::Ghost
                    size=ButtonSize::Sm
                    palette=Palette::Teal
                    class="pl-editor-tool"
                    attr:data-active=move || any_active().then_some("")
                    on:mousedown=|ev: leptos::ev::MouseEvent| ev.prevent_default()
                >
                    <Icon icon=IconName::TextFormat color="fg.muted" />
                </IconButton>
            </PopoverTrigger>
            <div class="pl-editor-format__row" on:mousedown=|ev: leptos::ev::MouseEvent| ev.prevent_default()>
                <BoldButton handle=handle size=ButtonSize::Xs no_tooltip=true />
                <ItalicButton handle=handle size=ButtonSize::Xs no_tooltip=true />
                <UnderlineButton handle=handle size=ButtonSize::Xs no_tooltip=true />
                <StrikethroughButton handle=handle size=ButtonSize::Xs no_tooltip=true />
                <BulletListButton handle=handle size=ButtonSize::Xs no_tooltip=true />
                <OrderedListButton handle=handle size=ButtonSize::Xs no_tooltip=true />
                <IncreaseIndentButton handle=handle size=ButtonSize::Xs no_tooltip=true />
                <DecreaseIndentButton handle=handle size=ButtonSize::Xs no_tooltip=true />
                <LinkButton handle=handle size=ButtonSize::Xs no_tooltip=true />
            </div>
        </Popover>
    }
}

/// The mention menu: suggestions for `@query` at the caret.
#[component]
fn MentionMenu(handle: EditorHandle) -> impl IntoView {
    let g = use_context::<GlobalState>();
    let e = use_context::<EntityState>();
    view! {
        <Show when=move || handle.mention.try_with(|m| m.open).unwrap_or(false)>
            <Portal>
                <div
                    class="pl-editor-menu pl-editor-menu--mention"
                    data-pl-layer="editor-mention"
                    role="listbox"
                    style=move || {
                        let (x, y) = handle.mention.try_with(|m| (m.x, m.y)).unwrap_or_default();
                        format!("left:min({x}px, calc(100vw - 460px));top:min({y}px, calc(100vh - 236px));")
                    }
                    on:mousedown=|ev: leptos::ev::MouseEvent| ev.prevent_default()
                >
                    {move || {
                        let m = handle.mention.try_get().unwrap_or_default();
                        if m.loading && m.items.is_empty() {
                            return view! {
                                <div class="pl-editor-menu__loading">
                                    <Spinner size=SpinnerSize::Sm />
                                </div>
                            }
                                .into_any();
                        }
                        if m.items.is_empty() {
                            return view! {
                                <div class="pl-editor-menu__empty">
                                    "Mention a teammate or link to a task, project, or message."
                                </div>
                            }
                                .into_any();
                        }
                        m.items
                            .into_iter()
                            .enumerate()
                            .map(|(i, item)| {
                                let selected = i == m.index;
                                let pick = item.clone();
                                let left = match item.kind {
                                    mention_type::TEAMMATE => {
                                        let image = g
                                            .and_then(|g| g.teammates.with_untracked_entity(&item.id, |t| t.image.clone()))
                                            .unwrap_or_else(|| item.image.clone());
                                        view! { <Avatar name=item.title.clone() src=image size=AvatarSize::Xs /> }
                                            .into_any()
                                    }
                                    mention_type::TASK => {
                                        let icon = if item.completed {
                                            IconName::CheckCircleFilled
                                        } else {
                                            IconName::CheckCircle
                                        };
                                        let color = if item.completed { "teal.400" } else { "gray.500" };
                                        view! { <Icon icon=icon color=color /> }.into_any()
                                    }
                                    mention_type::PROJECT => {
                                        let color = g.map(|g| token(&g.project_color(&item.id))).unwrap_or_default();
                                        view! {
                                            <span
                                                class="pl-color-box pl-color-box--sm"
                                                style=format!("background:{color}")
                                            ></span>
                                        }
                                            .into_any()
                                    }
                                    _ => view! { <Icon icon=IconName::Group color="fg.muted" /> }.into_any(),
                                };
                                let right = match item.kind {
                                    mention_type::TEAMMATE => item.text.clone(),
                                    mention_type::TASK => {
                                        g.and_then(|g| g.projects.with_untracked_entity(&item.project_id, |p| p.name.clone()))
                                            .unwrap_or_else(|| item.subtitle.clone())
                                    }
                                    _ => String::new(),
                                };
                                let _ = e;
                                view! {
                                    <div
                                        class="pl-editor-menu__item"
                                        role="option"
                                        data-selected=selected.then_some("")
                                        on:mouseenter=move |_| handle.mention.update(|m| m.index = i)
                                        on:click=move |_| handle.insert_mention(&pick.id, pick.kind)
                                    >
                                        <span class="pl-editor-menu__left">{left}</span>
                                        <span class="pl-editor-menu__title">{item.title.clone()}</span>
                                        <span class="pl-editor-menu__sub">{right}</span>
                                    </div>
                                }
                                    .into_any()
                            })
                            .collect_view()
                            .into_any()
                    }}
                </div>
            </Portal>
        </Show>
    }
}

/// The link dialog: URL input at the selection.
#[component]
fn LinkPrompt(handle: EditorHandle) -> impl IntoView {
    let url = RwSignal::new(String::new());
    let input_ref = NodeRef::<html::Input>::new();
    let save = move || {
        let u = url.get_untracked();
        handle.link.set(None);
        if !u.trim().is_empty() {
            handle.command("link", JsValue::from_str(u.trim()));
        } else {
            handle.focus();
        }
        url.set(String::new());
    };
    Effect::new(move |_| {
        if handle.link.try_get().flatten().is_some()
            && let Some(el) = input_ref.get()
        {
            let _ = el.focus();
        }
    });
    view! {
        <Show when=move || handle.link.try_get().flatten().is_some()>
            <Portal>
                <div
                    class="pl-editor-link"
                    data-pl-layer="editor-link"
                    style=move || {
                        let (x, y) = handle.link.try_get().flatten().unwrap_or_default();
                        format!("left:{x}px;top:{}px;", y + 8.0)
                    }
                    on:keydown=move |ev: leptos::ev::KeyboardEvent| {
                        match ev.key().as_str() {
                            "Enter" => {
                                ev.prevent_default();
                                save();
                            }
                            "Escape" => {
                                ev.stop_propagation();
                                handle.link.set(None);
                                handle.focus();
                            }
                            _ => {}
                        }
                    }
                >
                    <Input value=url placeholder="Add URL" size=InputSize::Sm node_ref=input_ref />
                    <Button variant=ButtonVariant::Outline size=ButtonSize::Sm on:click=move |_| save()>
                        "Save"
                    </Button>
                </div>
            </Portal>
        </Show>
    }
}
