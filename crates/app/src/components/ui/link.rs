//! `components/ui/link`: a router-aware anchor.
//!
//! leptos_router intercepts clicks on same-origin `<a href>` elements, so a plain
//! anchor gives client-side navigation; `external` opens a new tab instead.

use leptos::prelude::*;

#[component]
pub fn Link(
    #[prop(into)] href: Signal<String>,
    /// Text turns cyan.400 on hover.
    #[prop(optional)]
    hover: bool,
    #[prop(optional)] underline: bool,
    #[prop(optional)] external: bool,
    #[prop(into, optional)] class: String,
    #[prop(into, optional)] style: String,
    children: Children,
) -> impl IntoView {
    let class = super::cx([
        "pl-link",
        if hover { "pl-link--hover" } else { "" },
        if underline { "pl-link--underline" } else { "" },
        &class,
    ]);
    view! {
        <a
            href=move || href.get()
            class=class
            style=style
            target=external.then_some("_blank")
            rel=external.then_some("noopener noreferrer")
        >
            {children()}
        </a>
    }
}
