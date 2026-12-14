//! Project mutations (project fields, members, copy link), all optimistic with
//! rollback + toast on error.

#[cfg(feature = "hydrate")]
use leptos::prelude::*;
use serde::Deserialize;
use serde_json::{Map, Value, json};

use super::graphql;
use crate::{
    api::{ApiError, gql},
    components::ui::use_toasts,
    realtime::request_id,
    state::global::{GlobalState, Project},
};

/// Fields to change on a project (`None` = unchanged).
#[derive(Clone, Debug, Default)]
pub struct ProjectPatch {
    pub name: Option<String>,
    pub description: Option<Value>,
    pub description_title: Option<String>,
    /// `Some(None)` clears the due date.
    pub due_date: Option<Option<String>>,
    pub project_base_color_id: Option<String>,
    pub project_icon_id: Option<String>,
}

impl ProjectPatch {
    fn apply(&self, p: &mut Project, light_color_id: Option<&String>) {
        if let Some(v) = &self.name {
            p.name = v.clone();
        }
        if let Some(v) = &self.description {
            p.description = v.clone();
        }
        if let Some(v) = &self.description_title {
            p.description_title = v.clone();
        }
        if let Some(v) = &self.due_date {
            p.due_date = v.clone();
        }
        if let Some(v) = &self.project_base_color_id {
            p.project_base_color_id = v.clone();
            if let Some(l) = light_color_id {
                p.project_light_color_id = l.clone();
            }
        }
        if let Some(v) = &self.project_icon_id {
            p.project_icon_id = v.clone();
        }
    }
}

/// `setProject`: update the store now, send `updateProject`, roll back on error.
pub fn update_project(g: GlobalState, project_id: &str, patch: ProjectPatch) {
    let Some(workspace_id) = leptos::prelude::untrack(|| g.workspace_id()) else {
        return;
    };
    let light = patch
        .project_base_color_id
        .as_deref()
        .and_then(|b| g.light_color_for_base(b));
    let mut input = Map::new();
    input.insert("id".into(), json!(project_id));
    input.insert("workspaceId".into(), json!(workspace_id));
    input.insert("requestId".into(), json!(request_id()));
    if let Some(v) = &patch.name {
        input.insert("name".into(), json!(v));
    }
    if let Some(v) = &patch.description {
        input.insert("description".into(), v.clone());
    }
    if let Some(v) = &patch.description_title {
        input.insert("descriptionTitle".into(), json!(v));
    }
    match &patch.due_date {
        Some(Some(d)) => {
            input.insert("dueDate".into(), json!(d));
        }
        Some(None) => {
            input.insert("clearDueDate".into(), json!(true));
        }
        None => {}
    }
    if let Some(v) = &patch.project_base_color_id {
        input.insert("projectBaseColorId".into(), json!(v));
        if let Some(l) = &light {
            input.insert("projectLightColorId".into(), json!(l));
        }
    }
    if let Some(v) = &patch.project_icon_id {
        input.insert("projectIconId".into(), json!(v));
    }
    let vars = json!({ "input": Value::Object(input) });
    g.projects.optimistic_update(
        project_id,
        move |p| patch.apply(p, light.as_ref()),
        async move {
            gql::<Value>(graphql::UPDATE_PROJECT, vars)
                .await
                .map(|_| ())
        },
        "Couldn't update the project",
    );
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CreateProjectData {
    create_project: Project,
}

/// `createProject` (also creates the owner membership, columns and a first section).
pub async fn create_project(
    g: GlobalState,
    name: String,
    project_base_color_id: String,
    project_icon_id: String,
    is_private: bool,
) -> Result<Project, ApiError> {
    let (Some(workspace_id), Some(me)) = (
        leptos::prelude::untrack(|| g.workspace_id()),
        leptos::prelude::untrack(|| g.me_id()),
    ) else {
        return Err(ApiError::GraphQL("The workspace is not loaded yet".into()));
    };
    let mut input = json!({
        "workspaceId": workspace_id,
        "createdBy": me,
        "name": name,
        "requestId": request_id(),
        "descriptionTitle": "",
        "isPrivate": is_private,
    });
    if !project_base_color_id.is_empty() {
        input["projectBaseColorId"] = json!(project_base_color_id);
        if let Some(l) = g.light_color_for_base(&project_base_color_id) {
            input["projectLightColorId"] = json!(l);
        }
    }
    if !project_icon_id.is_empty() {
        input["projectIconId"] = json!(project_icon_id);
    }
    let d = gql::<CreateProjectData>(graphql::CREATE_PROJECT, json!({ "input": input })).await?;
    g.projects.upsert(d.create_project.clone());
    Ok(d.create_project)
}

/// Change a member's role (`setProjectTeammateById({ role })`).
pub fn set_project_teammate_role(
    g: GlobalState,
    project_id: &str,
    project_teammate_id: String,
    role: String,
) {
    let Some(workspace_id) = leptos::prelude::untrack(|| g.workspace_id()) else {
        return;
    };
    let vars = json!({ "input": {
        "id": project_teammate_id, "role": role, "workspaceId": workspace_id, "requestId": request_id()
    } });
    g.projects.optimistic_update(
        project_id,
        move |p| {
            if let Some(pt) = p
                .project_teammates
                .iter_mut()
                .find(|pt| pt.id == project_teammate_id)
            {
                pt.role = role;
            }
        },
        async move {
            gql::<Value>(graphql::UPDATE_PROJECT_TEAMMATE, vars)
                .await
                .map(|_| ())
        },
        "Couldn't change the role",
    );
}

/// "Remove as Project Owner" (`setProjectTeammateById({ isOwner: false })`).
pub fn remove_project_owner(g: GlobalState, project_id: &str, project_teammate_id: String) {
    let Some(workspace_id) = leptos::prelude::untrack(|| g.workspace_id()) else {
        return;
    };
    let vars = json!({ "input": {
        "id": project_teammate_id, "isOwner": false, "workspaceId": workspace_id, "requestId": request_id()
    } });
    g.projects.optimistic_update(
        project_id,
        move |p| {
            if let Some(pt) = p
                .project_teammates
                .iter_mut()
                .find(|pt| pt.id == project_teammate_id)
            {
                pt.is_owner = false;
            }
        },
        async move {
            gql::<Value>(graphql::UPDATE_PROJECT_TEAMMATE, vars)
                .await
                .map(|_| ())
        },
        "Couldn't remove the project owner",
    );
}

/// "Set as Project Owner" (`setOwnerByProjectIdAndTeammateId`): one owner per project.
pub fn set_project_owner(g: GlobalState, project_id: &str, teammate_id: String) {
    let Some(workspace_id) = leptos::prelude::untrack(|| g.workspace_id()) else {
        return;
    };
    let vars = json!({ "input": {
        "projectId": project_id, "teammateId": teammate_id, "workspaceId": workspace_id, "requestId": request_id()
    } });
    g.projects.optimistic_update(
        project_id,
        move |p| {
            for pt in p.project_teammates.iter_mut() {
                pt.is_owner = pt.teammate_id == teammate_id;
            }
        },
        async move {
            gql::<Value>(graphql::UPDATE_PROJECT_TEAMMATE_OWNER, vars)
                .await
                .map(|_| ())
        },
        "Couldn't set the project owner",
    );
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CreateProjectTeammateData {
    create_project_teammate: crate::state::global::ProjectTeammate,
}

/// Add teammates to a project (the share dialog's "Send"). Returns how many were added.
pub async fn add_project_members(
    g: GlobalState,
    project_id: String,
    teammate_ids: Vec<String>,
) -> Result<usize, ApiError> {
    let mut added = 0;
    for teammate_id in teammate_ids {
        if leptos::prelude::untrack(|| g.project_teammate_ids(&project_id)).contains(&teammate_id) {
            continue;
        }
        let vars = json!({ "input": {
            "projectId": project_id, "teammateId": teammate_id, "role": "", "isOwner": false, "requestId": request_id()
        } });
        let d = gql::<CreateProjectTeammateData>(graphql::CREATE_PROJECT_TEAMMATE, vars).await?;
        let pt = d.create_project_teammate;
        g.projects.update(&project_id, |p| {
            if !p.project_teammates.iter().any(|x| x.id == pt.id) {
                p.project_teammates.push(pt);
            }
        });
        added += 1;
    }
    Ok(added)
}

/// The shareable URL of a project (`getProjectsURL`).
pub fn project_url(project_id: &str) -> String {
    #[cfg(feature = "hydrate")]
    {
        let origin = window().location().origin().unwrap_or_default();
        format!("{origin}/projects/{project_id}/list")
    }
    #[cfg(not(feature = "hydrate"))]
    {
        format!("/projects/{project_id}/list")
    }
}

/// Copy `text` to the clipboard (the Clipboard API, falling back to
/// `document.execCommand("copy")` when it is missing or refused), then toast
/// `message`, or an error with the text so it can be copied by hand.
pub fn copy_with_toast(text: String, message: &'static str) {
    let toasts = use_toasts();
    #[cfg(feature = "hydrate")]
    crate::features::editor::bindings::copy_to_clipboard(&text.clone(), move |ok| {
        if ok {
            toasts.success("", message);
        } else {
            toasts.error("Couldn't copy the link", text);
        }
    });
    #[cfg(not(feature = "hydrate"))]
    let _ = (text, message, toasts);
}

/// Copy the project link and confirm with a toast.
pub fn copy_project_link(project_id: &str) {
    copy_with_toast(
        project_url(project_id),
        "The project link was copied to your clipboard.",
    );
}
