#![recursion_limit = "256"]
//! Planio's Leptos application.
//!
//! - `components/ui`: design-system primitives (`style/main.css` holds the tokens/styles).
//! - `components/layout`: the app shell (sidebar, main header, modals, auth-guarded layout).
//! - `pages`: one component per route; app pages render inside `AppLayout`.
//! - `state`: global entity stores + optimistic updates; `realtime`: GraphQL subscriptions;
//!   `api`: GraphQL/REST client; `auth`: session + login/logout; `graphql`: documents.

pub mod api;
pub mod auth;
pub mod components;
pub mod features;
pub mod graphql;
pub mod nav;
pub mod pages;
pub mod realtime;
pub mod state;

use leptos::prelude::*;
use leptos_meta::{Link, MetaTags, Stylesheet, Title, provide_meta_context};
use leptos_router::{
    components::{ParentRoute, Route, Router, Routes},
    path,
};

use crate::{
    components::{
        layout::AppLayout,
        ui::{Toaster, provide_toasts},
    },
    features::collab,
    pages::*,
};

pub fn shell(options: LeptosOptions) -> impl IntoView {
    // Theme, accent, density, motion and font size from the preferences cookie,
    // so the first paint matches (see `features::settings::state`).
    let prefs = features::settings::request_html_attrs();
    view! {
        <!DOCTYPE html>
        <html
            lang="en"
            data-theme=prefs.theme
            data-accent=prefs.accent
            data-density=prefs.density
            data-motion=prefs.motion
            style=prefs.style
        >
            <head>
                <meta charset="utf-8" />
                <meta name="viewport" content="width=device-width, initial-scale=1" />
                <meta name="robots" content="noindex" />
                <link rel="preconnect" href="https://fonts.googleapis.com" />
                <link rel="preconnect" href="https://fonts.gstatic.com" crossorigin="" />
                <link
                    rel="stylesheet"
                    href="https://fonts.googleapis.com/css2?family=Roboto:wght@400;500;700&family=Poppins:wght@700&display=swap"
                />
                <AutoReload options=options.clone() />
                <HydrationScripts options />
                <MetaTags />
            </head>
            <body>
                <App />
            </body>
        </html>
    }
}

#[component]
pub fn App() -> impl IntoView {
    provide_meta_context();
    provide_toasts();
    realtime::provide_realtime();
    auth::provide_session();
    features::settings::provide_preferences();

    view! {
        <Stylesheet id="planio" href="/pkg/planio.css" />
        <Link rel="icon" href="/favicon.svg" type_="image/svg+xml" />
        <Title text="Planio" />
        <Router>
            <Routes fallback=|| view! { <NotFound /> }>
                <Route path=path!("/login") view=LoginPage />
                <Route path=path!("/signup") view=SignupPage />
                <Route path=path!("/login/2fa") view=features::security::TwoFactorLoginPage />
                <Route path=path!("/print/projects/:projectId") view=features::planning::ProjectPrintPage />
                <Route path=path!("/print/tasks/:taskId") view=features::planning::TaskPrintPage />
                <Route path=path!("/print/my_tasks") view=features::planning::MyTasksPrintPage />
                <Route path=path!("/invite/:token") view=collab::InvitePage />
                <Route path=path!("/oauth/authorize") view=features::access::OAuthConsentPage />
                // Intake forms (features/integrations): public, no sign-in.
                <Route path=path!("/forms/:formId") view=features::integrations::PublicFormPage />
                <Route path=path!("/forms/:formId/thanks") view=features::integrations::FormThanksPage />
                <ParentRoute path=path!("") view=AppLayout>
                    <ParentRoute path=path!("/my_tasks") view=MyTasksPage>
                        <Route path=path!("") view=TabRoute />
                        <Route path=path!("/list") view=TabRoute />
                        <Route path=path!("/board") view=TabRoute />
                        <Route path=path!("/calendar") view=TabRoute />
                        <Route path=path!("/files") view=TabRoute />
                        <Route path=path!("/task/:taskId") view=TaskDetail />
                        <Route path=path!("/task/:taskId/feed/:feedId") view=TaskDetail />
                    </ParentRoute>
                    <ParentRoute path=path!("/projects/:projectId") view=ProjectPage>
                        <Route path=path!("") view=TabRoute />
                        <Route path=path!("/overview") view=TabRoute />
                        <Route path=path!("/list") view=TabRoute />
                        <Route path=path!("/board") view=TabRoute />
                        <Route path=path!("/timeline") view=TabRoute />
                        <Route path=path!("/calendar") view=TabRoute />
                        <Route path=path!("/dashboard") view=TabRoute />
                        <Route path=path!("/files") view=TabRoute />
                        <Route path=path!("/docs") view=TabRoute />
                        <Route path=path!("/forms") view=TabRoute />
                        <Route path=path!("/task/:taskId") view=TaskDetail />
                        <Route path=path!("/task/:taskId/feed/:feedId") view=TaskDetail />
                    </ParentRoute>
                    <Route path=path!("/archived_projects") view=features::planning::ArchivedProjectsPage />
                    <ParentRoute path=path!("/workspaces/:workspaceId") view=WorkspacePage>
                        <Route path=path!("") view=TabRoute />
                        <Route path=path!("/overview") view=TabRoute />
                        <Route path=path!("/messages") view=TabRoute />
                        <Route path=path!("/calendar") view=TabRoute />
                        <Route path=path!("/calendar/task/:taskId") view=TaskDetail />
                    </ParentRoute>
                    // Collab (features/collab): portfolios, goals, search, admin.
                    <Route path=path!("/portfolios") view=collab::PortfoliosPage />
                    <Route path=path!("/portfolios/:portfolioId") view=collab::PortfolioPage />
                    <Route path=path!("/goals") view=collab::GoalsPage />
                    <Route path=path!("/goals/:goalId") view=collab::GoalPage />
                    <ParentRoute path=path!("/search") view=collab::SearchPage>
                        <Route path=path!("") view=TabRoute />
                        <Route path=path!("/task/:taskId") view=TaskDetail />
                    </ParentRoute>
                    <Route path=path!("/admin") view=collab::AdminConsolePage />
                    <ParentRoute path=path!("/workload") view=features::automation::WorkloadPage>
                        <Route path=path!("") view=TabRoute />
                        <Route path=path!("/task/:taskId") view=TaskDetail />
                    </ParentRoute>
                    // Integrations: imports and workspace docs.
                    <Route path=path!("/import") view=features::integrations::ImportPage />
                    <Route path=path!("/docs") view=features::integrations::WorkspaceDocsPage />
                    <ParentRoute path=path!("/inbox") view=InboxPage>
                        <Route path=path!("") view=TabRoute />
                        <Route path=path!("/task/:taskId") view=TaskDetail />
                    </ParentRoute>
                    <Route path=path!("/settings") view=SettingsPage />
                    <Route path=path!("/settings/:tab") view=SettingsPage />
                    <Route path=path!("/design-system") view=DesignSystemPage />
                    <ParentRoute path=path!("") view=HomePage>
                        <Route path=path!("") view=TabRoute />
                        <Route path=path!("/task/:taskId") view=TaskDetail />
                    </ParentRoute>
                </ParentRoute>
            </Routes>
        </Router>
        <Toaster />
    }
}
