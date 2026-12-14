//! `components/ui/accordion` (collapsible item; the sidebar's Favorites/Saved searches).

use leptos::prelude::*;

use super::icon::CHEVRON_DOWN_SVG;

#[slot]
pub struct AccordionTrigger {
    #[prop(into, optional)]
    class: String,
    children: Children,
}

/// One collapsible item: a full-width trigger button (with Chakra's chevron
/// indicator on the right) and lazily rendered content. Collapsed by default.
#[component]
pub fn AccordionItem(
    accordion_trigger: AccordionTrigger,
    #[prop(optional)] open: Option<RwSignal<bool>>,
    #[prop(optional)] hide_indicator: bool,
    children: ChildrenFn,
) -> impl IntoView {
    let open = open.unwrap_or_else(|| RwSignal::new(false));
    view! {
        <div class="pl-accordion-item" data-state=move || if open.get() { "open" } else { "closed" }>
            <button
                type="button"
                class=super::cx(["pl-accordion-trigger", &accordion_trigger.class])
                aria-expanded=move || open.get().to_string()
                on:click=move |_| open.update(|o| *o = !*o)
            >
                {(accordion_trigger.children)()}
                {(!hide_indicator)
                    .then(|| view! { <span class="pl-accordion-indicator" inner_html=CHEVRON_DOWN_SVG></span> })}
            </button>
            <Show when=move || open.get()>
                <div class="pl-accordion-content">{children()}</div>
            </Show>
        </div>
    }
}
