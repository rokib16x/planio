//! Live updates of the planning views.

use leptos::prelude::*;
use serde::Deserialize;
use serde_json::json;

use super::graphql as q;
use crate::{
    api::gql,
    realtime::{request_id, use_subscription},
    state::global::{GlobalState, Project},
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Changed {
    #[allow(dead_code)]
    project_changed: serde_json::Value,
}

/// Call `on_change` (debounced, 300 ms) whenever anyone else changes something
/// in the project: its tasks, sections, members, status updates, key
/// resources or dependencies (`projectChanged`).
pub fn use_project_changed(
    project_id: Signal<String>,
    on_change: impl Fn() + Send + Sync + 'static,
) {
    let on_change = std::sync::Arc::new(on_change);
    let pending = StoredValue::new(false);
    use_subscription::<Changed, _, _>(
        q::PROJECT_CHANGED,
        move || {
            let id = project_id.get();
            (!id.is_empty()).then(|| json!({ "projectId": id, "requestId": request_id() }))
        },
        move |_| {
            if pending.get_value() {
                return;
            }
            pending.set_value(true);
            let f = on_change.clone();
            #[cfg(feature = "hydrate")]
            gloo_timers::callback::Timeout::new(300, move || {
                pending.try_set_value(false);
                f();
            })
            .forget();
            #[cfg(not(feature = "hydrate"))]
            {
                pending.set_value(false);
                f();
            }
        },
    );
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AccessChanged {
    project_access_changed: AccessChange,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AccessChange {
    target_project_id: String,
}

#[derive(Deserialize)]
struct ProjectData {
    project: Option<Project>,
}

/// Re-read a project after its visibility changed elsewhere (trash, privacy,
/// archive, members): upsert it, or drop it from the stores when it is hidden
/// from this teammate now.
pub async fn refresh_project(g: GlobalState, project_id: String) {
    let doc = q::PROJECT_FULL;
    match gql::<ProjectData>(doc, json!({ "id": project_id })).await {
        Ok(ProjectData { project: Some(p) }) => g.projects.upsert(p),
        Ok(ProjectData { project: None }) => {
            g.projects.remove(&project_id);
            g.favorite_project_ids
                .update(|ids| ids.retain(|i| *i != project_id));
        }
        Err(e) => leptos::logging::warn!("refresh project {project_id}: {e}"),
    }
}

/// Shell-level subscription: keeps the sidebar right when projects are
/// trashed, restored, archived or made private by someone else.
#[component]
pub fn ProjectAccessSubscription() -> impl IntoView {
    let g = expect_context::<GlobalState>();
    use_subscription::<AccessChanged, _, _>(
        q::PROJECT_ACCESS_CHANGED,
        move || {
            g.workspace_id()
                .map(|id| json!({ "workspaceId": id, "requestId": request_id() }))
        },
        move |d| {
            let id = d.project_access_changed.target_project_id;
            leptos::task::spawn_local(refresh_project(g, id));
        },
    );
}
