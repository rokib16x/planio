//! `HoverCard` (Chakra hover card): content that opens while the pointer rests on the
//! trigger (`open_delay`, default 700ms) and stays open while the pointer is over the
//! trigger or the content (`close_delay`, default 300ms). Used by the teammate
//! profile card.

use std::time::Duration;

use leptos::{
    html,
    leptos_dom::helpers::{TimeoutHandle, set_timeout_with_handle},
    portal::Portal,
    prelude::*,
};

use super::overlay::{Placement, anchored_style, next_layer_id};

#[slot]
pub struct HoverCardTrigger {
    children: Children,
}

#[component]
pub fn HoverCard(
    hover_card_trigger: HoverCardTrigger,
    #[prop(optional)] placement: Option<Placement>,
    #[prop(optional)] open_delay: Option<u64>,
    #[prop(optional)] close_delay: Option<u64>,
    #[prop(into, optional)] content_class: String,
    #[prop(into, optional)] content_style: String,
    children: ChildrenFn,
) -> impl IntoView {
    let open = RwSignal::new(false);
    let trigger_ref = NodeRef::<html::Span>::new();
    let position = RwSignal::new(String::new());
    let timer = StoredValue::new(None::<TimeoutHandle>);
    let placement = placement.unwrap_or(Placement::BottomStart);
    let layer = StoredValue::new(next_layer_id());

    let clear = move || {
        if let Some(h) = timer.get_value() {
            h.clear();
        }
        timer.set_value(None);
    };
    let schedule = move |show: bool| {
        clear();
        let delay = if show {
            open_delay.unwrap_or(700)
        } else {
            close_delay.unwrap_or(300)
        };
        let go = move || {
            if show {
                if let Some(el) = trigger_ref.get_untracked() {
                    position.set(anchored_style(&el, placement, 8.0).0);
                    open.set(true);
                }
            } else {
                open.set(false);
            }
        };
        if let Ok(h) = set_timeout_with_handle(go, Duration::from_millis(delay)) {
            timer.set_value(Some(h));
        }
    };
    on_cleanup(clear);
    let children = StoredValue::new(children);
    let content_class = StoredValue::new(content_class);
    let content_style = StoredValue::new(content_style);

    view! {
        <span
            node_ref=trigger_ref
            class="pl-hover-card-trigger"
            on:pointerenter=move |_| schedule(true)
            on:pointerleave=move |_| schedule(false)
            on:pointerdown=move |_| {
                clear();
                open.set(false);
            }
        >
            {(hover_card_trigger.children)()}
        </span>
        <Show when=move || open.get()>
            <Portal>
                <div
                    class=content_class.with_value(|c| super::cx(["pl-hover-card", c]))
                    style=move || format!("{}{}", position.get(), content_style.get_value())
                    data-pl-layer=layer.get_value()
                    on:pointerenter=move |_| clear()
                    on:pointerleave=move |_| schedule(false)
                >
                    {children.with_value(|c| c())}
                </div>
            </Portal>
        </Show>
    }
}
