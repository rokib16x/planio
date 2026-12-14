//! Route components. App pages render inside the shell (`AppLayout`); each one is a
//! placeholder with its header (title + tabs) that the feature areas fill in. Tab
//! sub-routes (`/my_tasks/list`, `/projects/:id/board`, …) render [`TabRoute`]
//! (nothing) — the page reads the active tab from the URL. Task routes
//! (`…/task/:taskId`, `…/task/:taskId/feed/:feedId`) render [`TaskDetail`] over the page.

pub mod auth;
pub mod design_system;
pub mod home;
pub mod inbox;
pub mod my_tasks;
pub mod projects;
pub mod settings;
pub mod task_detail;
pub mod workspaces;

pub use auth::{LoginPage, SignupPage};
pub use design_system::DesignSystemPage;
pub use home::HomePage;
pub use inbox::InboxPage;
pub use my_tasks::MyTasksPage;
pub use projects::ProjectPage;
pub use settings::SettingsPage;
pub use task_detail::TaskDetail;
pub use workspaces::WorkspacePage;

use leptos::prelude::*;

use crate::components::ui::{Icon, IconName, IconSize, Text, TextSize};

/// Child view of tab routes (the parent page renders the tab).
#[component]
pub fn TabRoute() -> impl IntoView {}

/// Dashed placeholder for content another agent will build.
#[component]
pub fn Placeholder(
    #[prop(into)] title: String,
    #[prop(into, optional)] detail: String,
) -> impl IntoView {
    view! {
        <div class="pl-placeholder" data-testid="Placeholder">
            <Icon icon=IconName::Customize size=IconSize::Xl2 color="fg.subtle" />
            <Text size=TextSize::Md weight="medium" color="fg">
                {title}
            </Text>
            <Text size=TextSize::Sm color="fg.muted">
                {detail}
            </Text>
        </div>
    }
}

/// The last path segment that is one of `tabs`, else `default`.
pub fn active_tab(path: &str, tabs: &[&str], default: &str) -> String {
    path.split('/')
        .filter(|s| !s.is_empty())
        .rev()
        .find(|s| tabs.contains(s))
        .unwrap_or(default)
        .to_owned()
}

#[component]
pub fn NotFound() -> impl IntoView {
    #[cfg(feature = "ssr")]
    if let Some(resp) = use_context::<leptos_axum::ResponseOptions>() {
        resp.set_status(axum::http::StatusCode::NOT_FOUND);
    }
    view! {
        <div class="pl-auth">
            <div class="pl-auth__brand">
                <crate::components::ui::Logo />
            </div>
            <div class="pl-auth__card" style="text-align:center">
                <h1 class="pl-auth__title">"Page not found"</h1>
                <p class="pl-auth__subtitle" style="margin-top:0">
                    "The page you are looking for doesn't exist."
                </p>
                <p class="pl-auth__footer">
                    <a href="/my_tasks/list">"Go to My Tasks"</a>
                </p>
            </div>
        </div>
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn tabs() {
        let t = ["list", "board", "calendar", "files"];
        assert_eq!(super::active_tab("/my_tasks/board", &t, "list"), "board");
        assert_eq!(super::active_tab("/my_tasks/task/0BA1", &t, "list"), "list");
        assert_eq!(
            super::active_tab("/projects/1/calendar", &t, "list"),
            "calendar"
        );
    }
}
