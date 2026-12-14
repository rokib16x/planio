//! Box/Flex/Stack/Text/Heading helpers.
//!
//! Chakra style props become a handful of typed props; anything else goes in
//! `class`/`style`. Spacing props take Chakra scale values (`"4"`) or CSS lengths.

use leptos::prelude::*;

use super::{cx, space, token};

/// `display: flex` container.
#[component]
pub fn Flex(
    #[prop(optional)] column: bool,
    #[prop(into, optional)] align: Option<&'static str>,
    #[prop(into, optional)] justify: Option<&'static str>,
    #[prop(into, optional)] gap: Option<&'static str>,
    #[prop(into, optional)] flex: Option<&'static str>,
    #[prop(optional)] wrap: bool,
    #[prop(into, optional)] class: String,
    #[prop(into, optional)] style: String,
    #[prop(optional)] children: Option<Children>,
) -> impl IntoView {
    let mut css = String::from("display:flex;");
    if column {
        css.push_str("flex-direction:column;");
    }
    if let Some(a) = align {
        css.push_str(&format!("align-items:{a};"));
    }
    if let Some(j) = justify {
        css.push_str(&format!("justify-content:{j};"));
    }
    if let Some(g) = gap {
        css.push_str(&format!("gap:{};", space(g)));
    }
    if let Some(f) = flex {
        css.push_str(&format!("flex:{f};"));
    }
    if wrap {
        css.push_str("flex-wrap:wrap;");
    }
    css.push_str(&style);
    view! { <div class=class style=css>{children.map(|c| c())}</div> }
}

/// `Stack`: flex with a gap, vertical by default (`row` for `direction="row"`).
#[component]
pub fn Stack(
    #[prop(optional)] row: bool,
    #[prop(into, optional)] gap: Option<&'static str>,
    #[prop(into, optional)] align: Option<&'static str>,
    #[prop(into, optional)] justify: Option<&'static str>,
    #[prop(into, optional)] class: String,
    #[prop(into, optional)] style: String,
    children: Children,
) -> impl IntoView {
    let css = format!(
        "display:flex;flex-direction:{};gap:{};{}{}{}",
        if row { "row" } else { "column" },
        space(gap.unwrap_or("2")),
        align
            .map(|a| format!("align-items:{a};"))
            .unwrap_or_default(),
        justify
            .map(|j| format!("justify-content:{j};"))
            .unwrap_or_default(),
        style
    );
    view! { <div class=class style=css>{children()}</div> }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TextSize {
    Xs2,
    Xs,
    Sm,
    #[default]
    Inherit,
    Md,
    Lg,
    Xl,
    Xl2,
}

impl TextSize {
    fn class(self) -> &'static str {
        match self {
            Self::Xs2 => "pl-text--2xs",
            Self::Xs => "pl-text--xs",
            Self::Sm => "pl-text--sm",
            Self::Inherit => "",
            Self::Md => "pl-text--md",
            Self::Lg => "pl-text--lg",
            Self::Xl => "pl-text--xl",
            Self::Xl2 => "pl-text--2xl",
        }
    }
}

/// `<p>` text. `color` takes a Chakra token. `weight`: "medium" | "semibold" | "bold".
#[component]
pub fn Text(
    #[prop(optional)] size: TextSize,
    #[prop(into, optional)] color: Option<String>,
    #[prop(into, optional)] weight: Option<&'static str>,
    #[prop(optional)] truncate: bool,
    #[prop(optional)] span: bool,
    #[prop(into, optional)] class: String,
    #[prop(into, optional)] style: String,
    children: Children,
) -> impl IntoView {
    let weight_class = match weight {
        Some("medium") => "pl-text--medium",
        Some("semibold") => "pl-text--semibold",
        Some("bold") => "pl-text--bold",
        _ => "",
    };
    let class = cx([
        "pl-text",
        size.class(),
        weight_class,
        if truncate { "pl-truncate" } else { "" },
        &class,
    ]);
    let style = match color {
        Some(c) => format!("color:{};{style}", token(&c)),
        None => style,
    };
    if span {
        view! { <span class=class style=style>{children()}</span> }.into_any()
    } else {
        view! { <p class=class style=style>{children()}</p> }.into_any()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HeadingSize {
    Xs,
    Sm,
    Md,
    Lg,
    #[default]
    Xl,
    Xl2,
    Xl3,
}

impl HeadingSize {
    fn class(self) -> &'static str {
        match self {
            Self::Xs => "pl-heading--xs",
            Self::Sm => "pl-heading--sm",
            Self::Md => "pl-heading--md",
            Self::Lg => "pl-heading--lg",
            Self::Xl => "pl-heading--xl",
            Self::Xl2 => "pl-heading--2xl",
            Self::Xl3 => "pl-heading--3xl",
        }
    }
}

/// Heading (`as` = `level` 1..=6, default h2). Chakra's heading font stack, semibold, line-height 1.5.
#[component]
pub fn Heading(
    #[prop(optional)] size: HeadingSize,
    #[prop(optional)] level: Option<u8>,
    #[prop(into, optional)] color: Option<String>,
    #[prop(into, optional)] class: String,
    #[prop(into, optional)] style: String,
    children: Children,
) -> impl IntoView {
    let class = cx(["pl-heading", size.class(), &class]);
    let style = match color {
        Some(c) => format!("color:{};{style}", token(&c)),
        None => style,
    };
    match level.unwrap_or(2) {
        1 => view! { <h1 class=class style=style>{children()}</h1> }.into_any(),
        3 => view! { <h3 class=class style=style>{children()}</h3> }.into_any(),
        4 => view! { <h4 class=class style=style>{children()}</h4> }.into_any(),
        5 => view! { <h5 class=class style=style>{children()}</h5> }.into_any(),
        6 => view! { <h6 class=class style=style>{children()}</h6> }.into_any(),
        _ => view! { <h2 class=class style=style>{children()}</h2> }.into_any(),
    }
}
