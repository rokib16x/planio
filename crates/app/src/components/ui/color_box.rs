//! `components/ui/color_box`: the small colored square next to project names.

use leptos::prelude::*;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ColorBoxSize {
    Xs,
    Sm,
    #[default]
    Md,
    Lg,
}

/// `color` is a Chakra token as stored in `colors.color` (`"pink.400"`) or a CSS color.
#[component]
pub fn ColorBox(
    #[prop(into)] color: Signal<String>,
    #[prop(optional)] size: ColorBoxSize,
    #[prop(into, optional)] class: String,
    #[prop(into, optional)] style: String,
) -> impl IntoView {
    let size = match size {
        ColorBoxSize::Xs => "pl-color-box--xs",
        ColorBoxSize::Sm => "pl-color-box--sm",
        ColorBoxSize::Md => "pl-color-box--md",
        ColorBoxSize::Lg => "pl-color-box--lg",
    };
    view! {
        <span
            class=super::cx(["pl-color-box", size, &class])
            style=move || format!("display:inline-block;background:{};{}", super::token(&color.get()), style)
        ></span>
    }
}
