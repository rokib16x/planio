//! App-wide modals (`components/layout/modals`). Open them from anywhere, e.g.
//! `use_modals().invite.set(true)` or `use_modals().project_detail.set(Some(id))`.

use leptos::prelude::*;

use crate::features::{
    collab::CollabModalsView,
    project::{CreateProjectModal, ProjectDetailModal, ShareProjectModal, ShareTab},
};

#[derive(Clone, Copy)]
pub struct ModalsState {
    /// The invite dialog.
    pub invite: RwSignal<bool>,
    /// "New project".
    pub create_project: RwSignal<bool>,
    /// Project details dialog for this project id.
    pub project_detail: RwSignal<Option<String>>,
    /// Share dialog for this project id, on this tab.
    pub share_project: RwSignal<Option<(String, ShareTab)>>,
}

pub fn provide_modals() -> ModalsState {
    let m = ModalsState {
        invite: RwSignal::new(false),
        create_project: RwSignal::new(false),
        project_detail: RwSignal::new(None),
        share_project: RwSignal::new(None),
    };
    provide_context(m);
    crate::features::collab::provide_collab();
    m
}

pub fn use_modals() -> ModalsState {
    expect_context::<ModalsState>()
}

#[component]
pub fn Modals() -> impl IntoView {
    view! {
        // The invite dialog and the account menu's workspace dialogs.
        <CollabModalsView />
        <CreateProjectModal />
        <ProjectDetailModal />
        <ShareProjectModal />
    }
}
