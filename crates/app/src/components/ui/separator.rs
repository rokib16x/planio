//! `components/ui/separator` (a.k.a. divider).

use leptos::prelude::*;

#[component]
pub fn Separator(
    #[prop(optional)] vertical: bool,
    #[prop(optional)] dashed: bool,
    #[prop(into, optional)] class: String,
    #[prop(into, optional)] style: String,
) -> impl IntoView {
    view! {
        <span
            class=super::cx([
                "pl-separator",
                if vertical { "pl-separator--vertical" } else { "" },
                if dashed { "pl-separator--dashed" } else { "" },
                &class,
            ])
            style=style
            role="separator"
            aria-orientation=if vertical { "vertical" } else { "horizontal" }
        ></span>
    }
}
