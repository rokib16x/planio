//! `components/ui/avatar` (Chakra avatar, subtle variant, teal palette by default).

use leptos::prelude::*;

use super::button::Palette;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AvatarSize {
    Xs2,
    Xs,
    Sm,
    #[default]
    Md,
    Lg,
    Xl,
    Xl2,
}

impl AvatarSize {
    fn class(self) -> &'static str {
        match self {
            Self::Xs2 => "pl-avatar--2xs",
            Self::Xs => "pl-avatar--xs",
            Self::Sm => "pl-avatar--sm",
            Self::Md => "pl-avatar--md",
            Self::Lg => "pl-avatar--lg",
            Self::Xl => "pl-avatar--xl",
            Self::Xl2 => "pl-avatar--2xl",
        }
    }
}

/// Chakra `getInitials`: first letters of the first and last words.
pub fn initials(name: &str) -> String {
    let words: Vec<&str> = name.split_whitespace().collect();
    let first = |w: &str| w.chars().next().map(String::from).unwrap_or_default();
    match words.as_slice() {
        [] => String::new(),
        [one] => first(one),
        [a, .., b] => format!("{}{}", first(a), first(b)),
    }
}

const FALLBACK_ICON: &str = r#"<svg viewBox="0 0 128 128" role="img" aria-label="avatar"><path fill="currentColor" d="M103,102.1388 C93.094,111.92 79.3504,118 64.1638,118 C48.8056,118 34.9294,111.768 25,101.7892 L25,95.2 C25,86.8096 31.981,80 40.6,80 L87.4,80 C96.019,80 103,86.8096 103,95.2 L103,102.1388 Z"></path><path fill="currentColor" d="M63.9961647,24 C51.2938136,24 41,34.2938136 41,46.9961647 C41,59.7061864 51.2938136,70 63.9961647,70 C76.6985159,70 87,59.7061864 87,46.9961647 C87,34.2938136 76.6985159,24 63.9961647,24"></path></svg>"#;

/// Avatar with image, initials or the default person icon.
#[component]
pub fn Avatar(
    #[prop(into, optional)] name: Signal<String>,
    #[prop(into, optional)] src: Signal<String>,
    #[prop(optional)] size: AvatarSize,
    #[prop(optional)] palette: Option<Palette>,
    #[prop(optional)] clickable: bool,
    #[prop(into, optional)] class: String,
    #[prop(into, optional)] style: String,
) -> impl IntoView {
    let class = super::cx([
        "pl-avatar",
        size.class(),
        palette.unwrap_or(Palette::Teal).class(),
        if clickable {
            "pl-avatar--clickable pl-clickable-light"
        } else {
            ""
        },
        &class,
    ]);
    view! {
        <span class=class style=style title=move || name.get()>
            {move || {
                let src = src.get();
                let n = name.get();
                if !src.is_empty() {
                    view! { <img class="pl-avatar__image" src=src alt=n /> }.into_any()
                } else if !n.trim().is_empty() {
                    view! { <span class="pl-avatar__fallback">{initials(&n)}</span> }.into_any()
                } else {
                    view! { <span class="pl-avatar__fallback pl-flex" style="width:100%;height:100%" inner_html=FALLBACK_ICON></span> }
                        .into_any()
                }
            }}
        </span>
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn initials() {
        assert_eq!(super::initials("Ada Lovelace"), "AL");
        assert_eq!(super::initials("ada"), "a");
        assert_eq!(super::initials("A B C"), "AC");
        assert_eq!(super::initials(""), "");
    }
}
