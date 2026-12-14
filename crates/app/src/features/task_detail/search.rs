//! Search menu: the suggestion list under an inline search input
//! (assignee, projects, tags, collaborators). Keyboard: ↑/↓ move, Enter selects,
//! Escape closes. The list is portaled and anchored to the input.

use leptos::{html, portal::Portal, prelude::*};

use crate::components::ui::{
    Avatar, AvatarSize, Icon, IconName, Placement, Spinner, SpinnerSize, overlay::anchored_style,
};

#[derive(Debug, Clone, PartialEq)]
pub enum Lead {
    Avatar { name: String, image: String },
    Color(String),
    Icon(IconName, &'static str),
    None,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SearchItem {
    pub key: String,
    pub lead: Lead,
    pub title: String,
    pub subtitle: String,
    /// An action row ("Create tag for 'x'", "Invite 'x' via email"): primary colored.
    pub action: bool,
    pub disabled: bool,
}

impl SearchItem {
    pub fn new(key: impl Into<String>, title: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            lead: Lead::None,
            title: title.into(),
            subtitle: String::new(),
            action: false,
            disabled: false,
        }
    }
    pub fn lead(mut self, lead: Lead) -> Self {
        self.lead = lead;
        self
    }
    pub fn subtitle(mut self, s: impl Into<String>) -> Self {
        self.subtitle = s.into();
        self
    }
    pub fn action(mut self) -> Self {
        self.action = true;
        self
    }
    pub fn disabled(mut self) -> Self {
        self.disabled = true;
        self
    }
}

/// Keyboard handling for the input that owns a [`SearchList`]. Returns true when handled.
pub fn search_keydown(
    ev: &leptos::ev::KeyboardEvent,
    items: &[SearchItem],
    index: RwSignal<usize>,
    on_select: Callback<String>,
    on_escape: impl FnOnce(),
) -> bool {
    let n = items.len();
    match ev.key().as_str() {
        "ArrowDown" => {
            ev.prevent_default();
            index.update(|i| *i = if n == 0 { 0 } else { (*i + 1) % n });
            true
        }
        "ArrowUp" => {
            ev.prevent_default();
            index.update(|i| *i = if n == 0 { 0 } else { (*i + n - 1) % n });
            true
        }
        "Enter" => {
            ev.prevent_default();
            if let Some(item) = items.get(index.get_untracked())
                && !item.disabled
            {
                on_select.run(item.key.clone());
            }
            true
        }
        "Escape" => {
            ev.prevent_default();
            ev.stop_propagation();
            on_escape();
            true
        }
        _ => false,
    }
}

#[component]
pub fn SearchList(
    anchor: NodeRef<html::Input>,
    #[prop(into)] open: Signal<bool>,
    #[prop(into)] items: Signal<Vec<SearchItem>>,
    index: RwSignal<usize>,
    on_select: Callback<String>,
    #[prop(into, optional)] loading: Signal<bool>,
    #[prop(optional)] placement: Placement,
    #[prop(into, optional)] empty_text: Option<String>,
) -> impl IntoView {
    let position = RwSignal::new(String::new());
    Effect::new(move |_| {
        items.track();
        if open.get()
            && let Some(el) = anchor.get()
        {
            position.set(anchored_style(&el, placement, 4.0).0);
        }
    });
    let empty_text = StoredValue::new(empty_text);
    view! {
        <Show when=move || open.get()>
            <Portal>
                <div
                    class="pl-search-menu"
                    data-pl-layer="search-menu"
                    style=move || position.get()
                    role="listbox"
                    on:mousedown=|ev: leptos::ev::MouseEvent| ev.prevent_default()
                >
                    {move || {
                        if loading.get() && items.with(Vec::is_empty) {
                            return view! {
                                <div class="pl-search-menu__loading">
                                    <Spinner size=SpinnerSize::Sm />
                                </div>
                            }
                                .into_any();
                        }
                        let list = items.get();
                        if list.is_empty() {
                            return empty_text
                                .get_value()
                                .map(|t| view! { <div class="pl-search-menu__empty">{t}</div> }.into_any())
                                .unwrap_or_else(|| ().into_any());
                        }
                        list.into_iter()
                            .enumerate()
                            .map(|(i, item)| {
                                let key = item.key.clone();
                                let disabled = item.disabled;
                                let lead = match item.lead.clone() {
                                    Lead::Avatar { name, image } => {
                                        view! { <Avatar name=name src=image size=AvatarSize::Xs /> }.into_any()
                                    }
                                    Lead::Color(c) => {
                                        view! { <span class="pl-search-menu__swatch" style=format!("background:{c}")></span> }
                                            .into_any()
                                    }
                                    Lead::Icon(icon, color) => view! { <Icon icon=icon color=color /> }.into_any(),
                                    Lead::None => ().into_any(),
                                };
                                view! {
                                    <div
                                        class="pl-search-menu__item"
                                        role="option"
                                        data-selected=move || (index.get() == i).then_some("")
                                        data-action=item.action.then_some("")
                                        data-disabled=disabled.then_some("")
                                        on:mouseenter=move |_| index.set(i)
                                        on:click=move |_| {
                                            if !disabled {
                                                on_select.run(key.clone());
                                            }
                                        }
                                    >
                                        <span class="pl-search-menu__lead">{lead}</span>
                                        <span class="pl-search-menu__title">{item.title.clone()}</span>
                                        {(!item.subtitle.is_empty())
                                            .then(|| view! { <span class="pl-search-menu__sub">{item.subtitle.clone()}</span> })}
                                    </div>
                                }
                                    .into_any()
                            })
                            .collect_view()
                            .into_any()
                    }}
                </div>
            </Portal>
        </Show>
    }
}
