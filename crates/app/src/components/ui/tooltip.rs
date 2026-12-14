//! `components/ui/tooltip`.
//!
//! Styling: gray.fg background, white xs text, centered,
//! `py 2 px 4`, rounded md, optional fixed widths (`sm` 120px, `md` 160px, `lg` 200px).
//! Opens on hover/focus after `open_delay` ms (zag default 1000; pass 0 for immediate).

use std::time::Duration;

use leptos::{
    html,
    leptos_dom::helpers::{TimeoutHandle, set_timeout_with_handle},
    portal::Portal,
    prelude::*,
};

use super::overlay::{Placement, anchored_style};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TooltipSize {
    Sm,
    Md,
    Lg,
}

#[component]
pub fn Tooltip(
    #[prop(into)] content: Signal<String>,
    #[prop(optional)] size: Option<TooltipSize>,
    #[prop(optional)] placement: Option<Placement>,
    #[prop(optional)] open_delay: Option<u64>,
    #[prop(into, optional)] disabled: Signal<bool>,
    children: Children,
) -> impl IntoView {
    let open = RwSignal::new(false);
    let trigger_ref = NodeRef::<html::Span>::new();
    let position = RwSignal::new(String::new());
    let timer = StoredValue::new(None::<TimeoutHandle>);
    let placement = placement.unwrap_or(Placement::Bottom);
    let delay = open_delay.unwrap_or(1000);

    let clear = move || {
        // `try_*`: the trigger may already be unmounted (owner disposed) when a
        // pointer/focus event or the delayed timer fires.
        if let Some(h) = timer.try_get_value().flatten() {
            h.clear();
        }
        let _ = timer.try_set_value(None);
    };
    let show = move || {
        if disabled.try_get_untracked().unwrap_or(true) {
            return;
        }
        clear();
        let go = move || {
            if let Some(el) = trigger_ref.try_get_untracked().flatten() {
                position.try_set(anchored_style(&el, placement, 6.0).0);
                open.try_set(true);
            }
        };
        if delay == 0 {
            go();
        } else if let Ok(h) = set_timeout_with_handle(go, Duration::from_millis(delay)) {
            let _ = timer.try_set_value(Some(h));
        }
    };
    let hide = move || {
        clear();
        open.set(false);
    };
    on_cleanup(clear);

    let size_class = match size {
        Some(TooltipSize::Sm) => "pl-tooltip--sm",
        Some(TooltipSize::Md) => "pl-tooltip--md",
        Some(TooltipSize::Lg) => "pl-tooltip--lg",
        None => "",
    };

    view! {
        <span
            node_ref=trigger_ref
            class="pl-tooltip-trigger"
            on:pointerenter=move |_| show()
            on:pointerleave=move |_| hide()
            on:focusin=move |_| show()
            on:focusout=move |_| hide()
            on:pointerdown=move |_| hide()
        >
            {children()}
        </span>
        <Show when=move || open.get()>
            <Portal>
                <div
                    class=super::cx(["pl-tooltip", size_class])
                    style=move || position.get()
                    role="tooltip"
                >
                    {move || content.get()}
                </div>
            </Portal>
        </Show>
    }
}
