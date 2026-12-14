//! Workspace collaboration and administration (API: `planio_api::domains::collab`):
//!
//! - [`admin`]: [`WorkspaceAdminSettings`] (contract: rendered by the settings
//!   page's "Workspace" tab; keep its signature), the Admin Console page, and
//!   the invite / create / leave workspace dialogs;
//! - [`invite`]: the public `/invite/:token` page;
//! - [`portfolios`], [`goals`]: their list and detail pages;
//! - [`portfolio_picker`]: the project menu's "Add to Portfolio" dialog;
//! - [`search`]: the advanced search page and the sidebar's saved searches;
//! - [`messages`], [`calendar`]: the workspace page's Messages and Calendar tabs;
//! - [`help`]: the sidebar's help menu.
//!
//! [`provide_collab`] (called by the shell's `provide_modals`) provides
//! [`CollabState`] and [`CollabModals`]; [`CollabModalsView`] renders the
//! dialogs and the live membership updates.

pub mod admin;
pub mod calendar;
pub mod common;
pub mod goals;
pub mod graphql;
pub mod help;
pub mod invite;
pub mod messages;
pub mod model;
pub mod portfolio_picker;
pub mod portfolios;
pub mod quick;
pub mod search;
pub mod templates;

pub use admin::{AdminConsolePage, InviteDialog, WorkspaceAdminSettings};
pub use calendar::WorkspaceCalendar;
pub use goals::{GoalPage, GoalsPage};
pub use help::HelpMenu;
pub use invite::InvitePage;
pub use messages::WorkspaceMessages;
pub use portfolios::{PortfolioPage, PortfoliosPage};
pub use search::{SavedSearchesNav, SearchPage};

use leptos::{prelude::*, task::spawn_local};
use serde::Deserialize;
use serde_json::json;

use crate::{
    components::ui::use_toasts,
    realtime::{request_id, use_subscription},
    state::global::{GlobalState, switch_workspace},
};
use model::MembershipEvent;

/// The viewer's role in the current workspace and a membership revision
/// (bumped on member / invite changes so admin views reload).
#[derive(Clone, Copy)]
pub struct CollabState {
    /// `OWNER` | `ADMIN` | `MEMBER` | `GUEST`; empty until loaded.
    pub role: RwSignal<String>,
    pub members_rev: RwSignal<u64>,
    /// The viewer's saved searches in the workspace (loaded by the sidebar).
    pub saved: RwSignal<Vec<model::SavedSearch>>,
}

/// Dialogs opened from the account menu and elsewhere.
#[derive(Clone, Copy)]
pub struct CollabModals {
    pub create_workspace: RwSignal<bool>,
    pub leave: RwSignal<bool>,
    /// The header's "+ → Task".
    pub quick_task: RwSignal<bool>,
    /// The sidebar's "Create project → Use a template / Import spreadsheet".
    pub template: RwSignal<bool>,
    pub import: RwSignal<bool>,
    /// The project menu's "Add to Portfolio" (the project id).
    pub add_to_portfolio: RwSignal<Option<String>>,
}

/// Provide [`CollabState`] and [`CollabModals`] (once, with the shell's modals).
pub fn provide_collab() {
    provide_context(CollabState {
        role: RwSignal::new(String::new()),
        members_rev: RwSignal::new(0),
        saved: RwSignal::new(Vec::new()),
    });
    provide_context(CollabModals {
        create_workspace: RwSignal::new(false),
        leave: RwSignal::new(false),
        quick_task: RwSignal::new(false),
        template: RwSignal::new(false),
        import: RwSignal::new(false),
        add_to_portfolio: RwSignal::new(None),
    });
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MembersChanged {
    workspace_members_changed: MembershipEvent,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MyMembershipChanged {
    my_membership_changed: MembershipEvent,
}

fn load_role(cs: CollabState, workspace_id: String) {
    spawn_local(async move {
        if let Ok(r) = common::fetch::<String>(
            graphql::MY_WORKSPACE_ROLE,
            "myWorkspaceRole",
            json!({ "workspaceId": workspace_id }),
        )
        .await
        {
            cs.role.set(r);
        }
    });
}

/// The collab dialogs plus live membership updates (rendered once by the shell).
#[component]
pub fn CollabModalsView() -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let cs = expect_context::<CollabState>();
    let cm = expect_context::<CollabModals>();
    let toasts = use_toasts();
    Effect::new(move |_| {
        if let Some(ws) = g.workspace_id() {
            load_role(cs, ws);
        }
    });
    use_subscription::<MembersChanged, _, _>(
        graphql::MEMBERS_CHANGED,
        move || {
            g.workspace_id()
                .map(|id| json!({ "workspaceId": id, "requestId": request_id() }))
        },
        move |d| {
            let ev = d.workspace_members_changed;
            match ev.kind.as_str() {
                "JOINED" => {
                    if let Some(m) = ev.member {
                        let now = chrono::Utc::now();
                        g.teammates.upsert(planio_core::models::Teammate {
                            id: m.teammate_id,
                            name: m.name,
                            image: m.image,
                            email: m.email,
                            created_at: now,
                            updated_at: now,
                        });
                    }
                }
                "REMOVED" | "LEFT" => g.teammates.remove(&ev.teammate_id),
                _ => {}
            }
            cs.members_rev.update(|n| *n += 1);
        },
    );
    use_subscription::<MyMembershipChanged, _, _>(
        graphql::MY_MEMBERSHIP_CHANGED,
        move || g.me_id().map(|_| json!({ "requestId": request_id() })),
        move |d| {
            let ev = d.my_membership_changed;
            let current = untrack(|| g.workspace_id()).unwrap_or_default();
            match ev.kind.as_str() {
                "ROLE_CHANGED" if ev.workspace_id == current => load_role(cs, current),
                "REMOVED" | "LEFT" | "WORKSPACE_DELETED" if ev.workspace_id == current => {
                    toasts.info(
                        "You no longer have access to this workspace",
                        if ev.kind == "WORKSPACE_DELETED" {
                            "It was deleted by an owner."
                        } else {
                            "You were removed from it."
                        },
                    );
                    let next = g
                        .workspaces
                        .get_untracked()
                        .into_iter()
                        .find(|w| w.id != current)
                        .map(|w| w.id)
                        .unwrap_or_default();
                    set_timeout(
                        move || switch_workspace(&next, "/"),
                        std::time::Duration::from_millis(1500),
                    );
                }
                "JOINED" | "WORKSPACE_RESTORED" | "REMOVED" | "LEFT" | "WORKSPACE_DELETED" => {
                    // Another workspace: refresh the switcher on the next load.
                    g.workspaces.update(|w| {
                        if ev.kind != "JOINED" && ev.kind != "WORKSPACE_RESTORED" {
                            w.retain(|x| x.id != ev.workspace_id);
                        }
                    });
                }
                _ => {}
            }
        },
    );
    let modals = crate::components::layout::use_modals();
    view! {
        <InviteDialog open=modals.invite />
        <admin::CreateWorkspaceDialog open=cm.create_workspace />
        <admin::LeaveWorkspaceDialog open=cm.leave />
        <quick::QuickTaskDialog open=cm.quick_task />
        <templates::TemplateDialog open=cm.template />
        <templates::ImportDialog open=cm.import />
        <portfolio_picker::AddToPortfolioDialog project=cm.add_to_portfolio />
    }
}
