//! Input, input with icon and textarea, plus a small `Field` (label + error).
//!
//! Inputs are bound to an `RwSignal<String>` when `value` is given. Other attributes and
//! listeners (`attr:maxlength`, `on:keydown`) can be added on the component.

use leptos::{html, prelude::*};

use super::{Icon, IconName, IconSize, cx};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum InputSize {
    Xs2,
    Xs,
    Sm,
    #[default]
    Md,
    Lg,
}

impl InputSize {
    fn class(self) -> &'static str {
        match self {
            Self::Xs2 => "pl-input--2xs",
            Self::Xs => "pl-input--xs",
            Self::Sm => "pl-input--sm",
            Self::Md => "pl-input--md",
            Self::Lg => "pl-input--lg",
        }
    }
}

/// Text input (outline variant). `focus_ring` adds a teal focus border; Chakra's ring
/// is disabled (`--focus-color: none`), so it is off by default.
#[component]
pub fn Input(
    #[prop(optional)] value: Option<RwSignal<String>>,
    #[prop(into, optional)] placeholder: String,
    #[prop(into, optional)] r#type: Option<&'static str>,
    #[prop(into, optional)] name: Option<&'static str>,
    #[prop(into, optional)] autocomplete: Option<&'static str>,
    #[prop(optional)] size: InputSize,
    #[prop(optional)] round: bool,
    #[prop(optional)] subtle: bool,
    #[prop(optional)] focus_ring: bool,
    #[prop(optional)] required: bool,
    #[prop(into, optional)] invalid: Signal<bool>,
    #[prop(into, optional)] disabled: Signal<bool>,
    #[prop(optional)] node_ref: NodeRef<html::Input>,
    #[prop(into, optional)] id: Option<String>,
    #[prop(into, optional)] class: String,
    #[prop(into, optional)] style: String,
) -> impl IntoView {
    let class = cx([
        "pl-input",
        size.class(),
        if round { "pl-input--round" } else { "" },
        if subtle { "pl-input--subtle" } else { "" },
        if focus_ring {
            "pl-input--focus-ring"
        } else {
            ""
        },
        &class,
    ]);
    view! {
        <input
            node_ref=node_ref
            id=id
            class=class
            style=style
            type=r#type.unwrap_or("text")
            name=name
            autocomplete=autocomplete
            placeholder=placeholder
            required=required
            disabled=move || disabled.get()
            aria-invalid=move || invalid.get().then_some("true")
            prop:value=move || value.map(|v| v.get()).unwrap_or_default()
            on:input=move |ev| {
                if let Some(v) = value {
                    v.set(event_target_value(&ev));
                }
            }
        />
    }
}

/// Input with a leading gray.300 icon (search box).
#[component]
pub fn InputWithIcon(
    icon: IconName,
    #[prop(optional)] value: Option<RwSignal<String>>,
    #[prop(into, optional)] placeholder: Option<String>,
    #[prop(optional)] size: InputSize,
    #[prop(optional)] round: bool,
    #[prop(into, optional)] class: String,
) -> impl IntoView {
    let (group, icon_size) = match size {
        InputSize::Xs2 | InputSize::Xs => ("pl-input-group--xs", IconSize::Xs),
        InputSize::Sm => ("pl-input-group--sm", IconSize::Xs),
        _ => ("", IconSize::Md),
    };
    view! {
        <div class=cx(["pl-input-group", group, &class])>
            <div class="pl-input-group__start">
                <Icon icon=icon size=icon_size color="gray.300" />
            </div>
            <Input
                value=value.unwrap_or_else(|| RwSignal::new(String::new()))
                placeholder=placeholder.unwrap_or_else(|| "Search".into())
                size=size
                round=round
            />
        </div>
    }
}

/// Textarea.
#[component]
pub fn Textarea(
    #[prop(optional)] value: Option<RwSignal<String>>,
    #[prop(into, optional)] placeholder: String,
    #[prop(optional)] rows: Option<u32>,
    #[prop(optional)] size: InputSize,
    #[prop(into, optional)] disabled: Signal<bool>,
    #[prop(optional)] node_ref: NodeRef<html::Textarea>,
    #[prop(into, optional)] class: String,
    #[prop(into, optional)] style: String,
) -> impl IntoView {
    view! {
        <textarea
            node_ref=node_ref
            class=cx(["pl-input pl-textarea", size.class(), &class])
            style=style
            rows=rows.unwrap_or(2)
            placeholder=placeholder
            disabled=move || disabled.get()
            prop:value=move || value.map(|v| v.get()).unwrap_or_default()
            on:input=move |ev| {
                if let Some(v) = value {
                    v.set(event_target_value(&ev));
                }
            }
        ></textarea>
    }
}

/// Label + control + optional error text.
#[component]
pub fn Field(
    #[prop(into)] label: String,
    #[prop(into, optional)] label_for: Option<String>,
    #[prop(into, optional)] error: Signal<Option<String>>,
    children: Children,
) -> impl IntoView {
    view! {
        <div class="pl-field">
            <label class="pl-field__label" for=label_for>
                {label}
            </label>
            {children()}
            {move || error.get().map(|e| view! { <p class="pl-field__error">{e}</p> })}
        </div>
    }
}
