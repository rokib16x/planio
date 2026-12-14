//! File drop targets: `dragenter`/`dragover`/`dragleave`/`drop` handlers that
//! only react to drags carrying files (in-app drags use pointer events), with
//! an `over` flag for the drop overlay.
//!
//! ```ignore
//! let drop = DropTarget::new();
//! view! {
//!     <div
//!         on:dragenter=move |ev| drop.enter(&ev)
//!         on:dragover=move |ev| drop.over(&ev)
//!         on:dragleave=move |ev| drop.leave(&ev)
//!         on:drop=move |ev| { let files = drop.drop(&ev); … }
//!         data-file-drop=move || drop.active.get().then_some("")
//!     >
//! }
//! ```

use leptos::{ev::DragEvent, prelude::*};
use wasm_bindgen::JsValue;

#[derive(Clone, Copy)]
pub struct DropTarget {
    /// A file drag is over the target.
    pub active: RwSignal<bool>,
    depth: StoredValue<i32>,
}

impl Default for DropTarget {
    fn default() -> Self {
        Self::new()
    }
}

#[allow(unused_variables)]
fn has_files(ev: &DragEvent) -> bool {
    #[cfg(feature = "hydrate")]
    {
        super::js::drag_has_files(ev)
    }
    #[cfg(not(feature = "hydrate"))]
    {
        false
    }
}

impl DropTarget {
    pub fn new() -> Self {
        Self {
            active: RwSignal::new(false),
            depth: StoredValue::new(0),
        }
    }

    pub fn enter(&self, ev: &DragEvent) {
        if !has_files(ev) {
            return;
        }
        ev.prevent_default();
        self.depth.update_value(|d| *d += 1);
        self.active.set(true);
    }

    pub fn over(&self, ev: &DragEvent) {
        if !has_files(ev) {
            return;
        }
        // Allow the drop (and show the copy cursor).
        ev.prevent_default();
        #[cfg(feature = "hydrate")]
        super::js::pl_media_drop_effect(ev, "copy");
        if !self.active.get_untracked() {
            self.active.set(true);
        }
    }

    pub fn leave(&self, ev: &DragEvent) {
        if !has_files(ev) {
            return;
        }
        self.depth.update_value(|d| *d = (*d - 1).max(0));
        if self.depth.get_value() == 0 {
            self.active.set(false);
        }
    }

    /// The dropped files (empty for other drops, or when an inner handler,
    /// e.g. an editor, already took them).
    pub fn drop(&self, ev: &DragEvent) -> Vec<JsValue> {
        let was = self.active.get_untracked();
        self.depth.set_value(0);
        self.active.set(false);
        if !was || ev.default_prevented() || !has_files(ev) {
            return Vec::new();
        }
        ev.prevent_default();
        ev.stop_propagation();
        #[cfg(feature = "hydrate")]
        {
            super::js::event_files(ev)
        }
        #[cfg(not(feature = "hydrate"))]
        {
            Vec::new()
        }
    }
}

/// Files pasted (clipboard) unless an inner handler took the paste.
#[allow(unused_variables)]
pub fn pasted_files(ev: &leptos::ev::ClipboardEvent) -> Vec<JsValue> {
    if ev.default_prevented() {
        return Vec::new();
    }
    #[cfg(feature = "hydrate")]
    {
        let files = super::js::event_files(ev);
        if !files.is_empty() {
            ev.prevent_default();
        }
        files
    }
    #[cfg(not(feature = "hydrate"))]
    {
        Vec::new()
    }
}

/// The overlay shown over a drop target while files are dragged over it.
#[component]
pub fn DropOverlay(
    target: DropTarget,
    #[prop(into)] label: String,
    #[prop(optional)] compact: bool,
) -> impl IntoView {
    view! {
        <Show when=move || target.active.get()>
            <div class=if compact { "pl-drop-overlay pl-drop-overlay--compact" } else { "pl-drop-overlay" } aria-hidden="true">
                <span class="pl-drop-overlay__label">{label.clone()}</span>
            </div>
        </Show>
    }
}
