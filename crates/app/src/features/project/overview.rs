//! The project Overview tab:
//! description, project roles and key resources on the left; the timeline (due
//! date, members joined, project created) on the right.

use leptos::prelude::*;

use super::{
    commands::{remove_project_owner, set_project_owner, set_project_teammate_role},
    due_date::ProjectDueDate,
    modals::{DescriptionTitleInput, ProjectDescription, ShareTab},
};
use crate::{
    components::{
        layout::use_modals,
        ui::{
            AvatarSize, Button, ButtonSize, Heading, HeadingSize, Icon, IconName, IconSize, Menu,
            MenuItem, MenuTrigger, Palette, Placement, Popover, PopoverBody, PopoverTrigger,
            dates::{format_created_at, tz_offset},
        },
    },
    features::teammate::TeammateAvatar,
    realtime::{request_id, use_subscription},
    state::global::{GlobalState, ProjectTeammate},
};

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProjectTeammateUpdated {
    project_teammate_updated: ProjectTeammate,
}

/// Live role/owner changes of one member (`projectTeammateUpdated(id:)`).
#[component]
fn MemberSubscription(project_id: String, project_teammate_id: String) -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let id = project_teammate_id.clone();
    use_subscription::<ProjectTeammateUpdated, _, _>(
        super::graphql::PROJECT_TEAMMATE_UPDATED,
        move || Some(serde_json::json!({ "id": id, "requestId": request_id() })),
        move |d| {
            let pt = d.project_teammate_updated;
            g.projects.update(&project_id, |p| {
                if let Some(x) = p.project_teammates.iter_mut().find(|x| x.id == pt.id) {
                    let teammate = x.teammate.take();
                    *x = ProjectTeammate {
                        teammate: pt.teammate.clone().or(teammate),
                        ..pt.clone()
                    };
                }
            });
        },
    );
}

#[component]
pub fn ProjectOverview(#[prop(into)] project_id: Signal<String>) -> impl IntoView {
    let g = expect_context::<GlobalState>();
    view! {
        <div class="pl-overview">
            <div class="pl-overview__left">
                <div class="pl-overview__left-content">
                    <div class="pl-flex-col pl-project-cover-setting">
                        <crate::features::media::ProjectCoverSetting project_id=project_id />
                    </div>
                    <div class="pl-flex-col">
                        <DescriptionTitleInput project_id=project_id large=true />
                        <ProjectDescription project_id=project_id />
                    </div>
                    <crate::features::planning::status::ProjectStatusSection project_id=project_id />
                    <ProjectRolesSection project_id=project_id />
                    <crate::features::planning::key_resources::KeyResourcesSection project_id=project_id />
                    <crate::features::integrations::ProjectDocsResources project_id=project_id />
                </div>
            </div>
            <div class="pl-overview__right">
                <div class="pl-overview__right-content">
                    <div class="pl-timeline__item pl-timeline__item--dashed">
                        <ProjectDueDate project_id=project_id timeline=true />
                    </div>
                    <For
                        each=move || {
                            let mut pts = g.project_teammates(&project_id.get());
                            pts.sort_by(|a, b| a.created_at.cmp(&b.created_at));
                            pts
                        }
                        key=|pt| (pt.id.clone(), pt.teammate_id.clone())
                        let:pt
                    >
                        <JoinedTeammate project_id=project_id project_teammate=pt />
                    </For>
                    <ProjectCreated project_id=project_id />
                </div>
            </div>
            <For
                each=move || { g.project_teammates(&project_id.get()).into_iter().map(|pt| pt.id).collect::<Vec<String>>() }
                key=|id| id.clone()
                let:id
            >
                <MemberSubscription project_id=project_id.get_untracked() project_teammate_id=id />
            </For>
        </div>
    }
}

#[component]
fn ProjectRolesSection(project_id: Signal<String>) -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let modals = use_modals();
    view! {
        <div class="pl-flex-col" style="margin-top:var(--spacing-8)">
            <Heading level=2 size=HeadingSize::Md>
                "Project Roles"
            </Heading>
            <div class="pl-roles-grid">
                <button
                    type="button"
                    class="pl-role-button"
                    on:click=move |_| modals.share_project.set(Some((project_id.get_untracked(), ShareTab::Share)))
                >
                    <TeammateAvatar teammate_id=String::new() size=AvatarSize::Sm />
                    <span class="pl-text pl-text--sm pl-text--medium" style="color:var(--fg-muted)">"Add member"</span>
                </button>
                <For
                    each=move || {
                        let mut pts = g.project_teammates(&project_id.get());
                        pts.sort_by_key(|pt| !pt.is_owner);
                        pts
                    }
                    key=|pt| pt.id.clone()
                    let:pt
                >
                    <ProjectRoleItem project_id=project_id project_teammate_id=pt.id />
                </For>
            </div>
        </div>
    }
}

#[component]
fn ProjectRoleItem(project_id: Signal<String>, project_teammate_id: String) -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let ptid = StoredValue::new(project_teammate_id);
    let pt = Signal::derive(move || {
        ptid.with_value(|id| {
            g.project_teammates(&project_id.get())
                .into_iter()
                .find(|p| &p.id == id)
        })
        .unwrap_or_default()
    });
    let person = move || {
        g.person(&pt.with(|p| p.teammate_id.clone()))
            .unwrap_or_default()
    };
    let role_open = RwSignal::new(false);
    let role = RwSignal::new(String::new());
    let role_text = move || {
        let r = pt.with(|p| p.role.clone());
        if r.is_empty() {
            "+ Add role".to_owned()
        } else {
            r
        }
    };
    // Focus the role input once the popover has mounted (the popover focuses itself first).
    let role_input = NodeRef::<leptos::html::Input>::new();
    Effect::new(move |_| {
        if let Some(el) = role_input.get() {
            leptos::leptos_dom::helpers::request_animation_frame(move || {
                let _ = el.focus();
                el.select();
            });
        }
    });
    let save_role = move || {
        set_project_teammate_role(
            g,
            &project_id.get_untracked(),
            ptid.get_value(),
            role.get_untracked().trim().to_owned(),
        );
        role_open.set(false);
    };
    view! {
        <Popover open=role_open placement=Placement::BottomStart>
            <PopoverTrigger slot>
                <span class="pl-flex pl-w-full" on:click=|ev| ev.stop_propagation()>
                    <Menu placement=Placement::BottomStart trigger_class="pl-w-full">
                        <MenuTrigger slot>
                            <button type="button" class="pl-role-button" aria-label="Project role">
                                <TeammateAvatar teammate_id=Signal::derive(move || pt.with(|p| p.teammate_id.clone())) size=AvatarSize::Sm />
                                <span class="pl-role-button__text">
                                    <span class="pl-text pl-text--sm pl-text--medium pl-truncate">{move || person().name}</span>
                                    <span class="pl-text pl-text--xs" style="color:var(--fg-muted);margin-top:var(--spacing-1)">
                                        {role_text}
                                    </span>
                                </span>
                                <span class="pl-role-button__chevron">
                                    <Icon icon=IconName::ChevronDown color="fg.muted" />
                                </span>
                            </button>
                        </MenuTrigger>
                        <MenuItem on_select=move || {
                            role.set(pt.with_untracked(|p| p.role.clone()));
                            role_open.set(true);
                        }>{move || if pt.with(|p| p.role.is_empty()) { "Add role" } else { "Change role" }}</MenuItem>
                        {move || {
                            if pt.with(|p| p.is_owner) {
                                view! {
                                    <MenuItem
                                        class="pl-menu-item--alert"
                                        on_select=move || remove_project_owner(g, &project_id.get_untracked(), ptid.get_value())
                                    >
                                        "Remove as Project Owner"
                                    </MenuItem>
                                }
                                    .into_any()
                            } else {
                                view! {
                                    <MenuItem on_select=move || {
                                        set_project_owner(g, &project_id.get_untracked(), pt.with_untracked(|p| p.teammate_id.clone()))
                                    }>"Set as Project Owner"</MenuItem>
                                }
                                    .into_any()
                            }
                        }}
                        <MenuItem
                            class="pl-menu-item--alert"
                            disabled=Signal::derive(move || g.is_archived(&project_id.get()))
                            on_select=move || crate::features::planning::privacy::remove_member(g, project_id.get_untracked(), ptid.get_value())
                        >
                            "Remove from Project"
                        </MenuItem>
                    </Menu>
                </span>
            </PopoverTrigger>
            <PopoverBody>
                <label class="pl-text pl-text--xs pl-text--medium" style="color:var(--fg-muted)">
                    {move || format!("What is {}'s role on this project?", person().name)}
                </label>
                <form
                    class="pl-flex pl-items-center"
                    style="margin-top:var(--spacing-2);gap:var(--spacing-2)"
                    on:submit=move |ev| {
                        ev.prevent_default();
                        save_role();
                    }
                >
                    <crate::components::ui::Input
                        value=role
                        node_ref=role_input
                        size=crate::components::ui::InputSize::Sm
                        placeholder="e.g. Approver, Contributor, Tester"
                    />
                    <Button palette=Palette::Teal size=ButtonSize::Sm r#type="submit">
                        "Done"
                    </Button>
                </form>
            </PopoverBody>
        </Popover>
    }
}

#[component]
fn JoinedTeammate(project_id: Signal<String>, project_teammate: ProjectTeammate) -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let modals = use_modals();
    let tid = StoredValue::new(project_teammate.teammate_id.clone());
    let created = project_teammate.created_at.clone();
    let name = move || {
        let id = tid.get_value();
        if g.me_id().as_deref() == Some(id.as_str()) {
            "You".to_owned()
        } else {
            g.person(&id).map(|p| p.name).unwrap_or_default()
        }
    };
    view! {
        <div class="pl-timeline__item pl-timeline__item--solid">
            <div class="pl-timeline__icon">
                <Icon icon=IconName::Group color="fg.muted" size=IconSize::Xl />
            </div>
            <div class="pl-flex-col" style="margin-left:var(--spacing-2);margin-bottom:var(--spacing-8)">
                <h5
                    class="pl-heading pl-heading--sm pl-text-link--hover"
                    on:click=move |_| modals.share_project.set(Some((project_id.get_untracked(), ShareTab::Members)))
                >
                    {move || format!("{} joined", name())}
                </h5>
                <span class="pl-text pl-text--xs" style="color:var(--fg-muted)">{move || format_created_at(&created, tz_offset())}</span>
                <div style="margin-top:var(--spacing-2)">
                    <TeammateAvatar teammate_id=tid.get_value() size=AvatarSize::Xs />
                </div>
            </div>
        </div>
    }
}

#[component]
fn ProjectCreated(project_id: Signal<String>) -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let project = move || g.projects.get(&project_id.get()).unwrap_or_default();
    view! {
        <div class="pl-timeline__item">
            <div class="pl-timeline__icon">
                <Icon icon=IconName::OutlineProject color="fg.muted" size=IconSize::Xl />
            </div>
            <div class="pl-flex-col" style="margin-left:var(--spacing-2);margin-bottom:var(--spacing-8)">
                <h5 class="pl-heading pl-heading--sm">"Project created"</h5>
                <div class="pl-flex" style="margin-top:var(--spacing-1)">
                    <span class="pl-text pl-text--xs pl-text--bold">{move || g.person(&project().created_by).map(|p| p.name).unwrap_or_default()}</span>
                    <span class="pl-text pl-text--xs" style="margin-left:var(--spacing-2);color:var(--fg-muted)">
                        {move || format_created_at(&project().created_at, tz_offset())}
                    </span>
                </div>
            </div>
        </div>
    }
}
