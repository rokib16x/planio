//! Planning domain group: the project Timeline and Dashboard, project
//! privacy, archive, trash, duplication, exports and calendar feeds (also of
//! My Tasks, with its export and import), status
//! updates and key resources, and task actions (dates, kinds, dependencies,
//! duplicate, follow-up, make a subtask, convert to a project, merge).
//! Business logic lives in `planio_core::repo::planning`.
//!
//! Events: task and project changes are broadcast on the existing topics
//! (`taskUpdated`, `projectTaskCreated`, `projectUpdated`, …) so every view
//! updates; planning-only changes (status updates, links, dependencies) on
//! `planningChanged`. `projectChanged(projectId:)` turns all of these into one
//! "this project changed" signal for views computed on the server, and
//! `projectAccessChanged(workspaceId:)` tells clients to re-read a project
//! whose visibility changed.

use async_graphql::{Context, MergedObject, MergedSubscription};
use planio_core::{models, repo::tasks as task_repo};

use crate::context::CtxExt;

pub mod live;
pub mod my_tasks;
pub mod projects;
pub mod tasks;
pub mod types;

#[derive(MergedObject, Default)]
pub struct PlanningQuery(
    projects::PlanningProjectQuery,
    tasks::PlanningTaskQuery,
    my_tasks::MyTasksQuery,
);

#[derive(MergedObject, Default)]
pub struct PlanningMutation(
    projects::PlanningProjectMutation,
    tasks::PlanningTaskMutation,
    my_tasks::MyTasksMutation,
);

#[derive(MergedSubscription, Default)]
pub struct PlanningSubscription(live::PlanningLiveSubscription);

/// `projectUpdated` with the project row (sidebars, headers).
pub(crate) fn emit_project(ctx: &Context<'_>, project: &models::Project, request_id: &str) {
    ctx.bus().emit(
        "projectUpdated",
        &project.workspace_id,
        request_id,
        &project.id,
        project,
    );
}

/// `projectAccessChanged`: who may see the project may have changed.
pub(crate) fn emit_project_access(
    ctx: &Context<'_>,
    project: &models::Project,
    change: &str,
    request_id: &str,
) {
    ctx.bus().emit(
        "projectAccessChanged",
        &project.workspace_id,
        request_id,
        "",
        &types::ProjectAccessChange {
            target_project_id: async_graphql::ID(project.id.clone()),
            change: change.to_owned(),
        },
    );
}

/// `planningChanged` for a project (status updates, brief, links).
pub(crate) async fn emit_planning(
    ctx: &Context<'_>,
    project_id: &str,
    topic: &str,
    request_id: &str,
) {
    let ws: Option<String> = sqlx::query_scalar("SELECT workspace_id FROM projects WHERE id = $1")
        .bind(project_id)
        .fetch_optional(ctx.db())
        .await
        .ok()
        .flatten();
    if let Some(ws) = ws {
        ctx.bus().emit(
            "planningChanged",
            &ws,
            request_id,
            project_id,
            &types::ProjectChange {
                project_id: async_graphql::ID(project_id.to_owned()),
                topic: topic.to_owned(),
            },
        );
    }
}

/// `planningChanged` for every project a task is in (dependencies).
pub(crate) async fn emit_planning_for_task(
    ctx: &Context<'_>,
    task_id: &str,
    workspace_id: &str,
    topic: &str,
    request_id: &str,
) {
    let projects: Vec<String> =
        sqlx::query_scalar("SELECT DISTINCT project_id FROM project_tasks WHERE task_id = $1")
            .bind(task_id)
            .fetch_all(ctx.db())
            .await
            .unwrap_or_default();
    for p in projects {
        ctx.bus().emit(
            "planningChanged",
            workspace_id,
            request_id,
            &p,
            &types::ProjectChange {
                project_id: async_graphql::ID(p.clone()),
                topic: topic.to_owned(),
            },
        );
    }
}

/// Assign a new task (My Tasks row) and broadcast `taskAssigned`, as
/// `assignTask` does; returns the assigned task. Failures (e.g. the assignee
/// left the workspace) leave the task unassigned.
pub(crate) async fn emit_assignment(
    ctx: &Context<'_>,
    task_id: &str,
    assignee_id: &str,
    workspace_id: &str,
    request_id: &str,
) -> Option<models::Task> {
    if planio_core::repo::util::ensure_member(ctx.db(), assignee_id, workspace_id)
        .await
        .is_err()
    {
        return None;
    }
    match task_repo::assign_task(ctx.db(), task_id, assignee_id, workspace_id).await {
        Ok(res) => {
            ctx.bus()
                .emit("taskAssigned", workspace_id, request_id, "", &res);
            ctx.bus()
                .emit("taskUpdated", workspace_id, request_id, "", &res.task);
            Some(res.task)
        }
        Err(e) => {
            tracing::warn!(task = %task_id, error = %e, "could not assign a copied task");
            None
        }
    }
}
