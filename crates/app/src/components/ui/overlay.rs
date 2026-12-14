//! Shared overlay plumbing for menus, popovers, tooltips, dialogs and drawers:
//! anchored positioning (zag-js style placements, 8px gutter, flip when there is
//! no room) and dismissal (outside pointerdown, Escape).
//!
//! Overlay content is rendered through `<Portal>` only while open, so it never
//! exists in the server HTML; everything here runs in the browser.

use std::sync::atomic::{AtomicUsize, Ordering};

use leptos::{ev, prelude::*};
use wasm_bindgen::JsCast;

/// Where floating content goes relative to its anchor.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Placement {
    #[default]
    BottomStart,
    BottomEnd,
    Bottom,
    TopStart,
    TopEnd,
    Top,
    RightStart,
    LeftStart,
}

impl Placement {
    pub fn name(self) -> &'static str {
        match self {
            Self::BottomStart => "bottom-start",
            Self::BottomEnd => "bottom-end",
            Self::Bottom => "bottom",
            Self::TopStart => "top-start",
            Self::TopEnd => "top-end",
            Self::Top => "top",
            Self::RightStart => "right-start",
            Self::LeftStart => "left-start",
        }
    }
}

pub const GUTTER: f64 = 8.0;

/// A process-unique id for an overlay layer (client-only attributes).
pub fn next_layer_id() -> String {
    static NEXT: AtomicUsize = AtomicUsize::new(1);
    format!("pl-layer-{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

/// Fixed-position CSS for content anchored to `anchor`, and the placement actually used.
pub fn anchored_style(
    anchor: &web_sys::Element,
    placement: Placement,
    gutter: f64,
) -> (String, Placement) {
    let r = anchor.get_bounding_client_rect();
    let doc = document().document_element();
    let vw = doc
        .as_ref()
        .map(|d| d.client_width() as f64)
        .unwrap_or(1024.0);
    let vh = window()
        .inner_height()
        .ok()
        .and_then(|v| v.as_f64())
        .unwrap_or(768.0);

    // Flip vertically when the anchor sits low and there is more room above.
    let space_below = vh - r.bottom();
    let flip_v = space_below < 240.0 && r.top() > space_below;
    let placement = match placement {
        Placement::BottomStart if flip_v => Placement::TopStart,
        Placement::BottomEnd if flip_v => Placement::TopEnd,
        Placement::Bottom if flip_v => Placement::Top,
        Placement::RightStart if vw - r.right() < 220.0 => Placement::LeftStart,
        p => p,
    };
    let below = r.bottom() + gutter;
    let above = vh - r.top() + gutter;
    let center = r.left() + r.width() / 2.0;
    let css = match placement {
        Placement::BottomStart => format!("top:{below}px;left:{}px;", r.left()),
        Placement::BottomEnd => format!("top:{below}px;right:{}px;", vw - r.right()),
        Placement::Bottom => format!("top:{below}px;left:{center}px;translate:-50% 0;"),
        Placement::TopStart => format!("bottom:{above}px;left:{}px;", r.left()),
        Placement::TopEnd => format!("bottom:{above}px;right:{}px;", vw - r.right()),
        Placement::Top => format!("bottom:{above}px;left:{center}px;translate:-50% 0;"),
        Placement::RightStart => format!("top:{}px;left:{}px;", r.top() - 6.0, r.right() + 2.0),
        Placement::LeftStart => format!("top:{}px;right:{}px;", r.top() - 6.0, vw - r.left() + 2.0),
    };
    (css, placement)
}

/// While `open` is true, close it on Escape or on a pointerdown outside the layer
/// `layer_id`, outside its child layers (`data-pl-parent=layer_id`) and outside the
/// element for which `is_anchor` returns true.
pub fn use_dismiss(
    open: RwSignal<bool>,
    layer_id: String,
    is_anchor: impl Fn(&web_sys::Node) -> bool + Clone + 'static,
    on_close: Option<Callback<()>>,
) {
    let handles = StoredValue::new(Vec::<WindowListenerHandle>::new());
    let remove =
        move || handles.update_value(|hs| hs.drain(..).for_each(WindowListenerHandle::remove));
    Effect::new(move |_| {
        if !open.get() {
            remove();
            return;
        }
        let id = layer_id.clone();
        let is_anchor = is_anchor.clone();
        let close = move || {
            open.set(false);
            if let Some(cb) = on_close {
                cb.run(());
            }
        };
        let down = window_event_listener(ev::pointerdown, move |e| {
            let Some(target) = e
                .target()
                .and_then(|t| t.dyn_into::<web_sys::Element>().ok())
            else {
                return;
            };
            if is_anchor(target.unchecked_ref()) {
                return;
            }
            if let Ok(Some(layer)) = target.closest("[data-pl-layer]") {
                let lid = layer.get_attribute("data-pl-layer").unwrap_or_default();
                let parent = layer.get_attribute("data-pl-parent").unwrap_or_default();
                if lid == id || parent == id {
                    return;
                }
            }
            close();
        });
        let key = window_event_listener(ev::keydown, move |e| {
            if e.key() == "Escape" {
                close();
            }
        });
        handles.update_value(|hs| {
            hs.push(down);
            hs.push(key);
        });
    });
    on_cleanup(remove);
}

/// Focusable, enabled menu items inside `container`, in DOM order.
pub fn items_in(container: &web_sys::Element, selector: &str) -> Vec<web_sys::HtmlElement> {
    let mut out = Vec::new();
    if let Ok(list) = container.query_selector_all(selector) {
        for i in 0..list.length() {
            if let Some(el) = list
                .item(i)
                .and_then(|n| n.dyn_into::<web_sys::HtmlElement>().ok())
            {
                out.push(el);
            }
        }
    }
    out
}

/// Roving focus for ArrowUp/ArrowDown/Home/End over `items`. Returns true if handled.
pub fn roving_focus(key: &str, items: &[web_sys::HtmlElement]) -> bool {
    if items.is_empty() {
        return false;
    }
    let active = document().active_element();
    let current = items.iter().position(|el| {
        active
            .as_ref()
            .is_some_and(|a| a == el.unchecked_ref::<web_sys::Element>())
    });
    let next = match key {
        "ArrowDown" => current.map(|i| (i + 1) % items.len()).unwrap_or(0),
        "ArrowUp" => current
            .map(|i| (i + items.len() - 1) % items.len())
            .unwrap_or(items.len() - 1),
        "Home" => 0,
        "End" => items.len() - 1,
        _ => return false,
    };
    let _ = items[next].focus();
    true
}
