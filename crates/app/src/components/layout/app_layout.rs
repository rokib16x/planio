//! The authenticated layout route: requires a session, loads the global data (showing the
//! page loader meanwhile), starts the live subscriptions and
//! renders sidebar + `<main>` with the matched page.

use leptos::prelude::*;
use leptos_router::components::{Outlet, Redirect};
use planio_core::models::LandingPage;
use serde::Deserialize;
use serde_json::json;

use super::{Modals, Navigation, provide_modals, provide_nav};
use crate::{
    api::redirect_to_login,
    auth::{RequireAuth, use_session},
    components::ui::PageLoader,
    features::me::{apply_me, graphql as me_gql},
    features::settings,
    graphql,
    realtime::{request_id, use_subscription},
    state::global::{
        GlobalState, Project, load_shell_data, preferred_workspace_ids, remember_workspace,
    },
};

#[component]
pub fn AppLayout() -> impl IntoView {
    // Landing page preference: a fresh load of `/` goes to the chosen page (a
    // real redirect during SSR; the cookie mirror is read synchronously).
    let landing = {
        let path = leptos_router::hooks::use_location()
            .pathname
            .get_untracked();
        let page = settings::use_prefs()
            .prefs
            .with_untracked(|p| p.landing_page);
        match (path.as_str(), page) {
            ("/", LandingPage::MyTasks) => Some("/my_tasks"),
            ("/", LandingPage::Inbox) => Some("/inbox"),
            _ => None,
        }
    };
    if let Some(to) = landing {
        return view! { <Redirect path=to /> }.into_any();
    }
    view! {
        <RequireAuth>
            <Shell />
        </RequireAuth>
    }
    .into_any()
}

#[component]
fn Shell() -> impl IntoView {
    let session = use_session();
    let global = GlobalState::new();
    provide_context(global);
    // Shared task data for every page under the shell (see `state::entities`).
    provide_context(crate::state::entities::EntityState::new());
    // Unread count (Inbox badge) and live Inbox events (`features::notify`).
    provide_context(crate::features::notify::NotifyState::new());
    let nav = provide_nav();
    provide_modals();
    crate::features::planning::project_actions::provide_planning_ui();
    // Media: workspace icons, covers, link attachments and the upload tray.
    crate::features::media::provide_media();
    crate::features::media::uploads::provide_uploads();
    // Custom fields, values and saved views (kept live by `FieldsSync`).
    crate::features::fields::provide_fields();
    crate::components::ui::dates::provide_timezone();
    // The command palette (Ctrl/⌘+K, header button).
    crate::features::integrations::provide_palette();
    // Repeating tasks, time tracking, rules (features::automation; registers
    // palette actions).
    crate::features::automation::provide_automation();

    let viewer = session.viewer_id.get_untracked();
    // The workspace in the URL, else the one picked in the account menu (cookie).
    let preferred = preferred_workspace_ids(
        &leptos_router::hooks::use_location()
            .pathname
            .get_untracked(),
    );
    let shell = Resource::new(
        || (),
        move |_| load_shell_data(viewer.clone(), preferred.clone()),
    );
    let prefs = settings::use_prefs();
    let prefs_data = Resource::new(|| (), |_| settings::load_preferences());
    // "Collapse the sidebar by default": applied on load and when changed (the
    // first value is the cookie's, the same during SSR and hydration).
    nav.expanded
        .set(!prefs.prefs.with_untracked(|p| p.sidebar_collapsed));
    let collapsed = Memo::new(move |_| prefs.prefs.with(|p| p.sidebar_collapsed));
    // On a phone-sized screen the sidebar starts as its icon rail, so the page
    // keeps most of the width (the menu button still opens it).
    let narrow = || {
        #[cfg(feature = "hydrate")]
        {
            web_sys::window()
                .and_then(|w| w.inner_width().ok())
                .and_then(|v| v.as_f64())
                .is_some_and(|w| w < 768.0)
        }
        #[cfg(not(feature = "hydrate"))]
        {
            false
        }
    };
    Effect::new(move |_| nav.expanded.set(!collapsed.get() && !narrow()));
    // Keep showing this workspace on the next page load.
    Effect::new(move |_| {
        if let Some(id) = global.workspace_id() {
            remember_workspace(&id);
        }
    });

    view! {
        <Suspense fallback=|| view! { <PageLoader /> }>
            {move || Suspend::new(async move {
                let data = shell.await;
                for e in &data.errors {
                    leptos::logging::warn!("shell query failed: {e}");
                }
                if data.unauthenticated {
                    redirect_to_login();
                }
                global.seed(data);
                if let Some(p) = prefs_data.await {
                    prefs.set_from_server(p);
                }
                view! {
                    <div class="pl-layout">
                        <Navigation />
                        <div class="pl-layout__main-col">
                            <main class="pl-layout__main">
                                <Outlet />
                            </main>
                        </div>
                    </div>
                    <Modals />
                    <Subscriptions />
                    <crate::features::media::MediaSync />
                    <crate::features::fields::FieldsSync />
                    <crate::features::media::uploads::UploadTrayView />
                    <settings::PreferencesSync />
                    <settings::shortcuts::GlobalShortcuts />
                    <crate::features::integrations::CommandPalette />
                    <crate::features::notify::NotifySync />
                    <crate::features::onboarding::OnboardingDialog />
                }
            })}
        </Suspense>
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProjectUpdated {
    project_updated: Project,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WorkspaceUpdated {
    workspace_updated: planio_core::models::Workspace,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FavoriteProjectIdsUpdated {
    favorite_project_ids_updated: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FavoriteWorkspaceIdsUpdated {
    favorite_workspace_ids_updated: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MeUpdated {
    me_updated: planio_core::models::Teammate,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TeammateUpdated {
    teammate_updated: planio_core::models::Teammate,
}

/// Live profile changes of one workspace member (`teammateUpdated(id:)`).
#[component]
fn TeammateSubscription(teammate_id: String) -> impl IntoView {
    let g = expect_context::<GlobalState>();
    use_subscription::<TeammateUpdated, _, _>(
        me_gql::TEAMMATE_UPDATED,
        move || Some(json!({ "id": teammate_id, "requestId": request_id() })),
        move |d| {
            let t = d.teammate_updated;
            if untrack(|| g.me_id()).as_deref() == Some(t.id.as_str()) {
                apply_me(g, t);
            } else {
                g.teammates.upsert(t);
            }
        },
    );
}

/// Shell-level live updates. Feature areas
/// register theirs next to their stores with `use_subscription`.
#[component]
fn Subscriptions() -> impl IntoView {
    let g = expect_context::<GlobalState>();
    use_subscription::<WorkspaceUpdated, _, _>(
        graphql::WORKSPACE_UPDATED,
        move || {
            g.workspace_id()
                .map(|id| json!({ "id": id, "requestId": request_id() }))
        },
        move |d| {
            let w = d.workspace_updated;
            g.workspaces.update(|ws| {
                if let Some(x) = ws.iter_mut().find(|x| x.id == w.id) {
                    *x = w.clone();
                }
            });
            g.workspace.set(Some(w));
        },
    );
    use_subscription::<ProjectUpdated, _, _>(
        graphql::PROJECT_UPDATED,
        move || {
            g.workspace_id()
                .map(|id| json!({ "workspaceId": id, "requestId": request_id() }))
        },
        move |d| g.projects.upsert(d.project_updated),
    );
    use_subscription::<FavoriteProjectIdsUpdated, _, _>(
        graphql::FAVORITE_PROJECT_IDS_UPDATED,
        move || {
            g.me_id()
                .map(|id| json!({ "teammateId": id, "requestId": request_id() }))
        },
        move |d| g.favorite_project_ids.set(d.favorite_project_ids_updated),
    );
    use_subscription::<FavoriteWorkspaceIdsUpdated, _, _>(
        me_gql::FAVORITE_WORKSPACE_IDS_UPDATED,
        move || {
            g.me_id()
                .map(|id| json!({ "teammateId": id, "requestId": request_id() }))
        },
        move |d| {
            g.favorite_workspace_ids
                .set(d.favorite_workspace_ids_updated)
        },
    );
    use_subscription::<MeUpdated, _, _>(
        me_gql::ME_UPDATED,
        move || g.me_id().map(|id| json!({ "id": id })),
        move |d| apply_me(g, d.me_updated),
    );
    view! {
        <For each=move || g.teammates.ids() key=|id| id.clone() let:id>
            <TeammateSubscription teammate_id=id />
        </For>
        <crate::features::planning::live::ProjectAccessSubscription />
        <crate::features::planning::project_actions::PlanningDialogs />
    }
}
