//! Attachments: the attach menu (your computer, cloud pickers, "Attach a
//! link"), uploads through `POST /api/files` with progress and cancel (see
//! `features::media::uploads`), thumbnails, file boxes and link cards.

use leptos::{html, prelude::*};
use wasm_bindgen::JsValue;

use super::data::Cmd;
use crate::{
    components::ui::{
        ButtonSize, ButtonVariant, Icon, IconButton, IconName, IconSize, Menu, MenuGroupLabel,
        MenuItem, MenuSeparator, MenuTrigger, Placement, Tooltip, TooltipSize,
    },
    features::{
        file_viewer::{FileKind, display_name, file_icon, file_kind, file_type_name},
        media::{
            download_url,
            links::{AttachLinkDialog, ProviderMenuItems, attach_from_picker},
            store::AttachmentProvider,
            thumb,
        },
    },
    state::entities::TaskFile,
};

pub use crate::features::media::uploads::Upload;

/// The server's limit (`UPLOAD_MAX_BYTES`, 10 MiB).
pub const MAX_UPLOAD_BYTES: f64 = 10.0 * 1024.0 * 1024.0;
pub const LIMITS_TEXT: &str = "Up to 10 MB · images (PNG, JPEG, GIF, WebP), PDF or text";

/// Why a picked file can't be uploaded (checked before sending; the server checks again).
pub fn reject_reason(name: &str, mime: &str, size: f64) -> Option<String> {
    if size > MAX_UPLOAD_BYTES {
        return Some(format!("{name} is larger than 10 MB."));
    }
    let lower = name.to_ascii_lowercase();
    let ext = lower.rsplit('.').next().unwrap_or_default();
    let blocked = matches!(ext, "svg" | "svgz" | "html" | "htm" | "xhtml")
        || mime.contains("svg")
        || mime.contains("html")
        || (mime.starts_with("image/")
            && !matches!(
                mime,
                "image/png" | "image/jpeg" | "image/gif" | "image/webp"
            ))
        || mime.starts_with("video/")
        || mime.starts_with("audio/");
    if blocked {
        return Some(format!(
            "{name}: only PNG, JPEG, GIF, WebP, PDF and text files can be attached."
        ));
    }
    None
}

/// Upload `files` (JS `File`s) to `feed_id` of `task_id`. Progress goes to
/// `uploads` (and the upload tray, which can cancel); each stored file is put
/// in the store; `on_done(ids)` runs once all finished.
pub fn upload_files(
    cmd: Cmd,
    task_id: String,
    feed_id: String,
    project_id: String,
    files: Vec<JsValue>,
    uploads: RwSignal<Vec<Upload>>,
    on_done: impl FnOnce(Vec<String>) + 'static,
) {
    // The server broadcasts `taskFileCreated`; this tab skips its own echo.
    crate::features::media::uploads::upload_to_feed(
        task_id,
        feed_id,
        project_id,
        cmd.rid(),
        files,
        Some(uploads),
        |_, _| {},
        move |stored| on_done(stored.into_iter().map(|f| f.id).collect()),
    );
}

/// Files picked in `input`, after the client-side checks (rejections are toasted).
#[allow(unused_variables)]
pub fn picked_files(cmd: Cmd, input: &web_sys::HtmlInputElement) -> Vec<JsValue> {
    #[cfg(feature = "hydrate")]
    {
        use crate::features::editor::bindings as b;
        let files: Vec<JsValue> = b::pl_input_files(input).iter().collect();
        b::pl_clear_input(input);
        files
            .into_iter()
            .filter(|f| {
                match reject_reason(&b::pl_file_name(f), &b::pl_file_type(f), b::pl_file_size(f)) {
                    Some(reason) => {
                        cmd.toasts.error("Couldn't attach the file", reason);
                        false
                    }
                    None => true,
                }
            })
            .collect()
    }
    #[cfg(not(feature = "hydrate"))]
    {
        Vec::new()
    }
}

/// The attach menu: "Attach a File" → Your computer, Dropbox, Google Drive, Box,
/// OneDrive/SharePoint (enabled when configured on the server, otherwise
/// disabled with a tooltip saying so) and "Attach a link". Cloud files and
/// links are attached to the task as link attachments. `trigger` is the button.
#[component]
pub fn AttachMenu(
    #[prop(into)] label: String,
    on_files: Callback<Vec<JsValue>>,
    #[prop(optional)] placement: Placement,
    children: Children,
) -> impl IntoView {
    let cmd = expect_context::<Cmd>();
    let ctx = use_context::<super::Ctx>();
    let input_ref = NodeRef::<html::Input>::new();
    let link_open = RwSignal::new(false);
    let task_id = Signal::derive(move || ctx.map(|c| c.task_id.get()).unwrap_or_default());
    // Menu items are disposed when the menu closes: run in this component's owner.
    let owner = StoredValue::new(Owner::current());
    let pick = Callback::new(move |p: AttachmentProvider| {
        let id = task_id.get_untracked();
        if !id.is_empty() {
            match owner.get_value() {
                Some(o) => o.with(|| attach_from_picker(&p, id, |_| {})),
                None => attach_from_picker(&p, id, |_| {}),
            }
        }
    });
    view! {
        <input
            node_ref=input_ref
            type="file"
            multiple=true
            class="pl-sr-only"
            tabindex="-1"
            accept="image/png,image/jpeg,image/gif,image/webp,application/pdf,text/*,.txt,.md,.csv,.json,.log,.js,.ts,.rs,.py"
            on:change=move |_| {
                if let Some(el) = input_ref.get_untracked() {
                    let files = picked_files(cmd, &el);
                    if !files.is_empty() {
                        on_files.run(files);
                    }
                }
            }
        />
        <Menu placement=placement>
            <MenuTrigger slot>
                <Tooltip content=label size=TooltipSize::Md open_delay=500>
                    {children()}
                </Tooltip>
            </MenuTrigger>
            <MenuGroupLabel>"Attach a File"</MenuGroupLabel>
            <MenuItem on_select=move || {
                if let Some(el) = input_ref.get_untracked() {
                    el.click();
                }
            }>"Your computer"</MenuItem>
            <ProviderMenuItems on_pick=pick />
            <MenuSeparator />
            <MenuItem on_select=move || link_open.set(true)>
                <span class="pl-menu-icon-text">
                    <Icon icon=IconName::Link color="fg.muted" />
                    <span>"Attach a link"</span>
                </span>
            </MenuItem>
            <div class="pl-attach-limits">{LIMITS_TEXT}</div>
        </Menu>
        <AttachLinkDialog open=link_open task_id=task_id />
    }
}

/// An upload in progress: file name and progress bar.
#[component]
pub fn UploadingBox(
    #[prop(into)] name: String,
    #[prop(into)] progress: Signal<u32>,
    #[prop(optional)] large: bool,
) -> impl IntoView {
    view! {
        <div class=if large { "pl-file-box pl-file-box--lg" } else { "pl-file-box" }>
            <Icon icon=IconName::FileBlank color="fg.muted" size=IconSize::Xl2 />
            <div class="pl-file-box__text">
                <p class="pl-file-box__name">{name}</p>
                <div
                    class="pl-progress"
                    role="progressbar"
                    aria-valuenow=move || progress.get().to_string()
                    aria-valuemin="0"
                    aria-valuemax="100"
                >
                    <div class="pl-progress__range" style=move || format!("width:{}%", progress.get().max(4))></div>
                </div>
            </div>
        </div>
    }
}

/// A file box: icon, name and "PDF・Download".
#[component]
pub fn FileBox(
    file: Signal<Option<TaskFile>>,
    #[prop(optional)] large: bool,
    #[prop(optional)] hovering: Option<Signal<bool>>,
) -> impl IntoView {
    let kind = move || {
        file.with(|f| f.as_ref().map(file_kind))
            .unwrap_or(FileKind::Text)
    };
    view! {
        <div
            class=if large { "pl-file-box pl-file-box--lg pl-file-box--clickable" } else { "pl-file-box pl-file-box--clickable" }
            data-hover=move || hovering.is_some_and(|h| h.get()).then_some("")
        >
            {move || view! { <Icon icon=file_icon(kind()) color="fg.muted" size=IconSize::Xl2 /> }}
            <div class="pl-file-box__text">
                <p class="pl-file-box__name">{move || file.with(|f| f.as_ref().map(|f| display_name(&f.name))).unwrap_or_default()}</p>
                <span class="pl-file-box__meta">
                    {move || file_type_name(kind())}
                    "・"
                    <a
                        class="pl-file-box__download"
                        href=move || file.with(|f| f.as_ref().map(|f| download_url(&f.src))).unwrap_or_default()
                        download=move || file.with(|f| f.as_ref().map(|f| display_name(&f.name))).unwrap_or_default()
                        on:click=|ev| ev.stop_propagation()
                    >
                        "Download"
                    </a>
                </span>
            </div>
        </div>
    }
}

/// An attachment: image thumbnail or file box with a hover menu.
#[component]
pub fn Thumbnail(
    #[prop(into)] file_id: String,
    on_open: Callback<String>,
    on_delete: Callback<String>,
) -> impl IntoView {
    let cmd = expect_context::<Cmd>();
    let e = cmd.e;
    let id = StoredValue::new(file_id);
    let deletable = move |fid: &str| cmd.can_delete_file(fid);
    let file = Signal::derive(move || e.task_files.get(&id.get_value()));
    let hovering = RwSignal::new(false);
    let menu_open = RwSignal::new(false);
    let show_menu = Signal::derive(move || hovering.get() || menu_open.get());
    let tooltip = Signal::derive(move || {
        file.with(|f| f.as_ref().map(|f| display_name(&f.name)))
            .unwrap_or_default()
    });
    let is_image = move || file.with(|f| f.as_ref().map(file_kind)) == Some(FileKind::Image);
    view! {
        <Tooltip content=tooltip size=TooltipSize::Sm open_delay=500>
            <div
                class="pl-thumb"
                data-image=move || is_image().then_some("")
                on:mouseenter=move |_| hovering.set(true)
                on:mouseleave=move |_| hovering.set(false)
                on:click=move |_| on_open.run(id.get_value())
            >
                {move || {
                    if is_image() {
                        view! {
                            <img class="pl-thumb__image" src=file.with(|f| f.as_ref().map(|f| thumb(&f.src, 256))).unwrap_or_default() alt="" loading="lazy" />
                            <div class="pl-thumb__overlay" data-show=move || hovering.get().then_some("")></div>
                        }
                            .into_any()
                    } else {
                        view! { <FileBox file=file hovering=Signal::from(hovering) /> }.into_any()
                    }
                }}
                <div class="pl-thumb__menu" data-show=move || show_menu.get().then_some("") on:click=|ev| ev.stop_propagation()>
                    <Menu open=menu_open placement=Placement::BottomEnd>
                        <MenuTrigger slot>
                            <IconButton
                                label="Attachment button"
                                variant=ButtonVariant::Ghost
                                size=ButtonSize::Sm
                                light=true
                                class="pl-thumb__menu-btn"
                            >
                                <Icon icon=IconName::ChevronDown inherit=true />
                            </IconButton>
                        </MenuTrigger>
                        <MenuItem on_select=move || {
                            if let Some(f) = file.get_untracked() {
                                download(&f);
                            }
                        }>"Download"</MenuItem>
                        <Show when=is_image>
                            <MenuItem on_select=move || {
                                if let Some(f) = file.get_untracked() {
                                    crate::features::media::links::set_task_cover(f.task_id.clone(), Some(f.src.clone()));
                                }
                            }>"Use as cover image"</MenuItem>
                        </Show>
                        <MenuItem class="pl-menu-item--alert" disabled=Signal::derive(move || !deletable(&id.get_value())) on_select=move || on_delete.run(id.get_value())>
                            "Delete"
                        </MenuItem>
                    </Menu>
                </div>
            </div>
        </Tooltip>
    }
}

/// Trigger a browser download of `f`.
#[allow(unused_variables)]
pub fn download(f: &TaskFile) {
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
}

/// The dashed "+" box that opens the attach menu.
#[component]
pub fn NewBox() -> impl IntoView {
    view! {
        <div class="pl-new-box" role="button" aria-label="Attach a file">
            <Icon icon=IconName::Plus color="fg.muted" />
        </div>
    }
}
