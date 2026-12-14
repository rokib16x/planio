//! `components/ui/badge` (px 3, rounded, no text-transform).

use leptos::prelude::*;

use super::button::Palette;

/// Badge. `bg`/`color` override the palette with Chakra tokens (tags use `bg="orange.400"`).
#[component]
pub fn Badge(
    #[prop(optional)] palette: Palette,
    #[prop(optional)] solid: bool,
    #[prop(optional)] outline: bool,
    #[prop(into, optional)] size: Option<&'static str>,
    #[prop(into, optional)] bg: Option<String>,
    #[prop(into, optional)] color: Option<String>,
    #[prop(into, optional)] class: String,
    #[prop(into, optional)] style: String,
    children: Children,
) -> impl IntoView {
    let size = match size {
        Some("xs") => "pl-badge--xs",
        Some("md") => "pl-badge--md",
        _ => "",
    };
    let mut css = String::new();
    if let Some(bg) = bg {
        css.push_str(&format!("background:{};", super::token(&bg)));
    }
    if let Some(c) = color {
        css.push_str(&format!("color:{};", super::token(&c)));
    }
    css.push_str(&style);
    view! {
        <span
            class=super::cx([
                "pl-badge",
                palette.class(),
                size,
                if solid { "pl-badge--solid" } else { "" },
                if outline { "pl-badge--outline" } else { "" },
                &class,
            ])
            style=css
        >
            {children()}
        </span>
    }
}
