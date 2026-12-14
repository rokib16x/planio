//! `components/ui/spinner`.

use leptos::prelude::*;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SpinnerSize {
    Xs,
    Sm,
    #[default]
    Md,
    Lg,
    Xl,
}

#[component]
pub fn Spinner(
    #[prop(optional)] size: SpinnerSize,
    #[prop(into, optional)] color: Option<String>,
    #[prop(into, optional)] class: String,
) -> impl IntoView {
    let size = match size {
        SpinnerSize::Xs => "pl-spinner--xs",
        SpinnerSize::Sm => "pl-spinner--sm",
        SpinnerSize::Md => "pl-spinner--md",
        SpinnerSize::Lg => "pl-spinner--lg",
        SpinnerSize::Xl => "pl-spinner--xl",
    };
    let style = color
        .map(|c| format!("color:{}", super::token(&c)))
        .unwrap_or_default();
    view! {
        <span class=super::cx(["pl-spinner", size, &class]) style=style role="status">
            <span class="pl-sr-only">"Loading..."</span>
        </span>
    }
}
