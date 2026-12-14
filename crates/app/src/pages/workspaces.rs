//! `/workspaces/:workspaceId/{overview,messages,calendar}` (+ `calendar/task/:taskId`).
//!
//! The shell loads the workspace named in the URL when the teammate belongs to it
//! (see `state::global::preferred_workspace_ids`). Navigating in the app to another
//! of their workspaces switches to it (a full load, so every store is that
//! workspace's); an unknown workspace, or one they are not a member of, shows a
//! not-found state.

use leptos::prelude::*;
use leptos_meta::Title;
use leptos_router::{
    components::Outlet,
    hooks::{use_location, use_params_map},
};

use crate::{
    components::{layout::MainHeader, ui::Spinner},
    features::{
        collab::{WorkspaceCalendar, WorkspaceMessages},
        workspace::{WORKSPACE_TABS, WorkspaceHeader, WorkspaceOverview},
    },
    state::global::{GlobalState, switch_workspace},
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Shown {
    Current,
    /// A workspace of the teammate other than the loaded one: switching.
    Other,
    Missing,
}

#[component]
pub fn WorkspacePage() -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let params = use_params_map();
    let workspace_id =
        Memo::new(move |_| params.with(|p| p.get("workspaceId")).unwrap_or_default());
    let shown = Memo::new(move |_| {
        let id = workspace_id.get();
        if g.workspace_id().as_deref() == Some(id.as_str()) {
            Shown::Current
        } else if g.workspaces.with(|ws| ws.iter().any(|w| w.id == id)) {
            Shown::Other
        } else {
            Shown::Missing
        }
    });
    Effect::new(move |_| {
        if shown.get() == Shown::Other {
            let id = workspace_id.get_untracked();
            switch_workspace(&id, &format!("/workspaces/{id}/overview"));
        }
    });
    #[cfg(feature = "ssr")]
    if shown.get_untracked() == Shown::Missing
        && let Some(resp) = use_context::<leptos_axum::ResponseOptions>()
    {
        resp.set_status(axum::http::StatusCode::NOT_FOUND);
    }
    let location = use_location();
    let tab = Memo::new(move |_| {
        super::active_tab(&location.pathname.get(), &WORKSPACE_TABS, "overview")
    });
    let title = move || match shown.get() {
        Shown::Missing => "Workspace not found | Planio".to_owned(),
        _ => {
            let label = match tab.get().as_str() {
                "messages" => "Messages",
                "calendar" => "Calendar",
                _ => "Overview",
            };
            format!("{label} - {} | Planio", g.workspace_name())
        }
    };
    view! {
        <Title text=title />
        <div class="pl-page pl-page--fill" data-testid="Workspaces">
            {move || match shown.get() {
                Shown::Current => {
                    view! {
                        <MainHeader>
                            <WorkspaceHeader />
                        </MainHeader>
                        <div class="pl-ws-scroll">
                            {move || match tab.get().as_str() {
                                "messages" => view! { <WorkspaceMessages /> }.into_any(),
                                "calendar" => view! { <WorkspaceCalendar /> }.into_any(),
                                _ => view! { <WorkspaceOverview /> }.into_any(),
                            }}
                        </div>
                    }
                        .into_any()
                }
                Shown::Other => {
                    view! {
                        <div class="pl-page__body">
                            <div class="pl-placeholder">
                                <Spinner />
                            </div>
                        </div>
                    }
                        .into_any()
                }
                Shown::Missing => {
                    view! {
                        <div class="pl-page__body">
                            <div class="pl-placeholder" data-testid="WorkspaceNotFound">
                                <p class="pl-text pl-text--md pl-text--medium">"Workspace not found"</p>
                                <p class="pl-text pl-text--sm">
                                    "It doesn't exist, or you are not a member of it."
                                </p>
                                <a class="pl-text-link" href="/">"Go to Home"</a>
                            </div>
                        </div>
                    }
                        .into_any()
                }
            }}
            <Outlet />
        </div>
    }
}
