//! `/settings` and `/settings/:tab` (profile, account, appearance,
//! notifications, shortcuts, workspace, api).

use leptos::prelude::*;
use leptos_meta::Title;
use leptos_router::hooks::use_params_map;

use crate::{
    components::{
        layout::MainHeader,
        ui::{Heading, HeadingSize},
    },
    features::settings::{SettingsView, TABS, tab_or_default},
};

#[component]
pub fn SettingsPage() -> impl IntoView {
    let params = use_params_map();
    let tab = Signal::derive(move || params.with(|p| p.get("tab").unwrap_or_default()));
    let title = move || {
        let id = tab_or_default(&tab.get());
        let label = TABS
            .iter()
            .find(|(t, _, _)| *t == id)
            .map(|(_, l, _)| *l)
            .unwrap_or("Settings");
        format!("{label} · Settings | Planio")
    };
    view! {
        <Title text=title />
        <div class="pl-page pl-page--fill" data-testid="Settings">
            <MainHeader>
                <div class="pl-page-header__col" style="justify-content:center">
                    <Heading level=2 size=HeadingSize::Lg>
                        "Settings"
                    </Heading>
                </div>
            </MainHeader>
            <SettingsView tab=tab />
        </div>
    }
}
