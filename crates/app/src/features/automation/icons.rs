//! Small inline icons of this area (stroke icons in `currentColor`).

use leptos::prelude::*;

/// Which icon.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Glyph {
    Repeat,
    Bolt,
    Stop,
    Play,
    Clock,
    Workload,
}

fn paths(g: Glyph) -> &'static str {
    match g {
        Glyph::Repeat => {
            r#"<path d="M17 2l4 4-4 4"/><path d="M3 11V9a3 3 0 0 1 3-3h15"/><path d="M7 22l-4-4 4-4"/><path d="M21 13v2a3 3 0 0 1-3 3H3"/>"#
        }
        Glyph::Bolt => r#"<path d="M13 2 4 14h7l-1 8 9-12h-7z"/>"#,
        Glyph::Stop => r#"<rect x="6" y="6" width="12" height="12" rx="2"/>"#,
        Glyph::Play => r#"<path d="M7 4v16l13-8z"/>"#,
        Glyph::Clock => r#"<circle cx="12" cy="12" r="9"/><path d="M12 7v5l3 2"/>"#,
        Glyph::Workload => {
            r#"<path d="M3 20h18"/><rect x="5" y="11" width="3" height="6"/><rect x="10.5" y="7" width="3" height="10"/><rect x="16" y="4" width="3" height="13"/>"#
        }
    }
}

#[component]
pub fn Glyph(
    glyph: Glyph,
    /// Pixels.
    #[prop(default = 14)]
    size: u32,
    #[prop(into, optional)] class: String,
    #[prop(into, optional)] title: Option<String>,
) -> impl IntoView {
    let filled = matches!(glyph, Glyph::Stop | Glyph::Play);
    view! {
        <svg
            class=format!("pl-auto-glyph {class}")
            width=size
            height=size
            viewBox="0 0 24 24"
            fill=if filled { "currentColor" } else { "none" }
            stroke="currentColor"
            stroke-width="2"
            stroke-linecap="round"
            stroke-linejoin="round"
            aria-hidden=title.is_none().then_some("true")
            role=title.is_some().then_some("img")
            inner_html=format!(
                "{}{}",
                title.as_deref().map(|t| format!("<title>{t}</title>")).unwrap_or_default(),
                paths(glyph)
            )
        ></svg>
    }
}
