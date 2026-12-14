//! `Button` and `IconButton`.
//!
//! Event listeners and extra attributes go on the component directly; Leptos
//! forwards them to the `<button>`: `<Button on:click=...>`, `<IconButton attr:aria-label="Add">`.

use leptos::prelude::*;

use super::spinner::{Spinner, SpinnerSize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ButtonVariant {
    #[default]
    Solid,
    Subtle,
    Surface,
    Outline,
    Ghost,
    Plain,
}

impl ButtonVariant {
    fn class(self) -> &'static str {
        match self {
            Self::Solid => "pl-button--solid",
            Self::Subtle => "pl-button--subtle",
            Self::Surface => "pl-button--surface",
            Self::Outline => "pl-button--outline",
            Self::Ghost => "pl-button--ghost",
            Self::Plain => "pl-button--plain",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ButtonSize {
    Xs2,
    Xs,
    Sm,
    #[default]
    Md,
    Lg,
    Xl,
}

impl ButtonSize {
    fn class(self) -> &'static str {
        match self {
            Self::Xs2 => "pl-button--2xs",
            Self::Xs => "pl-button--xs",
            Self::Sm => "pl-button--sm",
            Self::Md => "pl-button--md",
            Self::Lg => "pl-button--lg",
            Self::Xl => "pl-button--xl",
        }
    }
}

/// Chakra `colorPalette`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Palette {
    #[default]
    Gray,
    Teal,
    Red,
    Green,
    Orange,
    Blue,
}

impl Palette {
    pub fn class(self) -> &'static str {
        match self {
            Self::Gray => "pl-palette-gray",
            Self::Teal => "pl-palette-teal",
            Self::Red => "pl-palette-red",
            Self::Green => "pl-palette-green",
            Self::Orange => "pl-palette-orange",
            Self::Blue => "pl-palette-blue",
        }
    }
}

/// Button. Defaults: solid/md/gray, `font-weight: normal`, `min-h: 7`.
/// `light_bg` applies the sidebar's link hover style.
#[component]
pub fn Button(
    #[prop(optional)] variant: ButtonVariant,
    #[prop(optional)] size: ButtonSize,
    #[prop(optional)] palette: Palette,
    #[prop(optional)] light_bg: bool,
    #[prop(optional)] full_width: bool,
    #[prop(into, optional)] disabled: Signal<bool>,
    #[prop(into, optional)] loading: Signal<bool>,
    #[prop(into, optional)] class: String,
    #[prop(into, optional)] style: String,
    #[prop(optional, into)] r#type: Option<&'static str>,
    children: Children,
) -> impl IntoView {
    let class = super::cx([
        "pl-button",
        variant.class(),
        size.class(),
        palette.class(),
        if light_bg { "pl-button--light" } else { "" },
        if full_width { "pl-button--full" } else { "" },
        &class,
    ]);
    view! {
        <button
            type=r#type.unwrap_or("button")
            class=class
            style=style
            disabled=move || disabled.get() || loading.get()
            data-loading=move || loading.get().then_some("")
        >
            <Show when=move || loading.get()>
                <Spinner size=SpinnerSize::Sm />
            </Show>
            <span class="pl-button__label">{children()}</span>
        </button>
    }
}

/// Icon-only button (`aria-label` via `label`). `light` = sidebar hover style;
/// `round` = `borderRadius="full"`; `unstyled` = bare wrapper.
#[component]
pub fn IconButton(
    #[prop(into)] label: String,
    #[prop(optional)] variant: Option<ButtonVariant>,
    #[prop(optional)] size: Option<ButtonSize>,
    #[prop(optional)] palette: Palette,
    #[prop(optional)] light: bool,
    #[prop(optional)] round: bool,
    #[prop(optional)] unstyled: bool,
    #[prop(into, optional)] disabled: Signal<bool>,
    #[prop(into, optional)] class: String,
    #[prop(into, optional)] style: String,
    children: Children,
) -> impl IntoView {
    let class = if unstyled {
        super::cx(["pl-icon-button--unstyled", &class])
    } else {
        super::cx([
            "pl-button pl-icon-button",
            variant.unwrap_or_default().class(),
            size.map(ButtonSize::class).unwrap_or(""),
            palette.class(),
            if light { "pl-button--light" } else { "" },
            if round { "pl-icon-button--round" } else { "" },
            &class,
        ])
    };
    view! {
        <button
            type="button"
            class=class
            style=style
            aria-label=label
            data-disabled=move || disabled.get().then_some("")
            aria-disabled=move || disabled.get().then_some("true")
        >
            {children()}
        </button>
    }
}
