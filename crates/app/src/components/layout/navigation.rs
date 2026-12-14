//! The dark sidebar (`components/layout/navigation`): header with logo and collapse
//! toggle, main nav (Home / My Tasks / Inbox / Portfolios / Goals), Favorites and
//! Saved searches (`features::collab::SavedSearchesNav`) accordions, the workspace section (teammates + projects) and the
//! footer (Invite teammates, Help). 240px wide, 53px collapsed.

use leptos::prelude::*;
use leptos_router::hooks::use_location;
use planio_core::models::SidebarSection;

use super::modals::use_modals;
use crate::{
    components::ui::{
        AccordionItem, AccordionTrigger, Avatar, AvatarSize, ButtonVariant, ColorBox, ColorBoxSize,
        Icon, IconButton, IconName, IconSize, Logo, Menu, MenuGroupLabel, MenuItem, MenuSeparator,
        MenuTrigger, Palette, Placement, Separator,
    },
    features::{
        collab::{HelpMenu, SavedSearchesNav},
        project::{ProjectMenuItems, ProjectMenuOptions},
        settings::use_prefs,
    },
    state::global::GlobalState,
};

/// Sidebar expanded/collapsed.
#[derive(Clone, Copy)]
pub struct NavState {
    pub expanded: RwSignal<bool>,
}

pub fn provide_nav() -> NavState {
    let s = NavState {
        expanded: RwSignal::new(true),
    };
    provide_context(s);
    s
}

pub fn use_nav() -> NavState {
    expect_context::<NavState>()
}

/// Whether a sidebar section is shown (Settings → Appearance & layout). Tracked.
fn shown(section: SidebarSection) -> bool {
    !use_prefs().prefs.with(|p| p.is_section_hidden(section))
}

/// First three characters, as the collapsed sidebar shows names.
fn short(name: &str, expanded: bool) -> String {
    if expanded {
        name.to_owned()
    } else {
        name.chars().take(3).collect()
    }
}

#[component]
pub fn Navigation() -> impl IntoView {
    let nav = use_nav();
    view! {
        <nav class="pl-nav pl-dark" data-collapsed=move || (!nav.expanded.get()).then_some("")>
            <NavHeader />
            <MainNav />
            <div class="pl-nav__scroll">
                <Show when=move || shown(SidebarSection::Favorites)>
                    <Favorites />
                </Show>
                <Show when=move || shown(SidebarSection::SavedSearches)>
                    <SavedSearches />
                </Show>
                <WorkspaceSection />
            </div>
            <NavFooter />
        </nav>
    }
}

#[component]
fn NavHeader() -> impl IntoView {
    let nav = use_nav();
    view! {
        <div class="pl-nav__header">
            <Show when=move || nav.expanded.get()>
                <a href="/" class="pl-nav__logo pl-link" aria-label="Home">
                    <Logo />
                </a>
            </Show>
            <IconButton
                label="expand button"
                variant=ButtonVariant::Ghost
                light=true
                class="pl-nav__toggle"
                on:click=move |_| nav.expanded.update(|e| *e = !*e)
            >
                <Icon icon=IconName::Menu />
            </IconButton>
        </div>
    }
}

/// One sidebar link.
#[component]
fn NavListItem(
    #[prop(into)] name: String,
    icon: IconName,
    #[prop(into)] href: Signal<String>,
    #[prop(into, optional)] selected: Signal<bool>,
    /// The list item itself is disabled (opacity .6).
    #[prop(optional)]
    disabled: bool,
    /// The link is faded with the disabled style (opacity .4).
    #[prop(optional)]
    faded: bool,
    /// Show the unread notifications badge.
    #[prop(optional)]
    unread_badge: bool,
) -> impl IntoView {
    // `href` / `selected` are usually derived in the parent (`MainNav`). When a
    // route change unmounts the app shell, the parent's signals can be disposed
    // before these attribute effects; `try_get` skips that last run instead of
    // panicking (a panic aborts the whole wasm app).
    view! {
        <li class="pl-nav__item" data-disabled=disabled.then_some("")>
            <a
                href=move || href.try_get().unwrap_or_default()
                class="pl-nav__link"
                data-selected=move || selected.try_get().unwrap_or(false).then_some("")
                data-faded=faded.then_some("")
            >
                <Icon icon=icon />
                <span class="pl-nav__label">{name}</span>
                {unread_badge.then(|| view! { <crate::features::notify::UnreadBadge /> })}
            </a>
        </li>
    }
}

#[component]
fn MainNav() -> impl IntoView {
    let location = use_location();
    let path = location.pathname;
    let prefs = use_prefs();
    let my_tasks_href = Signal::derive(move || {
        format!(
            "/my_tasks/{}",
            crate::features::onboarding::shown_view(
                prefs.prefs.with(|p| p.default_my_tasks_view.as_str())
            )
        )
    });
    view! {
        <ul class="pl-nav__list pl-nav__main">
            <NavListItem name="Home" icon=IconName::Home href="/" selected=Signal::derive(move || path.get() == "/") />
            <NavListItem
                name="My Tasks"
                icon=IconName::CheckCircle
                href=my_tasks_href
                selected=Signal::derive(move || path.get().starts_with("/my_tasks"))
            />
            <NavListItem
                name="Inbox"
                icon=IconName::Bell
                href="/inbox"
                unread_badge=true
                selected=Signal::derive(move || path.get().starts_with("/inbox"))
            />
            <crate::features::onboarding::BundleGate bundle=planio_core::models::features::Bundle::Automation>
                <NavListItem
                    name="Workload"
                    icon=IconName::Group
                    href="/workload"
                    selected=Signal::derive(move || path.get().starts_with("/workload"))
                />
            </crate::features::onboarding::BundleGate>
            <Show when=move || shown(SidebarSection::Portfolios) && crate::features::onboarding::has_bundle(planio_core::models::features::Bundle::Team)>
                <NavListItem
                    name="Portfolios"
                    icon=IconName::BarChart
                    href="/portfolios"
                    selected=Signal::derive(move || path.get().starts_with("/portfolios"))
                />
                <NavListItem
                    name="Goals"
                    icon=IconName::Rocket
                    href="/goals"
                    selected=Signal::derive(move || path.get().starts_with("/goals"))
                />
            </Show>
        </ul>
    }
}

/// A collapsible sidebar section.
#[component]
fn NavSection(#[prop(into)] title: Signal<String>, children: ChildrenFn) -> impl IntoView {
    view! {
        <Separator />
        <div class="pl-flex-col">
            <AccordionItem>
                <AccordionTrigger slot class="pl-nav__section-trigger">
                    <h4 class="pl-nav__section-title">{move || title.get()}</h4>
                </AccordionTrigger>
                <div class="pl-nav__panel">{children()}</div>
            </AccordionItem>
        </div>
    }
}

#[component]
fn Favorites() -> impl IntoView {
    let nav = use_nav();
    let g = expect_context::<GlobalState>();
    let title = Signal::derive(move || {
        String::from(if nav.expanded.get() {
            "Favorites"
        } else {
            "Fav"
        })
    });
    view! {
        <NavSection title=title>
            <div class="pl-flex-col pl-flex-1">
                <For each=move || g.favorite_project_ids.get() key=|id| id.clone() let:id>
                    <ProjectListItem project_id=id favorite=true />
                </For>
            </div>
            <Show when=move || {
                g.workspace_id().is_some_and(|w| g.favorite_workspace_ids.with(|ids| ids.contains(&w)))
            }>
                <WorkspaceListItem />
            </Show>
        </NavSection>
    }
}

#[component]
fn SavedSearches() -> impl IntoView {
    let nav = use_nav();
    let title = Signal::derive(move || {
        String::from(if nav.expanded.get() {
            "Saved searches"
        } else {
            "Sav"
        })
    });
    view! {
        <NavSection title=title>
            <SavedSearchesNav />
        </NavSection>
    }
}

/// Favorited workspace row.
#[component]
fn WorkspaceListItem() -> impl IntoView {
    let nav = use_nav();
    let g = expect_context::<GlobalState>();
    let location = use_location();
    let id = move || g.workspace_id().unwrap_or_default();
    let name = move || {
        g.workspace
            .with(|w| w.as_ref().map(|w| w.name.clone()))
            .unwrap_or_default()
    };
    view! {
        <a
            href=move || format!("/workspaces/{}/overview", id())
            class="pl-nav__row pl-link"
            data-selected=move || location.pathname.get().starts_with(&format!("/workspaces/{}", id())).then_some("")
        >
            <span class="pl-nav__row-main">
                <Show when=move || nav.expanded.get()>
                    {move || {
                        let has_icon = crate::features::media::use_media()
                            .and_then(|m| m.workspace_icon(&id()))
                            .is_some();
                        if has_icon {
                            view! { <crate::features::media::WorkspaceIcon workspace_id=Signal::derive(id) size=16 /> }.into_any()
                        } else {
                            view! { <Icon icon=IconName::Group size=IconSize::Sm color="fg.muted" /> }.into_any()
                        }
                    }}
                </Show>
                <span class="pl-nav__row-text">{move || short(&name(), nav.expanded.get())}</span>
            </span>
        </a>
    }
}

/// A project row, also used under Favorites.
#[component]
fn ProjectListItem(
    #[prop(into)] project_id: String,
    #[prop(optional)] favorite: bool,
) -> impl IntoView {
    let nav = use_nav();
    let g = expect_context::<GlobalState>();
    let location = use_location();
    let prefs = use_prefs();
    // `try_with_value` throughout: these closures subscribe to the location and
    // global state, so they can run once more after a route change has disposed
    // this item (e.g. leaving the app shell for a 404 or print page). A panic
    // there aborts the whole wasm app.
    let id = StoredValue::new(project_id);
    let name = move || {
        id.try_with_value(|id| g.projects.with(id, |p| p.map(|p| p.name.clone())))
            .flatten()
            .unwrap_or_default()
    };
    let color = Signal::derive(move || {
        id.try_with_value(|id| g.project_color(id))
            .unwrap_or_default()
    });
    let selected = move || {
        id.try_with_value(|id| {
            location
                .pathname
                .get()
                .starts_with(&format!("/projects/{id}"))
        })
        .unwrap_or(false)
    };
    view! {
        <Show when=move || id.try_with_value(|id| g.projects.contains(id)).unwrap_or(false)>
            <a
                href=move || {
                    let view = crate::features::onboarding::shown_view(prefs.prefs.with(|p| p.default_project_view.as_str()));
                    id.try_with_value(|id| format!("/projects/{id}/{view}"))
                        .unwrap_or_default()
                }
                class="pl-nav__row pl-link"
                data-selected=move || selected().then_some("")
            >
                <span class="pl-nav__row-main">
                    <Show when=move || nav.expanded.get()>
                        <ColorBox
                            color=color
                            size=ColorBoxSize::Xs
                            style=if favorite { "margin-left:var(--spacing-1)" } else { "" }
                        />
                    </Show>
                    <span class="pl-nav__row-text">{move || short(&name(), nav.expanded.get())}</span>
                </span>
                <span on:click=|ev| {
                    ev.prevent_default();
                    ev.stop_propagation();
                }>
                    <Menu placement=Placement::BottomStart>
                        <MenuTrigger slot>
                            <IconButton label="Project menu" unstyled=true>
                                <Icon icon=IconName::DotsHorizontalRounded class="pl-clickable-light" />
                            </IconButton>
                        </MenuTrigger>
                        <ProjectMenuItems
                            project_id=id.get_value()
                            options=ProjectMenuOptions {
                                add_favorite: true,
                                duplicate_project: true,
                                archive_project: true,
                                delete_project: true,
                                ..Default::default()
                            }
                        />
                    </Menu>
                </span>
            </a>
        </Show>
    }
}

/// Workspace header row with the "+" create menu, teammates and project list (`projects/`).
#[component]
fn WorkspaceSection() -> impl IntoView {
    let nav = use_nav();
    let g = expect_context::<GlobalState>();
    let modals = use_modals();
    let planning = crate::features::planning::project_actions::use_planning_ui();
    let cm = expect_context::<crate::features::collab::CollabModals>();
    let location = use_location();
    let ws_id = move || g.workspace_id().unwrap_or_default();
    let name = move || {
        g.workspace
            .with(|w| w.as_ref().map(|w| w.name.clone()))
            .unwrap_or_else(|| "My Workspace".into())
    };
    let selected = move || {
        let id = ws_id();
        !id.is_empty()
            && location
                .pathname
                .get()
                .starts_with(&format!("/workspaces/{id}"))
    };
    view! {
        <Separator />
        <div class="pl-flex-col pl-flex-1">
            <div class="pl-nav__row" data-selected=move || selected().then_some("")>
                <div class="pl-flex pl-flex-1" style="min-width:0">
                    <a href=move || format!("/workspaces/{}/overview", ws_id()) class="pl-link pl-w-full pl-nav__workspace-link">
                        <crate::features::media::WorkspaceIcon workspace_id=Signal::derive(ws_id) size=18 class="pl-nav__workspace-icon" />
                        <span class="pl-nav__label pl-truncate pl-flex-1">{move || short(&name(), nav.expanded.get())}</span>
                    </a>
                </div>
                <Menu placement=Placement::BottomEnd>
                    <MenuTrigger slot>
                        <IconButton label="Create" unstyled=true>
                            <Icon icon=IconName::Plus class="pl-clickable-light" />
                        </IconButton>
                    </MenuTrigger>
                    <MenuGroupLabel>"Create project"</MenuGroupLabel>
                    <MenuItem on_select=move || cm.template.set(true)>
                        <Icon icon=IconName::Layout />
                        "Use a template"
                    </MenuItem>
                    <MenuItem on_select=move || planning.templates.set(true)>
                        <Icon icon=IconName::Layout />
                        "Use one of your templates"
                    </MenuItem>
                    <MenuItem on_select=move || cm.import.set(true)>
                        <Icon icon=IconName::Spreadsheet />
                        "Import spreadsheet"
                    </MenuItem>
                    <MenuItem on_select=move || modals.create_project.set(true)>
                        <Icon icon=IconName::FileBlank />
                        "Blank project"
                    </MenuItem>
                    <MenuSeparator />
                    <MenuItem on_select=move || modals.invite.set(true)>
                        <Icon icon=IconName::UserPlus />
                        "Invite people"
                    </MenuItem>
                </Menu>
            </div>
            <Show when=move || nav.expanded.get() && shown(SidebarSection::Teammates)>
                <div class="pl-nav__teammates">
                    <For each=move || g.teammates.all() key=|t| t.id.clone() let:t>
                        <Avatar name=t.name.clone() src=t.image.clone() size=AvatarSize::Xs />
                    </For>
                    <button
                        type="button"
                        class="pl-icon-button--unstyled"
                        aria-label="Invite people"
                        on:click=move |_| modals.invite.set(true)
                    >
                        <Avatar size=AvatarSize::Xs palette=Palette::Gray clickable=true />
                    </button>
                </div>
            </Show>
            <Show when=move || shown(SidebarSection::Projects)>
                <For each=move || g.active_project_ids() key=|id| id.clone() let:id>
                    <ProjectListItem project_id=id />
                </For>
                <a href="/archived_projects" class="pl-nav__row pl-link pl-nav__archived-link">
                    <span class="pl-nav__row-main">
                        <Show when=move || nav.expanded.get()>
                            <Icon icon=IconName::TrashAlt size=IconSize::Sm color="fg.muted" />
                        </Show>
                        <span class="pl-nav__row-text">
                            {move || if nav.expanded.get() { "Archived & deleted" } else { "Arch" }}
                        </span>
                    </span>
                </a>
            </Show>
        </div>
    }
}

#[component]
fn NavFooter() -> impl IntoView {
    let location = use_location();
    view! {
        <ul class="pl-nav__footer">
            <Separator />
            <li>
                <a
                    href="/settings"
                    class="pl-nav__footer-item pl-link"
                    data-selected=move || location.pathname.get().starts_with("/settings").then_some("")
                >
                    <Icon icon=IconName::SliderAlt />
                    <span class="pl-nav__label">"Settings"</span>
                </a>
            </li>
            <li>
                <HelpMenu />
            </li>
        </ul>
    }
}
