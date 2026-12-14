//! Settings (`/settings/:tab`): profile, account & security, appearance &
//! layout, notifications, keyboard shortcuts, workspace, API & MCP.
//!
//! - [`state`]: `PreferencesState` (provided at the app root, applied to
//!   `<html>`, cookie mirror for flash-free SSR, live sync across tabs).
//! - [`layout`]: "Save layout as default" for task lists.
//! - [`shortcuts`]: the global keyboard shortcuts and the `?` dialog.
//! - [`browser`]: desktop notifications (see `features::notify`).
//! - The tabs: [`profile`], [`account`], [`appearance`], [`notifications`].

pub mod account;
pub mod appearance;
pub mod browser;
pub mod graphql;
pub mod layout;
pub mod notifications;
pub mod profile;
pub mod shortcuts;
pub mod state;
pub(crate) mod widgets;

use leptos::prelude::*;

pub use state::{
    PreferencesState, PreferencesSync, load_preferences, provide_preferences, request_html_attrs,
    use_prefs,
};

use crate::{
    components::ui::{Icon, IconName, Switch},
    features::{access::ApiTokensSettings, collab::WorkspaceAdminSettings},
};

/// A settings tab: `(route segment, label, icon)`.
pub const TABS: &[(&str, &str, IconName)] = &[
    ("profile", "Profile", IconName::User),
    ("account", "Account & security", IconName::LockAlt),
    ("appearance", "Appearance & layout", IconName::SliderAlt),
    ("notifications", "Notifications", IconName::Bell),
    ("shortcuts", "Keyboard shortcuts", IconName::Table),
    ("workspace", "Workspace", IconName::Group),
    ("features", "Features", IconName::Customize),
    ("api", "API & MCP", IconName::CodeAlt),
    ("webhooks", "Webhooks", IconName::GitPullRequest),
];

/// The tab for a route segment (unknown → profile).
pub fn tab_or_default(tab: &str) -> &'static str {
    TABS.iter()
        .find(|(id, _, _)| *id == tab)
        .map(|(id, _, _)| *id)
        .unwrap_or("profile")
}

/// Developer tabs belong to the Integrations bundle.
fn tab_shown(id: &str) -> bool {
    match id {
        "api" | "webhooks" => crate::features::onboarding::has_bundle(
            planio_core::models::features::Bundle::Integrations,
        ),
        _ => true,
    }
}

/// The settings page body: tab list on the left, the tab on the right.
#[component]
pub fn SettingsView(#[prop(into)] tab: Signal<String>) -> impl IntoView {
    let current = Memo::new(move |_| tab_or_default(&tab.get()));
    view! {
        <div class="pl-settings">
            <nav class="pl-settings__tabs" aria-label="Settings">
                {TABS
                    .iter()
                    .filter(|(id, _, _)| tab_shown(id))
                    .map(|(id, label, icon)| {
                        let id = *id;
                        view! {
                            <a
                                href=format!("/settings/{id}")
                                class="pl-settings__tab"
                                data-selected=move || (current.get() == id).then_some("")
                                aria-current=move || (current.get() == id).then_some("page")
                            >
                                <Icon icon=*icon />
                                <span>{*label}</span>
                            </a>
                        }
                    })
                    .collect_view()}
            </nav>
            <div class="pl-settings__content">
                {move || match current.get() {
                    "account" => view! { <account::AccountTab /> }.into_any(),
                    "appearance" => view! { <appearance::AppearanceTab /> }.into_any(),
                    "notifications" => view! { <notifications::NotificationsTab /> }.into_any(),
                    "shortcuts" => view! { <ShortcutsTab /> }.into_any(),
                    "workspace" => view! { <WorkspaceAdminSettings /> }.into_any(),
                    "features" => view! { <crate::features::onboarding::FeaturesTab /> }.into_any(),
                    "api" => view! { <ApiTokensSettings /> }.into_any(),
                    "webhooks" => view! { <crate::features::integrations::WebhooksSettings /> }.into_any(),
                    _ => view! { <profile::ProfileTab /> }.into_any(),
                }}
            </div>
        </div>
    }
}

#[component]
fn ShortcutsTab() -> impl IntoView {
    let prefs = use_prefs();
    let enabled = Signal::derive(move || prefs.prefs.with(|p| p.shortcuts_enabled));
    view! {
        <widgets::Section title="Keyboard shortcuts" description="Press ? anywhere in the app to see this list.">
            <widgets::Row label="Enable keyboard shortcuts" hint="Single-key shortcuts never fire while you type in a field.">
                <Switch
                    checked=enabled
                    label="Enable keyboard shortcuts"
                    on_change=Callback::new(move |v: bool| {
                        prefs.update(planio_core::models::PreferencesPatch {
                            shortcuts_enabled: Some(v),
                            ..Default::default()
                        })
                    })
                />
            </widgets::Row>
            <div data-disabled=move || (!enabled.get()).then_some("") class="pl-settings__shortcuts">
                <shortcuts::ShortcutsTable />
            </div>
        </widgets::Section>
    }
}
