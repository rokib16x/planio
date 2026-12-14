//! `components/ui/icon`: inline SVG icons.

use leptos::prelude::*;

use super::{icon_data::IconName, token};

/// Icon sizes. Default `Md` (1.25em).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum IconSize {
    Xs,
    Sm,
    #[default]
    Md,
    Lg,
    Xl,
    Xl2,
    Xl3,
}

impl IconSize {
    fn class(self) -> &'static str {
        match self {
            IconSize::Xs => "pl-icon--xs",
            IconSize::Sm => "pl-icon--sm",
            IconSize::Md => "pl-icon--md",
            IconSize::Lg => "pl-icon--lg",
            IconSize::Xl => "pl-icon--xl",
            IconSize::Xl2 => "pl-icon--2xl",
            IconSize::Xl3 => "pl-icon--3xl",
        }
    }
}

/// The `<svg>` markup of an icon (fills the wrapper).
pub fn svg_markup(icon: IconName) -> String {
    let d = icon.data();
    let stroke = match d.stroke {
        Some((w, cap)) => format!(
            r#" stroke="currentColor" stroke-width="{w}" stroke-linecap="{cap}" stroke-linejoin="round""#
        ),
        None => r#" stroke="currentColor" stroke-width="0""#.to_owned(),
    };
    format!(
        r#"<svg viewBox="{}" fill="{}"{stroke} width="100%" height="100%" style="display:block" focusable="false" aria-hidden="true">{}</svg>"#,
        d.view_box, d.fill, d.inner
    )
}

/// An icon. `color` takes a Chakra token (`"fg.muted"`, `"gray.500"`, `"primary"`)
/// or any CSS color; default `fg`. Pass `inherit=true` to use `currentColor`.
#[component]
pub fn Icon(
    icon: IconName,
    #[prop(optional)] size: IconSize,
    #[prop(into, optional)] color: Option<String>,
    #[prop(optional)] inherit: bool,
    #[prop(into, optional)] class: String,
    #[prop(into, optional)] style: String,
) -> impl IntoView {
    let class = super::cx([
        "pl-icon",
        size.class(),
        if inherit { "pl-icon--inherit" } else { "" },
        &class,
    ]);
    let style = match color {
        Some(c) => format!("color:{};{style}", token(&c)),
        None => style,
    };
    view! { <span class=class style=style data-icon=icon.key() inner_html=svg_markup(icon)></span> }
}

/// Chakra's built-in chevron (accordion indicator, selects).
pub const CHEVRON_DOWN_SVG: &str = r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" width="100%" height="100%"><path d="m6 9 6 6 6-6"/></svg>"#;
/// Chakra's close icon (dialog/toast close triggers).
pub const CLOSE_SVG: &str = r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" width="100%" height="100%"><path d="M18 6 6 18"/><path d="m6 6 12 12"/></svg>"#;
/// Chakra's checkmark (checkbox control).
pub const CHECK_SVG: &str = r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="3" stroke-linecap="round" stroke-linejoin="round"><polyline points="20 6 9 17 4 12"/></svg>"#;
