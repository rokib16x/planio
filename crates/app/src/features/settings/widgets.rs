//! Small layout pieces shared by the settings tabs.

use leptos::prelude::*;

/// A titled block of settings.
#[component]
pub fn Section(
    #[prop(into)] title: String,
    #[prop(into, optional)] description: String,
    #[prop(optional)] danger: bool,
    children: Children,
) -> impl IntoView {
    view! {
        <section class="pl-settings__section" data-danger=danger.then_some("")>
            <header class="pl-settings__section-header">
                <h2 class="pl-settings__section-title">{title}</h2>
                {(!description.is_empty()).then(|| view! { <p class="pl-settings__hint">{description}</p> })}
            </header>
            <div class="pl-settings__section-body">{children()}</div>
        </section>
    }
}

/// One setting: label (and hint) on the left, the control on the right.
#[component]
pub fn Row(
    #[prop(into)] label: String,
    #[prop(into, optional)] hint: String,
    children: Children,
) -> impl IntoView {
    view! {
        <div class="pl-settings__row">
            <div class="pl-settings__row-text">
                <div class="pl-settings__label">{label}</div>
                {(!hint.is_empty()).then(|| view! { <div class="pl-settings__hint">{hint}</div> })}
            </div>
            <div class="pl-settings__control">{children()}</div>
        </div>
    }
}

/// A segmented control (radio group) of `(value, label)` options.
#[component]
pub fn Segmented<T>(
    #[prop(into)] label: String,
    options: Vec<(T, String)>,
    #[prop(into)] value: Signal<T>,
    #[prop(into)] on_change: Callback<T>,
) -> impl IntoView
where
    T: Copy + PartialEq + Send + Sync + 'static,
{
    view! {
        <div class="pl-segmented" role="radiogroup" aria-label=label>
            {options
                .into_iter()
                .map(|(v, text)| {
                    view! {
                        <button
                            type="button"
                            role="radio"
                            class="pl-segmented__item"
                            aria-checked=move || (value.get() == v).to_string()
                            data-selected=move || (value.get() == v).then_some("")
                            on:click=move |_| on_change.run(v)
                        >
                            {text}
                        </button>
                    }
                })
                .collect_view()}
        </div>
    }
}

/// A native select of `(value, label)` options.
#[component]
pub fn Select<T>(
    #[prop(into)] label: String,
    options: Vec<(T, String)>,
    #[prop(into)] value: Signal<T>,
    #[prop(into)] on_change: Callback<T>,
) -> impl IntoView
where
    T: Copy + PartialEq + Send + Sync + 'static,
{
    let opts = StoredValue::new(options);
    view! {
        <select
            class="pl-select"
            aria-label=label
            on:change=move |ev| {
                let i: usize = event_target_value(&ev).parse().unwrap_or(0);
                if let Some((v, _)) = opts.with_value(|o| o.get(i).cloned()) {
                    on_change.run(v);
                }
            }
        >
            {move || {
                let cur = value.get();
                opts.with_value(|o| {
                    o.iter()
                        .enumerate()
                        .map(|(i, (v, text))| {
                            view! { <option value=i.to_string() selected=*v == cur>{text.clone()}</option> }
                        })
                        .collect_view()
                })
            }}
        </select>
    }
}
