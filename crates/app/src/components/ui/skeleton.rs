//! `components/ui/skeleton` (Chakra pulse skeleton).

use leptos::prelude::*;

/// A pulsing placeholder block. `w`/`h` take CSS lengths or spacing tokens;
/// `circle` = `borderRadius="full"`.
#[component]
pub fn Skeleton(
    #[prop(into, optional)] w: Option<String>,
    #[prop(into, optional)] h: Option<String>,
    #[prop(optional)] circle: bool,
    #[prop(into, optional)] class: String,
    #[prop(into, optional)] style: String,
) -> impl IntoView {
    let mut css = String::new();
    if let Some(w) = w {
        css.push_str(&format!("width:{};", super::space(&w)));
    }
    if let Some(h) = h {
        css.push_str(&format!("height:{};", super::space(&h)));
    }
    css.push_str(&style);
    view! {
        <div
            class=super::cx(["pl-skeleton", if circle { "pl-skeleton--circle" } else { "" }, &class])
            style=css
            aria-hidden="true"
        ></div>
    }
}
