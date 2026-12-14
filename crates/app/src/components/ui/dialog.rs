//! `components/ui/dialog` (modal).
//!
//! ```ignore
//! let open = RwSignal::new(false);
//! <Dialog open=open>
//!     <DialogHeader><DialogTitle>"Invite"</DialogTitle></DialogHeader>
//!     <DialogCloseButton />
//!     <DialogBody>...</DialogBody>
//!     <DialogFooter><Button on:click=move |_| open.set(false)>"Cancel"</Button></DialogFooter>
//! </Dialog>
//! ```
//! Escape and a click on the backdrop close it; focus moves into the dialog and
//! back to the previously focused element on close.

use leptos::{ev, html, portal::Portal, prelude::*};
use wasm_bindgen::JsCast;

use super::{IconButton, button::ButtonVariant, icon::CLOSE_SVG};

#[derive(Clone, Copy)]
pub struct DialogCtx {
    pub open: RwSignal<bool>,
}

/// Shared modal plumbing: Escape closes, focus restore.
pub(super) fn use_modal(
    open: RwSignal<bool>,
    close_on_escape: bool,
    content_ref: NodeRef<html::Div>,
) {
    let handle = StoredValue::new(None::<WindowListenerHandle>);
    // The effect's own value remembers the element to refocus (effects only run in the
    // browser, so no thread-bound storage is created during SSR).
    Effect::new(move |prev: Option<Option<web_sys::HtmlElement>>| {
        if open.get() {
            if close_on_escape {
                let h = window_event_listener(ev::keydown, move |e| {
                    if e.key() == "Escape" {
                        open.set(false);
                    }
                });
                handle.set_value(Some(h));
            }
            document().active_element().and_then(|e| e.dyn_into().ok())
        } else {
            if let Some(h) = handle.try_update_value(Option::take).flatten() {
                h.remove();
            }
            if let Some(Some(el)) = prev {
                let _ = el.focus();
            }
            None
        }
    });
    Effect::new(move |_| {
        if let Some(el) = content_ref.get() {
            let _ = el.focus();
        }
    });
    on_cleanup(move || {
        if let Some(h) = handle.try_update_value(Option::take).flatten() {
            h.remove();
        }
    });
}

#[component]
pub fn Dialog(
    open: RwSignal<bool>,
    /// "xs" | "sm" | "md" (default) | "lg" | "xl" | "full"
    #[prop(into, optional)]
    size: Option<&'static str>,
    /// Vertically centered (`placement="center"`); default is top with a 4rem margin.
    #[prop(optional)]
    centered: bool,
    #[prop(optional)] keep_open_on_backdrop: bool,
    #[prop(into, optional)] class: String,
    #[prop(into, optional)] style: String,
    children: ChildrenFn,
) -> impl IntoView {
    let content_ref = NodeRef::<html::Div>::new();
    use_modal(open, true, content_ref);
    let size_class = match size {
        Some("xs") => "pl-dialog--xs",
        Some("sm") => "pl-dialog--sm",
        Some("lg") => "pl-dialog--lg",
        Some("xl") => "pl-dialog--xl",
        Some("full") => "pl-dialog--full",
        _ => "pl-dialog--md",
    };
    let children = StoredValue::new(children);
    let class = StoredValue::new(class);
    let style = StoredValue::new(style);
    view! {
        <Show when=move || open.get()>
            {
                view! {
                    <Portal>
                        <div class="pl-dialog-backdrop"></div>
                        <div
                            class=super::cx([
                                "pl-dialog-positioner",
                                if centered { "pl-dialog-positioner--center" } else { "" },
                            ])
                            on:click=move |ev| {
                                if !keep_open_on_backdrop && ev.target() == ev.current_target() {
                                    open.set(false);
                                }
                            }
                        >
                            <div
                                node_ref=content_ref
                                class=super::cx(["pl-dialog", size_class, &class.get_value()])
                                style=style.get_value()
                                role="dialog"
                                aria-modal="true"
                                tabindex="-1"
                                data-pl-layer="dialog"
                            >
                                {move || {
                                    provide_context(DialogCtx { open });
                                    children.with_value(|c| c())
                                }}
                            </div>
                        </div>
                    </Portal>
                }
            }
        </Show>
    }
}

#[component]
pub fn DialogHeader(children: Children) -> impl IntoView {
    view! { <div class="pl-dialog__header">{children()}</div> }
}

#[component]
pub fn DialogTitle(children: Children) -> impl IntoView {
    view! { <h2 class="pl-dialog__title">{children()}</h2> }
}

#[component]
pub fn DialogBody(#[prop(into, optional)] style: String, children: Children) -> impl IntoView {
    view! { <div class="pl-dialog__body" style=style>{children()}</div> }
}

#[component]
pub fn DialogFooter(children: Children) -> impl IntoView {
    view! { <div class="pl-dialog__footer">{children()}</div> }
}

/// The ✕ in the top-right corner; closes the nearest dialog or drawer.
#[component]
pub fn DialogCloseButton() -> impl IntoView {
    let ctx = use_context::<DialogCtx>();
    view! {
        <IconButton
            label="Close"
            variant=ButtonVariant::Ghost
            class="pl-dialog__close"
            on:click=move |_| {
                if let Some(c) = ctx {
                    c.open.set(false);
                }
            }
        >
            <span style="width:1.25em;height:1.25em;display:inline-flex" inner_html=CLOSE_SVG></span>
        </IconButton>
    }
}
