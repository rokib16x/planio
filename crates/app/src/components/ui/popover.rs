//! `components/ui/popover`: anchored panel with arbitrary content.
//!
//! ```ignore
//! let open = RwSignal::new(false);
//! <Popover open=open placement=Placement::BottomStart>
//!     <PopoverTrigger slot><Button>"Due date"</Button></PopoverTrigger>
//!     <PopoverBody>...</PopoverBody>
//! </Popover>
//! ```
//! Closes on outside click and Escape. Content mounts lazily into `document.body`.

use leptos::{html, portal::Portal, prelude::*};

use super::overlay::{GUTTER, Placement, anchored_style, next_layer_id, use_dismiss};

#[slot]
pub struct PopoverTrigger {
    children: Children,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PopoverSize {
    Xs,
    Sm,
    #[default]
    Md,
    Lg,
}

/// Handle given to popover content (via context) to close the popover.
#[derive(Clone, Copy)]
pub struct PopoverCtx {
    pub open: RwSignal<bool>,
}

pub fn use_popover() -> Option<PopoverCtx> {
    use_context::<PopoverCtx>()
}

#[component]
pub fn Popover(
    popover_trigger: PopoverTrigger,
    #[prop(optional)] placement: Placement,
    #[prop(optional)] open: Option<RwSignal<bool>>,
    #[prop(optional)] size: PopoverSize,
    /// `width: auto` instead of the 20rem default.
    #[prop(optional)]
    auto_width: bool,
    #[prop(into, optional)] content_class: String,
    #[prop(into, optional)] content_style: String,
    #[prop(into, optional)] on_close: Option<Callback<()>>,
    children: ChildrenFn,
) -> impl IntoView {
    let open = open.unwrap_or_else(|| RwSignal::new(false));
    let layer_id = StoredValue::new(next_layer_id());
    let trigger_ref = NodeRef::<html::Span>::new();
    let content_ref = NodeRef::<html::Div>::new();
    let position = RwSignal::new((String::new(), placement));

    use_dismiss(
        open,
        layer_id.get_value(),
        move |node| {
            trigger_ref
                .get_untracked()
                .is_some_and(|t| t.contains(Some(node)))
        },
        on_close,
    );
    // Re-anchor whenever it opens (also when opened from outside).
    Effect::new(move |_| {
        if open.get()
            && let Some(el) = trigger_ref.get_untracked()
        {
            position.set(anchored_style(&el, placement, GUTTER));
        }
    });
    Effect::new(move |_| {
        if let Some(el) = content_ref.get() {
            let _ = el.focus();
        }
    });

    let size_class = match size {
        PopoverSize::Xs => "pl-popover-content--xs",
        PopoverSize::Sm => "pl-popover-content--sm",
        PopoverSize::Md => "",
        PopoverSize::Lg => "pl-popover-content--lg",
    };
    let children = StoredValue::new(children);
    let content_class = StoredValue::new(content_class);
    let content_style = StoredValue::new(content_style);

    view! {
        <span
            node_ref=trigger_ref
            class="pl-popover-trigger"
            aria-haspopup="dialog"
            aria-expanded=move || open.get().to_string()
            on:click=move |ev| {
                ev.stop_propagation();
                open.update(|o| *o = !*o);
            }
        >
            {(popover_trigger.children)()}
        </span>
        <Show when=move || open.get()>
            {
                view! {
                    <Portal>
                        <div
                            node_ref=content_ref
                            class=super::cx([
                                "pl-popover-content",
                                size_class,
                                if auto_width { "pl-popover-content--auto" } else { "" },
                                &content_class.get_value(),
                            ])
                            style=move || format!("{}{}", position.get().0, content_style.get_value())
                            data-placement=move || position.get().1.name()
                            data-pl-layer=layer_id.get_value()
                            role="dialog"
                            tabindex="-1"
                        >
                            {move || {
                                provide_context(PopoverCtx { open });
                                children.with_value(|c| c())
                            }}
                        </div>
                    </Portal>
                }
            }
        </Show>
    }
}

#[component]
pub fn PopoverHeader(children: Children) -> impl IntoView {
    view! { <div class="pl-popover-header">{children()}</div> }
}

#[component]
pub fn PopoverBody(#[prop(into, optional)] style: String, children: Children) -> impl IntoView {
    view! { <div class="pl-popover-body" style=style>{children()}</div> }
}

#[component]
pub fn PopoverFooter(children: Children) -> impl IntoView {
    view! { <div class="pl-popover-footer">{children()}</div> }
}
