//! The project page header:
//! icon, name (click to rename), more-actions menu, details and favorite buttons, the
//! tab list, member avatars and the Share button.

use leptos::prelude::*;
use planio_core::models::features::Bundle;

use super::{
    commands::{ProjectPatch, copy_project_link, update_project},
    components::{FavoriteStar, ProjectIconBox, SetColorAndIconMenu},
    modals::ShareTab,
};
use crate::{
    components::{
        layout::use_modals,
        ui::{
            AvatarSize, Button, ButtonSize, ButtonVariant, Icon, IconButton, IconName, IconSize,
            Menu, MenuItem, MenuSeparator, MenuSub, MenuTrigger, Placement, Separator, Tab,
            TabList, Tabs, Tooltip, TooltipSize,
        },
    },
    features::planning::project_actions::{
        self as actions, EmailTarget, FeedTarget, ImportTarget, use_planning_ui,
    },
    features::teammate::{AvatarGroup, TeammateAvatar},
    state::global::GlobalState,
};

/// The project name as an `h2` that turns into an input on click (Enter/blur saves,
/// Escape cancels).
#[component]
fn ProjectName(project_id: Signal<String>) -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let editing = RwSignal::new(false);
    let draft = RwSignal::new(String::new());
    let name = move || {
        g.projects
            .with(&project_id.get(), |p| p.map(|p| p.name.clone()))
            .unwrap_or_default()
    };
    let input_ref = NodeRef::<leptos::html::Input>::new();
    Effect::new(move |_| {
        if let Some(el) = input_ref.get() {
            let _ = el.focus();
            el.select();
        }
    });
    let commit = move || {
        if editing.try_get_untracked() != Some(true) {
            return;
        }
        editing.set(false);
        let Some(v) = draft.try_get_untracked() else {
            return;
        };
        let v = v.trim().to_owned();
        if !v.is_empty() && v != untrack(name) {
            update_project(
                g,
                &project_id.get_untracked(),
                ProjectPatch {
                    name: Some(v),
                    ..Default::default()
                },
            );
        }
    };
    view! {
        <Show
            when=move || editing.get()
            fallback=move || {
                view! {
                    <h2
                        class="pl-heading pl-heading--lg pl-project-name"
                        title="Click to rename"
                        tabindex="0"
                        on:click=move |_| {
                            draft.set(name());
                            editing.set(true);
                        }
                        on:keydown=move |ev| {
                            if ev.key() == "Enter" {
                                draft.set(name());
                                editing.set(true);
                            }
                        }
                    >
                        {name}
                    </h2>
                }
            }
        >
            <input
                node_ref=input_ref
                class="pl-heading pl-heading--lg pl-project-name pl-project-name--editing"
                aria-label="Project name"
                prop:value=move || draft.get()
                size=move || draft.with(|d| d.chars().count().max(4))
                on:input=move |ev| draft.set(event_target_value(&ev))
                on:keydown=move |ev| match ev.key().as_str() {
                    "Enter" => commit(),
                    "Escape" => editing.set(false),
                    _ => {}
                }
                on:blur=move |_| commit()
            />
        </Show>
    }
}

/// Project views after Overview, List and Board, with the bundle each needs.
const EXTRA_TABS: [(&str, &str, Bundle); 6] = [
    ("timeline", "Timeline", Bundle::Views),
    ("calendar", "Calendar", Bundle::Views),
    ("dashboard", "Dashboard", Bundle::Views),
    ("files", "Files", Bundle::FilesDocs),
    ("docs", "Docs", Bundle::FilesDocs),
    ("forms", "Forms", Bundle::Integrations),
];

/// The extra views this workspace has turned on (tracked).
fn extra_tabs() -> Vec<(&'static str, &'static str)> {
    EXTRA_TABS
        .iter()
        .filter(|(_, _, b)| crate::features::onboarding::has_bundle(*b))
        .map(|(v, l, _)| (*v, *l))
        .collect()
}

/// The chevron menu next to the name.
#[component]
fn MoreActionMenu(project_id: Signal<String>, tab: Signal<String>) -> impl IntoView {
    let modals = use_modals();
    let g = expect_context::<GlobalState>();
    let ui = use_planning_ui();
    let collab_modals = expect_context::<crate::features::collab::CollabModals>();
    let navigate = leptos_router::hooks::use_navigate();
    let archived = Signal::derive(move || g.is_archived(&project_id.get()));
    let template = move || {
        g.projects
            .with(&project_id.get(), |p| p.is_some_and(|p| p.is_template))
    };
    let id = move || project_id.get_untracked();
    view! {
        <Menu placement=Placement::BottomStart>
            <MenuTrigger slot>
                <IconButton label="More actions" variant=ButtonVariant::Ghost class="pl-header-icon-button" style="margin-left:var(--spacing-1)">
                    <Icon icon=IconName::ChevronDown color="fg.muted" />
                </IconButton>
            </MenuTrigger>
            <MenuItem disabled=archived on_select=move || modals.project_detail.set(Some(project_id.get_untracked()))>
                <Icon icon=IconName::Pencil color="fg.muted" />
                "Edit Project details"
            </MenuItem>
            {move || view! { <SetColorAndIconMenu project_id=project_id.get() /> }}
            <MenuSeparator />
            <MenuItem on_select=move || copy_project_link(&project_id.get_untracked())>
                <Icon icon=IconName::Link color="fg.muted" />
                "Copy project link"
            </MenuItem>
            <MenuItem disabled=archived on_select=move || actions::set_default_view(g, id(), tab.get_untracked())>
                <Icon icon=IconName::Save color="fg.muted" />
                "Save layout as default"
            </MenuItem>
            <MenuItem on_select=move || ui.duplicate_project.set(Some(id()))>
                <Icon icon=IconName::CopyAlt color="fg.muted" />
                "Duplicate"
            </MenuItem>
            <MenuItem disabled=archived on_select=move || actions::set_template(g, id(), !untrack(template))>
                <Icon icon=IconName::Layout color="fg.muted" />
                {move || if template() { "Convert to project" } else { "Convert to template" }}
            </MenuItem>
            <MenuItem on_select=move || collab_modals.add_to_portfolio.set(Some(id()))>
                <Icon icon=IconName::Plus color="fg.muted" />
                "Add to Portfolio"
            </MenuItem>
            <crate::features::notify::MuteMenuItem target_id=project_id />
            <MenuSeparator />
            <MenuSub label="Import">
                <MenuItem disabled=archived on_select=move || ui.import_csv.set(Some(ImportTarget::Project(id())))>"CSV"</MenuItem>
                <MenuItem disabled=archived on_select=move || ui.import_email.set(Some(EmailTarget::Project(id())))>"Email"</MenuItem>
            </MenuSub>
            <MenuSub label="Export/Print">
                <MenuItem on_select=move || ui.calendar.set(Some(FeedTarget::Project(id())))>"Sync to calendar"</MenuItem>
                <MenuItem on_select=move || actions::export(id(), "CSV")>"CSV"</MenuItem>
                <MenuItem on_select=move || actions::export(id(), "JSON")>"JSON"</MenuItem>
                <MenuItem on_select=move || actions::print(&id())>"Print"</MenuItem>
                <MenuItem on_select=move || actions::email(g, id())>"Email"</MenuItem>
            </MenuSub>
            {move || {
                if archived.get() {
                    view! { <MenuItem on_select=move || actions::unarchive(g, id())>"Unarchive"</MenuItem> }.into_any()
                } else {
                    view! { <MenuItem on_select=move || actions::archive(g, id())>"Archive"</MenuItem> }.into_any()
                }
            }}
            <MenuItem
                class="pl-menu-item--error"
                on_select={
                    let navigate = navigate.clone();
                    move || {
                        let navigate = navigate.clone();
                        actions::trash(g, id(), move || navigate("/", Default::default()));
                    }
                }
            >
                "Delete project"
            </MenuItem>
        </Menu>
    }
}

#[component]
pub fn ProjectHeader(
    #[prop(into)] project_id: Signal<String>,
    #[prop(into)] tab: Signal<String>,
    #[prop(into)] on_tab: Callback<String>,
) -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let modals = use_modals();
    let is_fav = Signal::derive(move || g.is_favorite_project(&project_id.get()));
    let fav_color = Signal::derive(move || g.project_color(&project_id.get()));
    let members_tooltip = Signal::derive(move || {
        format!(
            "Members of this {} team can find this project",
            g.workspace_name()
        )
    });
    view! {
        <div class="pl-page-header">
            <div class="pl-flex pl-items-center">
                <ProjectIconBox project_id=project_id size=48 icon_size=IconSize::Lg />
            </div>
            <Tabs value=tab on_change=on_tab class="pl-page-header__titles">
                <div class="pl-page-header__col">
                    <div class="pl-page-header__title-row">
                        <ProjectName project_id=project_id />
                        <MoreActionMenu project_id=project_id tab=tab />
                        {move || g.projects.with(&project_id.get(), |p| p.is_some_and(|p| p.is_private)).then(|| view! {
                            <span class="pl-plan-badge" title="Private to project members">
                                <Icon icon=IconName::LockAlt size=IconSize::Xs />
                                "Private"
                            </span>
                        })}
                        {move || g.is_archived(&project_id.get()).then(|| view! {
                            <span class="pl-plan-badge pl-plan-badge--archived">"Archived"</span>
                        })}
                        {move || g.projects.with(&project_id.get(), |p| p.is_some_and(|p| p.is_template)).then(|| view! {
                            <span class="pl-plan-badge">"Template"</span>
                        })}
                        <IconButton
                            label="Project detail"
                            variant=ButtonVariant::Ghost
                            class="pl-header-icon-button"
                            on:click=move |_| modals.project_detail.set(Some(project_id.get_untracked()))
                        >
                            <Icon icon=IconName::InfoCircle color="fg.muted" size=IconSize::Xs />
                        </IconButton>
                        <Tooltip
                            content="Starring adds favorites to your sidebar for easy access."
                            size=TooltipSize::Md
                            open_delay=500
                        >
                            <FavoriteStar
                                active=is_fav
                                color=fav_color
                                on_toggle=Callback::new(move |_| g.toggle_favorite_project(project_id.get_untracked()))
                                class="pl-header-icon-button pl-favorite-star--header"
                            />
                        </Tooltip>
                    </div>
                    <TabList class="pl-page-header__tabs">
                        <Tab value="overview">"Overview"</Tab>
                        <Tab value="list">"List"</Tab>
                        <Tab value="board">"Board"</Tab>
                        // The other views stay one click away under "More" so the
                        // header never clips them; the open one shows as a tab.
                        {move || {
                            let active = tab.get();
                            extra_tabs()
                                .into_iter()
                                .filter(|(v, _)| *v == active)
                                .map(|(v, l)| view! { <Tab value=v>{l}</Tab> })
                                .collect_view()
                        }}
                        {move || {
                            let active = tab.get();
                            let rest: Vec<_> = extra_tabs().into_iter().filter(|(v, _)| *v != active).collect();
                            (!rest.is_empty()).then(|| view! {
                                <Menu placement=Placement::BottomStart>
                                    <MenuTrigger slot>
                                        <button type="button" class="pl-tab pl-tab--more">
                                            "More"
                                            <Icon icon=IconName::ChevronDown size=IconSize::Xs />
                                        </button>
                                    </MenuTrigger>
                                    {rest
                                        .iter()
                                        .map(|&(v, l)| view! { <MenuItem on_select=move || on_tab.run(v.to_owned())>{l}</MenuItem> })
                                        .collect_view()}
                                </Menu>
                            })
                        }}
                    </TabList>
                </div>
            </Tabs>
            <div class="pl-flex pl-items-center">
                <Tooltip content=members_tooltip size=TooltipSize::Md open_delay=500>
                    <button
                        type="button"
                        class="pl-header-members"
                        aria-label="Project members"
                        on:click=move |_| modals.share_project.set(Some((project_id.get_untracked(), ShareTab::Members)))
                    >
                        <AvatarGroup overlap=true>
                            {move || {
                                g.project_teammate_ids(&project_id.get())
                                    .into_iter()
                                    .take(3)
                                    .map(|id| view! { <TeammateAvatar teammate_id=id size=AvatarSize::Xs show_profile=false /> })
                                    .collect_view()
                            }}
                        </AvatarGroup>
                    </button>
                </Tooltip>
            </div>
            <div class="pl-flex pl-items-center" style="margin-left:var(--spacing-2)">
                <crate::features::onboarding::BundleGate bundle=planio_core::models::features::Bundle::Automation><crate::features::automation::ProjectCustomizeButton project_id=project_id /></crate::features::onboarding::BundleGate>
            </div>
            <div class="pl-flex pl-items-center" style="margin-left:var(--spacing-2)">
                <Tooltip content=members_tooltip size=TooltipSize::Md open_delay=500>
                    <Button
                        variant=ButtonVariant::Outline
                        size=ButtonSize::Xs
                        on:click=move |_| modals.share_project.set(Some((project_id.get_untracked(), ShareTab::Share)))
                    >
                        <Icon icon=IconName::LockAlt size=IconSize::Xs style="margin-top:-1px" />
                        "Share"
                    </Button>
                </Tooltip>
            </div>
            <div class="pl-flex" style="margin:var(--spacing-4) var(--spacing-3)">
                <Separator vertical=true />
            </div>
        </div>
    }
}
