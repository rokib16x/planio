//! `components/ui/tabs` (Chakra line tabs, theme size xs, teal indicator, light hover).
//!
//! ```ignore
//! <Tabs value=tab on_change=move |v: String| navigate(&v)>
//!     <TabList><Tab value="list">"List"</Tab><Tab value="board">"Board"</Tab></TabList>
//!     <TabPanel value="list">...</TabPanel>
//! </Tabs>
//! ```
//! Panels mount lazily and unmount when hidden (`lazyMount unmountOnExit`).
//! Arrow keys move between tabs.

use leptos::prelude::*;
use wasm_bindgen::JsCast;

#[derive(Clone, Copy)]
struct TabsCtx {
    value: Signal<String>,
    on_change: Callback<String>,
}

#[component]
pub fn Tabs(
    #[prop(into)] value: Signal<String>,
    #[prop(into)] on_change: Callback<String>,
    #[prop(into, optional)] class: String,
    #[prop(into, optional)] style: String,
    children: Children,
) -> impl IntoView {
    provide_context(TabsCtx { value, on_change });
    view! {
        <div class=super::cx(["pl-tabs", &class]) style=style>
            {children()}
        </div>
    }
}

#[component]
pub fn TabList(
    #[prop(into, optional)] class: String,
    #[prop(into, optional)] style: String,
    children: Children,
) -> impl IntoView {
    view! {
        <div
            class=super::cx(["pl-tab-list", &class])
            style=style
            role="tablist"
            on:keydown=move |ev| {
                let key = ev.key();
                if key != "ArrowRight" && key != "ArrowLeft" {
                    return;
                }
                let Some(list) = ev.current_target().and_then(|t| t.dyn_into::<web_sys::Element>().ok()) else {
                    return;
                };
                let tabs = super::overlay::items_in(&list, "[role=tab]:not(:disabled)");
                let active = document().active_element();
                if let Some(i) = tabs.iter().position(|t| active.as_ref().is_some_and(|a| a == t.unchecked_ref::<web_sys::Element>())) {
                    let n = tabs.len();
                    let next = if key == "ArrowRight" { (i + 1) % n } else { (i + n - 1) % n };
                    let _ = tabs[next].focus();
                    tabs[next].click();
                }
            }
        >
            {children()}
        </div>
    }
}

#[component]
pub fn Tab(
    #[prop(into)] value: String,
    #[prop(into, optional)] disabled: Signal<bool>,
    children: Children,
) -> impl IntoView {
    let ctx = use_context::<TabsCtx>().expect("<Tab> inside <Tabs>");
    let v = StoredValue::new(value);
    let selected = move || ctx.value.with(|cur| v.with_value(|v| cur == v));
    view! {
        <button
            type="button"
            class="pl-tab"
            role="tab"
            aria-selected=move || selected().to_string()
            tabindex=move || if selected() { "0" } else { "-1" }
            disabled=move || disabled.get()
            on:click=move |_| {
                if !selected() {
                    ctx.on_change.run(v.get_value());
                }
            }
        >
            {children()}
        </button>
    }
}

#[component]
pub fn TabPanel(#[prop(into)] value: String, children: ChildrenFn) -> impl IntoView {
    let ctx = use_context::<TabsCtx>().expect("<TabPanel> inside <Tabs>");
    let v = StoredValue::new(value);
    view! {
        <Show when=move || ctx.value.with(|cur| v.with_value(|v| cur == v))>
            <div class="pl-tab-panel" role="tabpanel">
                {children()}
            </div>
        </Show>
    }
}
