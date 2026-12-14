//! Media in the app: image uploads (avatars, workspace icons, project covers),
//! the upload tray, link attachments and cloud pickers, drop targets, and the
//! media store (workspace icons, project and board covers).
//!
//! Contract: [`ImageUpload`] is used by other features (e.g. the settings
//! page's avatar); keep its signature stable (new props are optional).

// Browser-only code is compiled out of the server build.
#![cfg_attr(not(feature = "hydrate"), allow(unused, dead_code))]

pub mod drop;
#[cfg(feature = "hydrate")]
pub mod js;
pub mod links;
pub mod store;
pub mod uploads;

use leptos::{ev, prelude::*};
use serde::Deserialize;

pub use store::{MediaState, MediaSync, download_url, provide_media, thumb, use_media};

use crate::components::ui::{
    Button, ButtonSize, ButtonVariant, Dialog, DialogBody, DialogCloseButton, DialogFooter,
    DialogHeader, DialogTitle, Icon, IconName, IconSize, Palette,
};

/// What an uploaded image is for (decides endpoint, size limits and crop).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImagePurpose {
    Avatar,
    WorkspaceIcon,
    ProjectCover,
}

impl ImagePurpose {
    fn as_str(self) -> &'static str {
        match self {
            ImagePurpose::Avatar => "avatar",
            ImagePurpose::WorkspaceIcon => "workspace_icon",
            ImagePurpose::ProjectCover => "project_cover",
        }
    }

    /// Crop frame (width, height) in CSS px.
    fn frame(self) -> (f64, f64) {
        match self {
            ImagePurpose::ProjectCover => (480.0, 160.0),
            _ => (280.0, 280.0),
        }
    }

    fn label(self) -> &'static str {
        match self {
            ImagePurpose::Avatar => "profile photo",
            ImagePurpose::WorkspaceIcon => "workspace icon",
            ImagePurpose::ProjectCover => "cover image",
        }
    }
}

/// The server's default image limit (`IMAGE_UPLOAD_MAX_BYTES`, 5 MiB); the
/// server checks again with its configured value.
pub const IMAGE_MAX_BYTES: f64 = 5.0 * 1024.0 * 1024.0;
const IMAGE_TYPES: &str = "image/png,image/jpeg,image/gif,image/webp";

/// Why a picked image can't be uploaded.
pub fn image_reject_reason(mime: &str, size: f64) -> Option<String> {
    if !matches!(
        mime,
        "image/png" | "image/jpeg" | "image/gif" | "image/webp"
    ) {
        return Some("Choose a PNG, JPEG, GIF or WebP image.".into());
    }
    if size > IMAGE_MAX_BYTES {
        return Some("The image is larger than 5 MB.".into());
    }
    None
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Uploaded {
    src: String,
}

/// Crop state: the image's natural size, zoom and offset in the frame.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
struct Crop {
    w: f64,
    h: f64,
    zoom: f64,
    ox: f64,
    oy: f64,
}

impl Crop {
    fn scale(&self, frame: (f64, f64)) -> f64 {
        let base = (frame.0 / self.w).max(frame.1 / self.h);
        base * self.zoom
    }

    fn clamp(mut self, frame: (f64, f64)) -> Self {
        let s = self.scale(frame);
        let (dw, dh) = (self.w * s, self.h * s);
        self.ox = self.ox.clamp(frame.0 - dw, 0.0);
        self.oy = self.oy.clamp(frame.1 - dh, 0.0);
        self
    }

    fn centered(w: f64, h: f64, frame: (f64, f64)) -> Self {
        let c = Crop {
            w,
            h,
            zoom: 1.0,
            ox: 0.0,
            oy: 0.0,
        };
        let s = c.scale(frame);
        Crop {
            ox: (frame.0 - w * s) / 2.0,
            oy: (frame.1 - h * s) / 2.0,
            ..c
        }
    }

    /// Zoom around the frame's center.
    fn zoomed(self, zoom: f64, frame: (f64, f64)) -> Self {
        let s = self.scale(frame);
        let cx = (frame.0 / 2.0 - self.ox) / s;
        let cy = (frame.1 / 2.0 - self.oy) / s;
        let next = Crop {
            zoom: zoom.clamp(1.0, 4.0),
            ..self
        };
        let s2 = next.scale(frame);
        Crop {
            ox: frame.0 / 2.0 - cx * s2,
            oy: frame.1 / 2.0 - cy * s2,
            ..next
        }
        .clamp(frame)
    }

    /// The crop rectangle in the image's pixels.
    fn rect(&self, frame: (f64, f64)) -> (u32, u32, u32, u32) {
        let s = self.scale(frame);
        let x = (-self.ox / s).max(0.0);
        let y = (-self.oy / s).max(0.0);
        let w = (frame.0 / s).min(self.w - x);
        let h = (frame.1 / s).min(self.h - y);
        (
            x.round() as u32,
            y.round() as u32,
            w.round() as u32,
            h.round() as u32,
        )
    }
}

/// A button/drop zone that uploads one image and reports its public URL.
///
/// Drag an image onto it or browse; the image is previewed in a crop dialog
/// (square for avatars and workspace icons, a 3:1 banner for project covers;
/// drag to move, zoom with the slider, the wheel or +/-), then uploaded to
/// `POST /api/media/images` with progress. The server checks, auto-orients,
/// strips metadata and stores it; `on_uploaded` gets its URL.
#[component]
pub fn ImageUpload(
    purpose: ImagePurpose,
    /// Called with the stored image's URL after a successful upload.
    #[prop(into)]
    on_uploaded: Callback<String>,
    /// Current image URL, shown as a preview.
    #[prop(into, optional)]
    current: Signal<Option<String>>,
    /// Workspace of a workspace icon (default: the current workspace).
    #[prop(into, optional)]
    workspace_id: Option<Signal<String>>,
    /// Project of a project cover.
    #[prop(into, optional)]
    project_id: Option<Signal<String>>,
    /// Called when the user removes the image ("Remove" shown when given).
    #[prop(into, optional)]
    on_remove: Option<Callback<()>>,
    #[prop(into, optional)] class: String,
) -> impl IntoView {
    let frame = purpose.frame();
    let dialog = RwSignal::new(false);
    let preview_url = RwSignal::new(None::<String>);
    let file = StoredValue::new(None::<send_wrapper::SendWrapper<wasm_bindgen::JsValue>>);
    let crop = RwSignal::new(Crop::default());
    let progress = RwSignal::new(None::<u32>);
    let error = RwSignal::new(None::<String>);
    let over = RwSignal::new(false);
    let upload_key = RwSignal::new(None::<u64>);
    let tray = uploads::use_uploads();
    let component_owner = StoredValue::new(Owner::current());
    // The upload's progress as the tray reports it.
    let percent = Signal::derive(move || {
        upload_key
            .get()
            .and_then(|k| {
                tray.items
                    .with(|v| v.iter().find(|i| i.key == k).map(|i| i.progress))
            })
            .unwrap_or(0)
    });
    let drag = StoredValue::new(None::<(f64, f64, f64, f64)>);
    let g = use_context::<crate::state::global::GlobalState>();

    // Revoke the preview's object URL when it changes or the component goes away.
    #[cfg(feature = "hydrate")]
    {
        Effect::new(move |prev: Option<Option<String>>| {
            let cur = preview_url.get();
            if let Some(Some(p)) = prev
                && Some(&p) != cur.as_ref()
            {
                js::pl_media_revoke(&p);
            }
            cur
        });
        on_cleanup(move || {
            if let Some(Some(p)) = preview_url.try_get_untracked() {
                js::pl_media_revoke(&p);
            }
        });
    }

    #[allow(unused_variables)]
    let choose = move |f: wasm_bindgen::JsValue| {
        #[cfg(feature = "hydrate")]
        {
            use crate::features::editor::bindings as b;
            error.set(None);
            progress.set(None);
            if let Some(reason) = image_reject_reason(&b::pl_file_type(&f), b::pl_file_size(&f)) {
                error.set(Some(reason));
                dialog.set(true);
                preview_url.set(None);
                return;
            }
            let url = js::pl_media_object_url(&f);
            file.set_value(Some(send_wrapper::SendWrapper::new(f)));
            preview_url.set(Some(url.clone()));
            crop.set(Crop::default());
            dialog.set(true);
            js::image_size(&url, move |w, h| {
                if w <= 0.0 || h <= 0.0 {
                    error.try_set(Some("This image can't be read.".into()));
                    return;
                }
                crop.try_set(Crop::centered(w, h, frame));
            });
        }
    };
    let browse = move || {
        #[cfg(feature = "hydrate")]
        js::pick_files(IMAGE_TYPES, false, move |files| {
            if let Some(f) = files.into_iter().next() {
                choose(f);
            }
        });
    };
    let upload = move || {
        #[cfg(feature = "hydrate")]
        {
            let Some(f) = file.get_value() else { return };
            if progress.get_untracked().is_some() {
                return;
            }
            let c = crop.get_untracked();
            let mut fields: Vec<(&str, String)> = vec![("purpose", purpose.as_str().to_owned())];
            match purpose {
                ImagePurpose::WorkspaceIcon => fields.push((
                    "workspaceId",
                    workspace_id
                        .map(|w| w.get_untracked())
                        .or_else(|| g.and_then(|g| untrack(|| g.workspace_id())))
                        .unwrap_or_default(),
                )),
                ImagePurpose::ProjectCover => fields.push((
                    "projectId",
                    project_id.map(|p| p.get_untracked()).unwrap_or_default(),
                )),
                ImagePurpose::Avatar => {}
            }
            if c.w > 0.0 {
                let (x, y, w, h) = c.rect(frame);
                fields.push(("cropX", x.to_string()));
                fields.push(("cropY", y.to_string()));
                fields.push(("cropWidth", w.to_string()));
                fields.push(("cropHeight", h.to_string()));
            }
            error.set(None);
            progress.set(Some(0));
            // Upload callbacks run outside the reactive owner: re-enter it for
            // callers that read context (stores, toasts).
            let owner = component_owner.get_value();
            let key = uploads::start_upload(
                tray,
                "/api/media/images",
                fields,
                (*f).clone(),
                format!("Uploading a {}", purpose.label()),
                None,
                move |r| {
                    progress.try_set(None);
                    upload_key.try_set(None);
                    match r.and_then(|b| {
                        serde_json::from_str::<Uploaded>(&b).map_err(|e| e.to_string())
                    }) {
                        Ok(u) => {
                            dialog.try_set(false);
                            match &owner {
                                Some(o) => o.with(|| on_uploaded.run(u.src)),
                                None => on_uploaded.run(u.src),
                            }
                        }
                        Err(e) if e == "cancelled" => {}
                        Err(e) => {
                            error.try_set(Some(e));
                        }
                    }
                },
            );
            upload_key.set(Some(key));
        }
    };
    let cancel = move || {
        if let Some(k) = upload_key.get_untracked() {
            tray.cancel(k);
        }
        progress.set(None);
        dialog.set(false);
    };

    let on_drop = move |ev: ev::DragEvent| {
        ev.prevent_default();
        over.set(false);
        #[cfg(feature = "hydrate")]
        if let Some(f) = js::event_files(&ev).into_iter().next() {
            choose(f);
        }
    };
    let shape = match purpose {
        ImagePurpose::Avatar => "round",
        ImagePurpose::WorkspaceIcon => "square",
        ImagePurpose::ProjectCover => "wide",
    };
    let set_zoom = move |z: f64| crop.update(|c| *c = c.zoomed(z, frame));

    view! {
        <div
            class=crate::components::ui::cx(["pl-image-upload", &format!("pl-image-upload--{shape}"), &class])
            data-over=move || over.get().then_some("")
            on:dragover=move |ev: ev::DragEvent| {
                ev.prevent_default();
                over.set(true);
            }
            on:dragleave=move |_| over.set(false)
            on:drop=on_drop
        >
            <button
                type="button"
                class="pl-image-upload__preview"
                aria-label=format!("Upload a {}", purpose.label())
                on:click=move |_| browse()
            >
                {move || match current.get().filter(|s| !s.is_empty()) {
                    Some(src) => view! { <img src=thumb(&src, 256) alt="" /> }.into_any(),
                    None => view! { <Icon icon=IconName::ImageAlt size=IconSize::Xl2 color="fg.muted" /> }.into_any(),
                }}
                <span class="pl-image-upload__overlay">
                    <Icon icon=IconName::Pencil size=IconSize::Md inherit=true />
                </span>
            </button>
            <div class="pl-image-upload__body">
                <div class="pl-image-upload__actions">
                    <Button size=ButtonSize::Sm variant=ButtonVariant::Outline on:click=move |_| browse()>
                        {move || if current.with(|c| c.as_ref().is_some_and(|s| !s.is_empty())) { "Change" } else { "Upload image" }}
                    </Button>
                    {on_remove.map(|cb| view! {
                        <Show when=move || current.with(|c| c.as_ref().is_some_and(|s| !s.is_empty()))>
                            <Button size=ButtonSize::Sm variant=ButtonVariant::Ghost on:click=move |_| cb.run(())>"Remove"</Button>
                        </Show>
                    })}
                </div>
                <p class="pl-image-upload__hint">"Drop an image here or browse · PNG, JPEG, GIF or WebP, up to 5 MB"</p>
            </div>
        </div>
        <Dialog open=dialog size="md" class="pl-image-crop">
            <DialogHeader>
                <DialogTitle>{format!("Upload a {}", purpose.label())}</DialogTitle>
                <DialogCloseButton />
            </DialogHeader>
            <DialogBody>
                {move || error.get().map(|e| view! { <p class="pl-image-crop__error" role="alert">{e}</p> })}
                {move || preview_url.get().map(|url| view! {
                    <div
                        class=format!("pl-image-crop__frame pl-image-crop__frame--{shape}")
                        style=format!("width:{}px;height:{}px", frame.0, frame.1)
                        tabindex="0"
                        aria-label="Crop area: drag or use the arrow keys to move, + and − to zoom"
                        on:pointerdown=move |ev: ev::PointerEvent| {
                            let c = crop.get_untracked();
                            drag.set_value(Some((f64::from(ev.client_x()), f64::from(ev.client_y()), c.ox, c.oy)));
                            #[cfg(feature = "hydrate")]
                            {
                                use wasm_bindgen::JsCast;
                                if let Some(el) = ev.current_target().and_then(|t| t.dyn_into::<web_sys::Element>().ok()) {
                                    let _ = el.set_pointer_capture(ev.pointer_id());
                                }
                            }
                        }
                        on:pointermove=move |ev: ev::PointerEvent| {
                            if let Some((sx, sy, ox, oy)) = drag.get_value() {
                                let dx = f64::from(ev.client_x()) - sx;
                                let dy = f64::from(ev.client_y()) - sy;
                                crop.update(|c| *c = Crop { ox: ox + dx, oy: oy + dy, ..*c }.clamp(frame));
                            }
                        }
                        on:pointerup=move |_| drag.set_value(None)
                        on:pointercancel=move |_| drag.set_value(None)
                        on:wheel=move |ev: ev::WheelEvent| {
                            ev.prevent_default();
                            let z = crop.get_untracked().zoom * if ev.delta_y() < 0.0 { 1.1 } else { 1.0 / 1.1 };
                            set_zoom(z);
                        }
                        on:keydown=move |ev: ev::KeyboardEvent| {
                            let step = 10.0;
                            let (dx, dy) = match ev.key().as_str() {
                                "ArrowLeft" => (step, 0.0),
                                "ArrowRight" => (-step, 0.0),
                                "ArrowUp" => (0.0, step),
                                "ArrowDown" => (0.0, -step),
                                "+" | "=" => { set_zoom(crop.get_untracked().zoom * 1.1); return; }
                                "-" | "_" => { set_zoom(crop.get_untracked().zoom / 1.1); return; }
                                _ => return,
                            };
                            ev.prevent_default();
                            crop.update(|c| *c = Crop { ox: c.ox + dx, oy: c.oy + dy, ..*c }.clamp(frame));
                        }
                    >
                        <img
                            class="pl-image-crop__image"
                            src=url
                            alt=""
                            draggable="false"
                            style=move || {
                                let c = crop.get();
                                if c.w <= 0.0 {
                                    return "visibility:hidden".to_owned();
                                }
                                let s = c.scale(frame);
                                format!("width:{}px;height:{}px;transform:translate({}px,{}px)", c.w * s, c.h * s, c.ox, c.oy)
                            }
                        />
                    </div>
                    <label class="pl-image-crop__zoom">
                        <span>"Zoom"</span>
                        <input
                            type="range"
                            min="1"
                            max="4"
                            step="0.01"
                            prop:value=move || crop.get().zoom.to_string()
                            on:input=move |ev| {
                                if let Ok(z) = event_target_value(&ev).parse::<f64>() {
                                    set_zoom(z);
                                }
                            }
                        />
                    </label>
                })}
                {move || progress.get().map(|_| view! {
                    <div class="pl-progress pl-image-crop__progress" role="progressbar" aria-valuenow=move || percent.get().to_string() aria-valuemin="0" aria-valuemax="100">
                        <div class="pl-progress__range" style=move || format!("width:{}%", percent.get().max(4))></div>
                    </div>
                })}
            </DialogBody>
            <DialogFooter>
                <Button variant=ButtonVariant::Outline size=ButtonSize::Sm on:click=move |_| cancel()>"Cancel"</Button>
                <Button
                    palette=Palette::Teal
                    size=ButtonSize::Sm
                    loading=Signal::derive(move || progress.get().is_some())
                    disabled=Signal::derive(move || preview_url.with(Option::is_none) || crop.with(|c| c.w <= 0.0))
                    on:click=move |_| upload()
                >
                    "Save"
                </Button>
            </DialogFooter>
        </Dialog>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crop_rect_follows_zoom_and_pan() {
        let frame = (280.0, 280.0);
        let c = Crop::centered(1000.0, 500.0, frame);
        // Fits the short side: the middle 500×500 square.
        assert_eq!(c.rect(frame), (250, 0, 500, 500));
        let z = c.zoomed(2.0, frame);
        assert_eq!(z.rect(frame), (375, 125, 250, 250));
        let moved = Crop { ox: 0.0, ..z }.clamp(frame);
        assert_eq!(moved.rect(frame).0, 0);
        // Panning can't leave the image.
        let far = Crop {
            ox: 99999.0,
            oy: -99999.0,
            ..z
        }
        .clamp(frame);
        let (x, y, w, h) = far.rect(frame);
        assert_eq!((x, w), (0, 250));
        assert_eq!(y + h, 500);
        let cover = (480.0, 160.0);
        assert_eq!(
            Crop::centered(1200.0, 800.0, cover).rect(cover),
            (0, 200, 1200, 400)
        );
        assert!(image_reject_reason("image/svg+xml", 10.0).is_some());
        assert!(image_reject_reason("image/png", 6.0 * 1024.0 * 1024.0).is_some());
        assert!(image_reject_reason("image/webp", 1000.0).is_none());
    }
}

/// `setWorkspaceIcon` / `setProjectCover` (optimistic; `None` clears).
#[allow(unused_variables)]
fn set_image(kind: &'static str, id: String, src: Option<String>) {
    #[cfg(feature = "hydrate")]
    {
        use serde_json::json;
        let Some(m) = use_media() else { return };
        let toasts = crate::components::ui::use_toasts();
        let rid = crate::realtime::request_id();
        let map = if kind == "workspace" {
            m.workspace_icons
        } else {
            m.project_covers
        };
        let prev = map.with_untracked(|c| c.get(&id).cloned());
        map.update(|c| match &src {
            Some(s) => {
                c.insert(id.clone(), s.clone());
            }
            None => {
                c.remove(&id);
            }
        });
        let (doc, input, field) = if kind == "workspace" {
            (
                store::set_workspace_icon_mutation(),
                json!({ "input": { "workspaceId": id, "src": src, "requestId": rid } }),
                "setWorkspaceIcon",
            )
        } else {
            (
                store::set_project_cover_mutation(),
                json!({ "input": { "projectId": id, "src": src, "requestId": rid } }),
                "setProjectCover",
            )
        };
        leptos::task::spawn_local(async move {
            match crate::api::gql::<serde_json::Value>(&doc, input).await {
                Ok(v) => {
                    if let Ok(media) =
                        serde_json::from_value::<store::WorkspaceMedia>(v[field].clone())
                    {
                        m.apply(media);
                    }
                }
                Err(e) => {
                    map.update(|c| match prev {
                        Some(p) => {
                            c.insert(id, p);
                        }
                        None => {
                            c.remove(&id);
                        }
                    });
                    toasts.error(
                        "Couldn't change the image",
                        crate::api::handle_error(e).to_string(),
                    );
                }
            }
        });
    }
}

/// Set or clear the workspace's icon.
pub fn set_workspace_icon(workspace_id: String, src: Option<String>) {
    set_image("workspace", workspace_id, src);
}

/// Set or clear a project's cover image.
pub fn set_project_cover(project_id: String, src: Option<String>) {
    set_image("project", project_id, src);
}

/// The workspace's icon (nothing when it has none: callers keep their fallback).
#[component]
pub fn WorkspaceIcon(
    #[prop(into)] workspace_id: Signal<String>,
    /// Size in px.
    #[prop(optional)]
    size: Option<u32>,
    #[prop(into, optional)] class: String,
) -> impl IntoView {
    let m = use_media();
    let size = size.unwrap_or(24);
    let src = move || m.and_then(|m| m.workspace_icon(&workspace_id.get()));
    view! {
        {move || src().map(|s| view! {
            <img
                class=crate::components::ui::cx(["pl-workspace-icon", &class])
                src=thumb(&s, if size > 64 { 256 } else { 64 })
                alt=""
                width=size
                height=size
                style=format!("width:{size}px;height:{size}px")
            />
        })}
    }
}

/// Workspace overview: upload / change / remove the workspace icon.
#[component]
pub fn WorkspaceIconSetting() -> impl IntoView {
    let g = expect_context::<crate::state::global::GlobalState>();
    let m = use_media();
    let ws = Signal::derive(move || g.workspace_id().unwrap_or_default());
    let current = Signal::derive(move || m.and_then(|m| m.workspace_icon(&ws.get())));
    view! {
        <ImageUpload
            purpose=ImagePurpose::WorkspaceIcon
            current=current
            workspace_id=ws
            on_uploaded=Callback::new(move |src: String| set_workspace_icon(ws.get_untracked(), Some(src)))
            on_remove=Callback::new(move |_| set_workspace_icon(ws.get_untracked(), None))
        />
    }
}

/// Project overview: the cover banner (when set) and its upload control.
#[component]
pub fn ProjectCoverSetting(#[prop(into)] project_id: Signal<String>) -> impl IntoView {
    let m = use_media();
    let current = Signal::derive(move || m.and_then(|m| m.project_cover(&project_id.get())));
    view! {
        {move || current.get().map(|src| view! {
            <img class="pl-project-cover" src=thumb(&src, 1024) alt="" />
        })}
        <ImageUpload
            purpose=ImagePurpose::ProjectCover
            current=current
            project_id=project_id
            on_uploaded=Callback::new(move |src: String| set_project_cover(project_id.get_untracked(), Some(src)))
            on_remove=Callback::new(move |_| set_project_cover(project_id.get_untracked(), None))
            class="pl-image-upload--inline"
        />
    }
}
