//! `components/ui/switch` (Chakra switch, solid variant, `sm` by default).

use leptos::prelude::*;

use super::button::Palette;

#[component]
pub fn Switch(
    #[prop(into)] checked: Signal<bool>,
    #[prop(into, optional)] on_change: Option<Callback<bool>>,
    #[prop(optional)] palette: Palette,
    #[prop(into, optional)] label: String,
    #[prop(into, optional)] class: String,
) -> impl IntoView {
    view! {
        <label
            class=super::cx(["pl-switch", palette.class(), &class])
            data-state=move || if checked.get() { "checked" } else { "unchecked" }
            on:pointerdown=|ev| ev.stop_propagation()
        >
            <input
                type="checkbox"
                role="switch"
                class="pl-switch__input"
                aria-label=label
                prop:checked=move || checked.get()
                on:change=move |ev| {
                    if let Some(cb) = on_change {
                        cb.run(event_target_checked(&ev));
                    }
                }
            />
            <span class="pl-switch__control" aria-hidden="true">
                <span class="pl-switch__thumb"></span>
            </span>
        </label>
    }
}
