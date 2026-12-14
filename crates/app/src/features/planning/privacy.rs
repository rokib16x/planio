//! Project privacy and members: the privacy menu of the share dialog and
//! "Remove from project".

use leptos::{prelude::*, task::spawn_local};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{api::mutate, graphql as q};
use crate::{
    api::handle_error,
    components::ui::{
        Button, ButtonSize, ButtonVariant, Icon, IconName, IconSize, Menu, MenuItem, MenuTrigger,
        Placement, use_toasts,
    },
    realtime::request_id_value,
    state::global::{GlobalState, ProjectTeammate},
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PrivacyResult {
    project_teammates: Vec<ProjectTeammate>,
}

/// Make a project private (the viewer becomes a member) or public,
/// optimistically.
pub fn set_private(g: GlobalState, project_id: String, private: bool) {
    let toasts = use_toasts();
    let prev = untrack(|| g.projects.get(&project_id));
    g.projects.update(&project_id, |p| p.is_private = private);
    let input = json!({ "id": project_id, "isPrivate": private, "requestId": request_id_value().get_value() });
    spawn_local(async move {
        match mutate::<PrivacyResult>(q::SET_PROJECT_PRIVACY, "setProjectPrivacy", input).await {
            Ok(r) => {
                g.projects
                    .update(&project_id, |p| p.project_teammates = r.project_teammates);
                toasts.success(
                    "",
                    if private {
                        "Only project members can see this project now."
                    } else {
                        "Everyone in the workspace can see this project now."
                    },
                );
            }
            Err(e) => {
                if let Some(p) = prev {
                    g.projects.upsert(p);
                }
                let e = handle_error(e);
                toasts.error("Couldn't change who can see the project", e.to_string());
            }
        }
    });
}

/// "Remove from project", optimistically. Removing yourself from a private
/// project drops it from your sidebar.
pub fn remove_member(g: GlobalState, project_id: String, project_teammate_id: String) {
    let toasts = use_toasts();
    let prev = untrack(|| g.projects.get(&project_id));
    let me = untrack(|| g.me_id()).unwrap_or_default();
    let removing_me = prev.as_ref().is_some_and(|p| {
        p.project_teammates
            .iter()
            .any(|pt| pt.id == project_teammate_id && pt.teammate_id == me)
    });
    let private = prev.as_ref().is_some_and(|p| p.is_private);
    g.projects.update(&project_id, |p| {
        p.project_teammates
            .retain(|pt| pt.id != project_teammate_id)
    });
    let input = json!({ "id": project_teammate_id, "requestId": request_id_value().get_value() });
    spawn_local(async move {
        match mutate::<Value>(q::DELETE_PROJECT_TEAMMATE, "deleteProjectTeammate", input).await {
            Ok(_) => {
                if removing_me && private {
                    g.projects.remove(&project_id);
                    toasts.success("", "You left the private project.");
                }
            }
            Err(e) => {
                if let Some(p) = prev {
                    g.projects.upsert(p);
                }
                let e = handle_error(e);
                toasts.error("Couldn't remove the member", e.to_string());
            }
        }
    });
}

/// "Public to <workspace>" / "Private to project members" menu.
#[component]
pub fn PrivacyMenu(#[prop(into)] project_id: Signal<String>) -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let private = move || {
        g.projects
            .with(&project_id.get(), |p| p.is_some_and(|p| p.is_private))
    };
    let read_only = move || g.is_archived(&project_id.get());
    let items = move || {
        [
            (
                false,
                format!("Public to {}", g.workspace_name()),
                "Everyone in the workspace can find and open the project.",
            ),
            (
                true,
                "Private to project members".to_owned(),
                "Only the members below can see the project and its tasks.",
            ),
        ]
    };
    view! {
        <Menu placement=Placement::BottomEnd content_style="max-width:280px">
            <MenuTrigger slot>
                <Button variant=ButtonVariant::Ghost size=ButtonSize::Xs class="pl-text--medium" disabled=Signal::derive(read_only)>
                    <Icon icon=if untrack(private) { IconName::LockAlt } else { IconName::Group } size=IconSize::Sm />
                    {move || if private() { "Private".to_owned() } else { "Public".to_owned() }}
                    <Icon icon=IconName::ChevronDown size=IconSize::Sm />
                </Button>
            </MenuTrigger>
            {move || {
                items()
                    .into_iter()
                    .map(|(value, text, sub)| {
                        view! {
                            <MenuItem
                                on_select=move || {
                                    if private() != value {
                                        set_private(g, project_id.get_untracked(), value);
                                    }
                                }
                                class="pl-permission-item"
                            >
                                <Icon icon=if value { IconName::LockAlt } else { IconName::Group } size=IconSize::Sm color="fg.muted" />
                                <span class="pl-flex-col pl-flex-1">
                                    <span class="pl-text--medium">{text}</span>
                                    <span class="pl-text pl-text--xs" style="color:var(--fg-muted)">{sub}</span>
                                </span>
                                <Show when=move || private() == value>
                                    <Icon icon=IconName::Check size=IconSize::Sm />
                                </Show>
                            </MenuItem>
                        }
                    })
                    .collect_view()
            }}
        </Menu>
    }
}

/// A member's menu in the share dialog ("Remove from project").
#[component]
pub fn MemberMenu(
    #[prop(into)] project_id: Signal<String>,
    #[prop(into)] teammate_id: String,
) -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let tid = StoredValue::new(teammate_id);
    let pt = move || {
        tid.with_value(|tid| {
            g.project_teammates(&project_id.get())
                .into_iter()
                .find(|pt| &pt.teammate_id == tid)
        })
    };
    let label = move || {
        pt().map(|p| if p.is_owner { "Owner" } else { "Member" })
            .unwrap_or("Member")
    };
    view! {
        <Menu placement=Placement::BottomEnd>
            <MenuTrigger slot>
                <Button variant=ButtonVariant::Ghost size=ButtonSize::Xs class="pl-text--medium">
                    {label}
                    <Icon icon=IconName::ChevronDown size=IconSize::Sm />
                </Button>
            </MenuTrigger>
            <MenuItem
                class="pl-menu-item--alert"
                disabled=Signal::derive(move || g.is_archived(&project_id.get()))
                on_select=move || {
                    if let Some(p) = pt() {
                        remove_member(g, project_id.get_untracked(), p.id);
                    }
                }
            >
                "Remove from project"
            </MenuItem>
        </Menu>
    }
}
