//! `/projects/:projectId/{overview,list,board,timeline,calendar,dashboard,files,docs,forms}` (+ task routes):
//! the project header and its tabs.

use leptos::prelude::*;
use leptos_meta::Title;
use leptos_router::{components::Outlet, hooks::use_navigate, hooks::use_params_map};

use super::my_tasks::use_tab;
use crate::{
    components::layout::MainHeader,
    features::{
        planning::{ProjectDashboard, ProjectTimeline},
        project::{ProjectHeader, ProjectOverview},
        task_views::{TaskBoardView, TaskCalendarView, TaskFilesView, TaskListView, TaskScope},
    },
    state::global::GlobalState,
};

const TABS: [&str; 9] = [
    "overview",
    "list",
    "board",
    "timeline",
    "calendar",
    "dashboard",
    "files",
    "docs",
    "forms",
];

#[component]
pub fn ProjectPage() -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let params = use_params_map();
    let project_id = Memo::new(move |_| params.with(|p| p.get("projectId")).unwrap_or_default());
    let tab = use_tab("/projects/", &TABS, "list");
    let navigate = use_navigate();
    let name = Signal::derive(move || {
        let id = project_id.get();
        g.projects
            .with(&id, |p| p.map(|p| p.name.clone()))
            .unwrap_or_else(|| "Project".into())
    });
    let exists = move || g.projects.contains(&project_id.get());
    let scope = Signal::derive(move || TaskScope::Project(project_id.get()));
    // "Save layout as default": `/projects/:id` opens on the saved tab.
    {
        let navigate = navigate.clone();
        let location = leptos_router::hooks::use_location();
        Effect::new(move |_| {
            let id = project_id.get();
            let path = location.pathname.get();
            if path.trim_end_matches('/') != format!("/projects/{id}") {
                return;
            }
            if let Some(view) = g
                .projects
                .with(&id, |p| p.and_then(|p| p.default_view.clone()))
                .filter(|v| TABS.contains(&v.as_str()))
            {
                navigate(
                    &format!("/projects/{id}/{view}"),
                    leptos_router::NavigateOptions {
                        replace: true,
                        ..Default::default()
                    },
                );
            }
        });
    }
    let on_tab = Callback::new(move |t: String| {
        navigate(
            &format!("/projects/{}/{t}", project_id.get_untracked()),
            Default::default(),
        )
    });
    let title = move || {
        let t = tab.get();
        let mut c = t.chars();
        let label = c
            .next()
            .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
            .unwrap_or_default();
        format!("{label} - {} | Planio", name.get())
    };

    view! {
        <Title text=title />
        <div class="pl-page pl-page--fill" data-testid="Projects">
            <Show
                when=exists
                fallback=|| {
                    view! {
                        <div class="pl-page__body">
                            <div class="pl-placeholder">
                                <p class="pl-text pl-text--md pl-text--medium">"Project not found"</p>
                                <p class="pl-text pl-text--sm">"It may have been deleted, or you are not a member of it."</p>
                                <a class="pl-text-link" href="/">"Go to Home"</a>
                            </div>
                        </div>
                    }
                }
            >
                <MainHeader>
                    <ProjectHeader
                        project_id=project_id
                        tab=tab
                        on_tab=on_tab
                    />
                </MainHeader>
                <div class="pl-project-body">
                    {move || match tab.get().as_str() {
                        "overview" => view! { <ProjectOverview project_id=project_id /> }.into_any(),
                        "board" => view! { <TaskBoardView scope=scope /> }.into_any(),
                        "timeline" => view! { <ProjectTimeline project_id=project_id /> }.into_any(),
                        "dashboard" => view! { <ProjectDashboard project_id=project_id /> }.into_any(),
                        "calendar" => view! { <TaskCalendarView scope=scope /> }.into_any(),
                        "files" => view! { <TaskFilesView scope=scope /> }.into_any(),
                        "docs" => view! { <crate::features::integrations::ProjectDocsTab project_id=project_id /> }.into_any(),
                        "forms" => view! { <crate::features::integrations::ProjectFormsTab project_id=project_id /> }.into_any(),
                        _ => view! { <TaskListView scope=scope /> }.into_any(),
                    }}
                </div>
            </Show>
            <Outlet />
        </div>
    }
}
