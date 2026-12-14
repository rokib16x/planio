//! `components/ui/checkbox` (Chakra checkbox, solid variant).

use leptos::prelude::*;

use super::{button::Palette, icon::CHECK_SVG};

#[component]
pub fn Checkbox(
    #[prop(into)] checked: Signal<bool>,
    #[prop(into, optional)] on_change: Option<Callback<bool>>,
    #[prop(into, optional)] disabled: Signal<bool>,
    #[prop(optional)] palette: Palette,
    #[prop(into, optional)] size: Option<&'static str>,
    #[prop(into, optional)] class: String,
    #[prop(optional)] children: Option<Children>,
) -> impl IntoView {
    let size = match size {
        Some("sm") => "pl-checkbox--sm",
        Some("lg") => "pl-checkbox--lg",
        _ => "",
    };
    view! {
        <label
            class=super::cx(["pl-checkbox", palette.class(), size, &class])
            data-state=move || if checked.get() { "checked" } else { "unchecked" }
            data-disabled=move || disabled.get().then_some("")
        >
            <input
                type="checkbox"
                class="pl-checkbox__input"
                prop:checked=move || checked.get()
                disabled=move || disabled.get()
                on:change=move |ev| {
                    if let Some(cb) = on_change {
                        cb.run(event_target_checked(&ev));
                    }
                }
            />
            <span class="pl-checkbox__control" aria-hidden="true" inner_html=CHECK_SVG></span>
            {children.map(|c| view! { <span class="pl-checkbox__label">{c()}</span> })}
        </label>
    }
}
