//! `components/ui/logo`: the Stack mark (three stacked task bars on a coral
//! tile) with the Planio wordmark (Poppins bold, `currentColor` text).

use leptos::prelude::*;

#[component]
pub fn Logo(
    #[prop(into, optional)] class: String,
    #[prop(into, optional)] style: String,
) -> impl IntoView {
    view! {
        <svg
            class=super::cx(["pl-logo", &class])
            style=style
            viewBox="0 0 84 25"
            role="img"
            aria-label="Planio"
        >
            // The Stack mark: drawn on a 160 grid (same as public/favicon.svg),
            // scaled to a 22-unit tile.
            <g transform="translate(1 1.5) scale(0.1375)">
                <rect width="160" height="160" rx="36" fill="#FF6B4A" />
                <rect x="32" y="94" width="96" height="32" rx="16" fill="#2A0F3D" />
                <rect x="44" y="62" width="72" height="28" rx="14" fill="#FFF1E6" />
                <rect x="56" y="34" width="48" height="24" rx="12" fill="#FFD23F" />
                <path
                    d="M50 110l6 6 12-12"
                    fill="none"
                    stroke="#FF6B4A"
                    stroke-width="7"
                    stroke-linecap="round"
                    stroke-linejoin="round"
                />
            </g>
            <text
                x="27"
                y="18.6"
                fill="currentColor"
                font-family="Poppins, Roboto, sans-serif"
                font-weight="700"
                font-size="16.5"
                letter-spacing="-0.2"
            >
                "planio"
            </text>
        </svg>
    }
}
