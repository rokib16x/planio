//! `components/layout/main_header`: the 72px page header. Pages pass their title/tabs
//! as children; the right side has search, the "create" menu and the account menu.

use leptos::{prelude::*, task::spawn_local};

use super::modals::use_modals;
use crate::{
    auth::logout,
    components::ui::{
        Avatar, AvatarSize, ButtonVariant, Icon, IconButton, IconName, IconSize, Menu, MenuItem,
        MenuSeparator, MenuSub, MenuTrigger, Placement,
    },
    features::{collab::CollabModals, search::SearchMenu},
    state::global::{GlobalState, switch_workspace},
};

#[component]
pub fn MainHeader(
    /// Sticky with a white background (list views).
    #[prop(optional)]
    sticky: bool,
    /// Adds the `shadow: sm` shown while the page scrolls.
    #[prop(into, optional)]
    scrolling: Signal<bool>,
    children: Children,
) -> impl IntoView {
    view! {
        <div
            class=if sticky { "pl-main-header pl-main-header--sticky" } else { "pl-main-header" }
            data-scrolling=move || scrolling.get().then_some("")
        >
            <div class="pl-main-header__inner">
                <div class="pl-main-header__content">{children()}</div>
                <div class="pl-main-header__actions">
                    <div class="pl-main-header__stack">
                        <crate::features::onboarding::BundleGate bundle=planio_core::models::features::Bundle::Automation><crate::features::automation::HeaderTimer /></crate::features::onboarding::BundleGate>
                        <SearchMenu />
                        <crate::features::integrations::PaletteButton />
                        <AddButton />
                        <MyAccountAvatar />
                    </div>
                </div>
            </div>
        </div>
    }
}

/// The header's "+" button and its menu (task, project, message, invite).
#[component]
fn AddButton() -> impl IntoView {
    let modals = use_modals();
    let cm = expect_context::<CollabModals>();
    let g = expect_context::<GlobalState>();
    let navigate = crate::nav::stored_navigate();
    view! {
        <Menu placement=Placement::BottomEnd>
            <MenuTrigger slot>
                <IconButton label="Add button" variant=ButtonVariant::Subtle round=true>
                    <Icon icon=IconName::ListPlus />
                </IconButton>
            </MenuTrigger>
            <MenuItem on_select=move || cm.quick_task.set(true)>
                <IconText icon=IconName::CheckCircle>"Task"</IconText>
            </MenuItem>
            <MenuItem on_select=move || modals.create_project.set(true)>
                <IconText icon=IconName::OutlineProject>"Project"</IconText>
            </MenuItem>
            <crate::features::onboarding::BundleGate bundle=planio_core::models::features::Bundle::Team>
                <MenuItem on_select=move || {
                    let ws = g.workspace_id().unwrap_or_default();
                    navigate.with_value(|n| n(&format!("/workspaces/{ws}/messages?new=1"), Default::default()));
                }>
                    <IconText icon=IconName::MessageRoundedDots>"Message"</IconText>
                </MenuItem>
            </crate::features::onboarding::BundleGate>
            <MenuItem on_select=move || modals.invite.set(true)>
                <IconText icon=IconName::UserPlus>"Invite"</IconText>
            </MenuItem>
        </Menu>
    }
}

#[component]
fn IconText(icon: IconName, children: Children) -> impl IntoView {
    view! {
        <span class="pl-flex pl-items-center">
            <Icon icon=icon color="gray.500" style="margin-right:var(--spacing-2);margin-top:-2px" />
            <span class="pl-text--sm">{children()}</span>
        </span>
    }
}

/// The account menu's workspace list (the "My workspace" item): the
/// current workspace is checked; picking another one switches to it (remembered in
/// a cookie, see `state::global::switch_workspace`).
#[component]
fn WorkspaceSwitcher() -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let current = move || g.workspace_id().unwrap_or_default();
    view! {
        <For each=move || g.workspaces.get() key=|w| (w.id.clone(), w.name.clone()) let:w>
            {
                let id = StoredValue::new(w.id.clone());
                let selected = move || current() == id.get_value();
                view! {
                    <MenuItem
                        class="pl-account-menu__workspace"
                        on_select=move || {
                            if !selected() {
                                let id = id.get_value();
                                switch_workspace(&id, "/");
                            }
                        }
                    >
                        <span class="pl-truncate pl-flex-1">{w.name.clone()}</span>
                        <span class="pl-account-menu__check" data-selected=move || selected().then_some("")>
                            <Show when=selected>
                                <Icon icon=IconName::Check size=IconSize::Sm />
                            </Show>
                        </span>
                    </MenuItem>
                }
            }
        </For>
    }
}

/// The account avatar menu ("My Settings…" and "Logout").
#[component]
fn MyAccountAvatar() -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let cm = expect_context::<CollabModals>();
    let navigate = crate::nav::stored_navigate();
    let email = move || {
        g.me.with(|m| m.as_ref().map(|m| m.email.clone()))
            .unwrap_or_default()
    };
    let name = Signal::derive(move || {
        g.me.with(|m| m.as_ref().map(|m| m.name.clone()))
            .unwrap_or_default()
    });
    let image = Signal::derive(move || {
        g.me.with(|m| m.as_ref().map(|m| m.image.clone()))
            .unwrap_or_default()
    });
    view! {
        <Menu placement=Placement::BottomEnd>
            <MenuTrigger slot>
                <button type="button" class="pl-main-header__avatar-button" aria-label="My account">
                    <Avatar name=name src=image size=AvatarSize::Sm />
                </button>
            </MenuTrigger>
            <div class="pl-account-menu__who">
                <span class="pl-text pl-text--sm pl-text--medium pl-truncate">{move || name.get()}</span>
                <span class="pl-text pl-text--xs pl-truncate" style="color:var(--fg-muted)">{email}</span>
            </div>
            <MenuSeparator />
            <WorkspaceSwitcher />
            <MenuSeparator />
            <MenuItem on_select=move || navigate.with_value(|n| n("/settings/profile", Default::default()))>"My Settings..."</MenuItem>
            <MenuItem on_select=move || navigate.with_value(|n| n("/admin", Default::default()))>"Admin Console"</MenuItem>
            <MenuSub label="More">
                <MenuItem on_select=move || cm.create_workspace.set(true)>"Create New Workspace"</MenuItem>
                <MenuItem on_select=move || cm.leave.set(true)>"Remove me from this Workspace"</MenuItem>
            </MenuSub>
            <MenuSeparator />
            <MenuItem on_select=move || {
                let _ = window().open_with_url_and_target("https://github.com/rokib16x/planio", "_blank");
            }>"Privacy Policy"</MenuItem>
            <MenuItem on_select=move || spawn_local(logout())>"Logout"</MenuItem>
        </Menu>
    }
}
