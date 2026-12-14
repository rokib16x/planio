//! `components/ui/menu`: dropdown menu with keyboard navigation.
//!
//! ```ignore
//! <Menu placement=Placement::BottomEnd>
//!     <MenuTrigger slot>
//!         <IconButton label="Add" variant=ButtonVariant::Subtle round=true>
//!             <Icon icon=IconName::ListPlus />
//!         </IconButton>
//!     </MenuTrigger>
//!     <MenuItem on_select=move || invite()>"Invite"</MenuItem>
//!     <MenuItem disabled=true>"Project"</MenuItem>
//! </Menu>
//! ```
//!
//! Keyboard: Enter/Space/ArrowDown on the trigger opens and focuses the first item;
//! ArrowUp/ArrowDown/Home/End move; Enter/Space select; ArrowRight opens a submenu,
//! ArrowLeft closes it; Escape/Tab close. Clicking outside closes. Content is lazily
//! mounted (only while open) into `document.body`.

use leptos::{html, leptos_dom::helpers::request_animation_frame, portal::Portal, prelude::*};
use wasm_bindgen::JsCast;

use super::{
    Icon, IconName, IconSize,
    overlay::{
        GUTTER, Placement, anchored_style, items_in, next_layer_id, roving_focus, use_dismiss,
    },
};

/// Items of this menu (submenu content is portaled elsewhere, so it never matches).
const ITEM_SELECTOR: &str = "[role=menuitem]:not([data-disabled])";

#[slot]
pub struct MenuTrigger {
    children: Children,
}

#[derive(Clone, Copy)]
struct MenuCtx {
    open: RwSignal<bool>,
    layer_id: StoredValue<String>,
    parent: Option<RwSignal<bool>>,
}

impl MenuCtx {
    /// Close this menu and every ancestor menu.
    fn close_all(&self) {
        self.open.set(false);
        if let Some(p) = self.parent {
            p.set(false);
        }
    }
}

/// A dropdown menu. Pass `open` to control it from outside.
#[component]
pub fn Menu(
    menu_trigger: MenuTrigger,
    #[prop(optional)] placement: Placement,
    #[prop(optional)] open: Option<RwSignal<bool>>,
    #[prop(into, optional)] content_class: String,
    #[prop(into, optional)] content_style: String,
    /// Extra classes on the trigger wrapper (`display: inline-flex` by default).
    #[prop(into, optional)]
    trigger_class: String,
    children: ChildrenFn,
) -> impl IntoView {
    let open = open.unwrap_or_else(|| RwSignal::new(false));
    let parent = use_context::<MenuCtx>();
    let layer_id = StoredValue::new(next_layer_id());
    let ctx = MenuCtx {
        open,
        layer_id,
        parent: parent.map(|p| p.open),
    };
    let trigger_ref = NodeRef::<html::Span>::new();
    let content_ref = NodeRef::<html::Div>::new();
    let position = RwSignal::new((String::new(), placement));
    let focus_first = RwSignal::new(false);

    let place = move || {
        if let Some(el) = trigger_ref.get_untracked() {
            position.set(anchored_style(&el, placement, GUTTER));
        }
    };
    let open_menu = move |focus: bool| {
        place();
        focus_first.set(focus);
        open.set(true);
    };

    use_dismiss(
        open,
        layer_id.get_value(),
        move |node| {
            trigger_ref
                .get_untracked()
                .is_some_and(|t| t.contains(Some(node)))
        },
        None,
    );

    // Focus the content (or its first item) once mounted.
    Effect::new(move |_| {
        if let Some(el) = content_ref.get() {
            let first = focus_first.get_untracked();
            request_animation_frame(move || {
                let items = items_in(&el, ITEM_SELECTOR);
                match items.first() {
                    Some(item) if first => {
                        let _ = item.focus();
                    }
                    _ => {
                        let _ = el.focus();
                    }
                }
            });
        }
    });

    let on_trigger_click = move |ev: leptos::ev::MouseEvent| {
        ev.prevent_default();
        ev.stop_propagation();
        if open.get_untracked() {
            open.set(false);
        } else {
            open_menu(false);
        }
    };
    let is_sub = parent.is_some();
    let on_trigger_key = move |ev: leptos::ev::KeyboardEvent| {
        let key = ev.key();
        let opens = match key.as_str() {
            "Enter" | " " => true,
            "ArrowDown" => !is_sub,
            "ArrowRight" => is_sub,
            _ => false,
        };
        if opens && !open.get_untracked() {
            ev.prevent_default();
            ev.stop_propagation();
            open_menu(true);
        }
    };
    let on_content_key = move |ev: leptos::ev::KeyboardEvent| {
        let Some(el) = content_ref.get_untracked() else {
            return;
        };
        let key = ev.key();
        match key.as_str() {
            "ArrowDown" | "ArrowUp" | "Home" | "End" => {
                ev.prevent_default();
                ev.stop_propagation();
                roving_focus(&key, &items_in(&el, ITEM_SELECTOR));
            }
            "Enter" | " " => {
                ev.prevent_default();
                ev.stop_propagation();
                if let Some(active) = document()
                    .active_element()
                    .and_then(|a| a.dyn_into::<web_sys::HtmlElement>().ok())
                    && el.contains(Some(active.unchecked_ref()))
                {
                    active.click();
                }
            }
            "Tab" => open.set(false),
            "Escape" | "ArrowLeft" if parent.is_some() => {
                ev.stop_propagation();
                open.set(false);
                if let Some(t) = trigger_ref.get_untracked()
                    && let Some(item) = t.query_selector("[role=menuitem]").ok().flatten()
                {
                    let _ = item.unchecked_into::<web_sys::HtmlElement>().focus();
                }
            }
            "Escape" => {
                open.set(false);
                if let Some(t) = trigger_ref.get_untracked()
                    && let Some(btn) = t.first_element_child()
                {
                    let _ = btn.unchecked_into::<web_sys::HtmlElement>().focus();
                }
            }
            _ => {}
        }
    };

    let parent_layer = StoredValue::new(parent.map(|p| p.layer_id.get_value()));
    let content_class = StoredValue::new(content_class);
    let content_style = StoredValue::new(content_style);
    let children = StoredValue::new(children);

    view! {
        <span
            node_ref=trigger_ref
            class=super::cx(["pl-menu-trigger", &trigger_class])
            aria-haspopup="menu"
            aria-expanded=move || open.get().to_string()
            on:click=on_trigger_click
            on:keydown=on_trigger_key
        >
            {(menu_trigger.children)()}
        </span>
        <Show when=move || open.get()>
            {
                view! {
                    <Portal>
                        <div
                            node_ref=content_ref
                            class=content_class.with_value(|c| super::cx(["pl-menu-content", c]))
                            style=move || format!("{}{}", position.get().0, content_style.get_value())
                            data-placement=move || position.get().1.name()
                            data-pl-layer=layer_id.get_value()
                            data-pl-parent=parent_layer.get_value()
                            role="menu"
                            tabindex="-1"
                            on:keydown=on_content_key
                        >
                            {move || {
                                provide_context(ctx);
                                children.with_value(|c| c())
                            }}
                        </div>
                    </Portal>
                }
            }
        </Show>
    }
}

/// A menu item. `on_select` runs, then the menu (and parent menus) close.
#[component]
pub fn MenuItem(
    #[prop(into, optional)] on_select: Option<Callback<()>>,
    #[prop(into, optional)] disabled: Signal<bool>,
    /// Keep the menu open after selecting.
    #[prop(optional)]
    keep_open: bool,
    #[prop(into, optional)] class: String,
    children: Children,
) -> impl IntoView {
    let ctx = use_context::<MenuCtx>();
    view! {
        <div
            class=super::cx(["pl-menu-item", &class])
            role="menuitem"
            tabindex="-1"
            data-disabled=move || disabled.get().then_some("")
            aria-disabled=move || disabled.get().then_some("true")
            on:pointermove=move |ev| {
                if !disabled.get_untracked()
                    && let Some(el) = ev.current_target().and_then(|t| t.dyn_into::<web_sys::HtmlElement>().ok())
                {
                    let _ = el.focus();
                }
            }
            on:click=move |_| {
                if disabled.get_untracked() {
                    return;
                }
                if let Some(cb) = on_select {
                    cb.run(());
                }
                if !keep_open && let Some(ctx) = ctx {
                    ctx.close_all();
                }
            }
        >
            {children()}
        </div>
    }
}

/// A nested menu opened from an item (hover, click or ArrowRight), e.g. the avatar menu's "More".
#[component]
pub fn MenuSub(
    /// The item label.
    #[prop(into)]
    label: String,
    children: ChildrenFn,
) -> impl IntoView {
    let open = RwSignal::new(false);
    view! {
        <div
            class="pl-menu-sub"
            on:pointerenter=move |ev| {
                if !open.get_untracked()
                    && let Some(item) = ev
                        .current_target()
                        .and_then(|t| t.dyn_into::<web_sys::Element>().ok())
                        .and_then(|el| el.query_selector(".pl-menu-trigger").ok().flatten())
                {
                    item.unchecked_into::<web_sys::HtmlElement>().click();
                }
            }
        >
            <Menu placement=Placement::RightStart open=open trigger_class="pl-w-full">
                <MenuTrigger slot>
                    <div class="pl-menu-item" role="menuitem" tabindex="-1" aria-haspopup="menu">
                        <span class="pl-menu-item__text">{label.clone()}</span>
                        <Icon icon=IconName::ChevronRight size=IconSize::Md />
                    </div>
                </MenuTrigger>
                {children()}
            </Menu>
        </div>
    }
}

#[component]
pub fn MenuSeparator() -> impl IntoView {
    view! { <div class="pl-menu-separator" role="separator"></div> }
}

#[component]
pub fn MenuGroupLabel(children: Children) -> impl IntoView {
    view! { <div class="pl-menu-group-label">{children()}</div> }
}
