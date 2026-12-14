//! Inbox: `activities` / `archivedActivities` and create/update of the
//! activity tables. The `taskActivities(where:)`… connection queries the
//! Inbox page also uses are generated.

use async_graphql::{Context, ID, InputObject, Object, SimpleObject};
use planio_core::{
    models,
    repo::workspace::activities::{self as repo, ActivityEntry},
};

use crate::{
    context::{CtxExt, GqlResult},
    generated::objects::{
        ArchivedTaskActivity, ArchivedTaskActivityTask, ArchivedWorkspaceActivity,
        ArchivedWorkspaceActivityTask, TaskActivity, TaskActivityTask, WorkspaceActivity,
        WorkspaceActivityTask,
    },
    scalars::fmt_time,
};

/// An Inbox entry: a task or workspace activity id, its type code
/// (`TASK` / `WORKSPACE`) and when it was last updated.
#[derive(SimpleObject)]
pub struct Activity {
    pub id: ID,
    #[graphql(name = "type")]
    pub kind: String,
    pub updated_at: String,
}

/// An archived Inbox entry.
#[derive(SimpleObject)]
pub struct ArchivedActivity {
    pub id: ID,
    #[graphql(name = "type")]
    pub kind: String,
    pub updated_at: String,
}

#[derive(InputObject)]
pub struct ActivityWhereInput {
    pub workspace_id: ID,
}

#[derive(InputObject)]
pub struct ArchivedActivityWhereInput {
    pub workspace_id: ID,
}

#[derive(InputObject)]
pub struct CreateTaskActivityInput {
    pub activity_type_id: ID,
    pub teammate_id: ID,
}

#[derive(InputObject)]
pub struct UpdateTaskActivityInput {
    pub id: ID,
    pub teammate_id: Option<ID>,
}

#[derive(InputObject)]
pub struct CreateTaskActivityTaskInput {
    pub task_activity_id: ID,
    pub task_id: ID,
}

#[derive(InputObject)]
pub struct UpdateTaskActivityTaskInput {
    pub id: ID,
    pub task_id: Option<ID>,
}

#[derive(InputObject)]
pub struct CreateWorkspaceActivityInput {
    pub activity_type_id: ID,
    pub teammate_id: ID,
}

#[derive(InputObject)]
pub struct UpdateWorkspaceActivityInput {
    pub id: ID,
    pub teammate_id: Option<ID>,
}

#[derive(InputObject)]
pub struct CreateWorkspaceActivityTaskInput {
    pub workspace_activity_id: ID,
    pub task_id: ID,
}

#[derive(InputObject)]
pub struct UpdateWorkspaceActivityTaskInput {
    pub id: ID,
    pub task_id: Option<ID>,
}

#[derive(InputObject)]
pub struct CreateArchivedTaskActivityInput {
    pub activity_type_id: ID,
    pub teammate_id: ID,
}

#[derive(InputObject)]
pub struct UpdateArchivedTaskActivityInput {
    pub id: ID,
    pub teammate_id: Option<ID>,
}

#[derive(InputObject)]
pub struct CreateArchivedTaskActivityTaskInput {
    pub archived_task_activity_id: ID,
    pub task_id: ID,
}

#[derive(InputObject)]
pub struct UpdateArchivedTaskActivityTaskInput {
    pub id: ID,
    pub task_id: Option<ID>,
}

#[derive(InputObject)]
pub struct CreateArchivedWorkspaceActivityInput {
    pub activity_type_id: ID,
    pub teammate_id: ID,
}

#[derive(InputObject)]
pub struct UpdateArchivedWorkspaceActivityInput {
    pub id: ID,
    pub teammate_id: Option<ID>,
}

#[derive(InputObject)]
pub struct CreateArchivedWorkspaceActivityTaskInput {
    pub archived_workspace_activity_id: ID,
    pub task_id: ID,
}

#[derive(InputObject)]
pub struct UpdateArchivedWorkspaceActivityTaskInput {
    pub id: ID,
    pub task_id: Option<ID>,
}

fn s(id: Option<ID>) -> Option<String> {
    id.map(|i| i.0)
}

#[derive(Default)]
pub struct ActivitiesQuery;

#[Object]
impl ActivitiesQuery {
    /// Task and workspace activities of the workspace that have tasks,
    /// oldest update first (members only).
    async fn activities(
        &self,
        ctx: &Context<'_>,
        r#where: ActivityWhereInput,
    ) -> async_graphql::Result<Vec<Activity>> {
        let viewer = ctx.viewer_id()?;
        let rows = repo::activities(ctx.db(), &viewer, &r#where.workspace_id)
            .await
            .gql()?;
        Ok(rows
            .into_iter()
            .map(
                |ActivityEntry {
                     id,
                     kind,
                     updated_at,
                 }| Activity {
                    id: ID(id),
                    kind,
                    updated_at: fmt_time(&updated_at),
                },
            )
            .collect())
    }

    /// Archived task and workspace activities of the workspace, oldest update
    /// first (members only).
    async fn archived_activities(
        &self,
        ctx: &Context<'_>,
        r#where: ArchivedActivityWhereInput,
    ) -> async_graphql::Result<Vec<ArchivedActivity>> {
        let viewer = ctx.viewer_id()?;
        let rows = repo::archived_activities(ctx.db(), &viewer, &r#where.workspace_id)
            .await
            .gql()?;
        Ok(rows
            .into_iter()
            .map(
                |ActivityEntry {
                     id,
                     kind,
                     updated_at,
                 }| ArchivedActivity {
                    id: ID(id),
                    kind,
                    updated_at: fmt_time(&updated_at),
                },
            )
            .collect())
    }
}

/// Input of `archiveActivity`: Inbox archiving is stored in the database.
#[derive(InputObject)]
pub struct ArchiveActivityInput {
    pub id: ID,
    /// `TASK` or `WORKSPACE`.
    #[graphql(name = "type")]
    pub kind: String,
    pub workspace_id: ID,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct UnarchiveActivityInput {
    pub id: ID,
    /// `TASK` or `WORKSPACE`.
    #[graphql(name = "type")]
    pub kind: String,
    pub workspace_id: ID,
    pub request_id: String,
}

#[derive(Default)]
pub struct ActivitiesMutation;

/// None of these are broadcast.
#[Object]
impl ActivitiesMutation {
    /// Move an Inbox entry and its task links to the archive (ids are kept).
    async fn archive_activity(
        &self,
        ctx: &Context<'_>,
        input: ArchiveActivityInput,
    ) -> async_graphql::Result<ArchivedActivity> {
        let viewer = ctx.viewer_id()?;
        let e = repo::set_archived(
            ctx.db(),
            &viewer,
            &input.id,
            &input.kind,
            &input.workspace_id,
            true,
        )
        .await
        .gql()?;
        Ok(ArchivedActivity {
            id: ID(e.id),
            kind: e.kind,
            updated_at: fmt_time(&e.updated_at),
        })
    }

    /// Move an archived entry back to the Inbox (ids are kept).
    async fn unarchive_activity(
        &self,
        ctx: &Context<'_>,
        input: UnarchiveActivityInput,
    ) -> async_graphql::Result<Activity> {
        let viewer = ctx.viewer_id()?;
        let e = repo::set_archived(
            ctx.db(),
            &viewer,
            &input.id,
            &input.kind,
            &input.workspace_id,
            false,
        )
        .await
        .gql()?;
        Ok(Activity {
            id: ID(e.id),
            kind: e.kind,
            updated_at: fmt_time(&e.updated_at),
        })
    }

    /// The workspace is the only one the viewer and the teammate share
    /// (the input has no `workspaceId`); `BAD_USER_INPUT` otherwise.
    async fn create_task_activity(
        &self,
        ctx: &Context<'_>,
        input: CreateTaskActivityInput,
    ) -> async_graphql::Result<TaskActivity> {
        let viewer = ctx.viewer_id()?;
        let row = repo::create_task_activity(
            ctx.db(),
            &viewer,
            input.activity_type_id.0,
            input.teammate_id.0,
        )
        .await
        .gql()?;
        Ok(TaskActivity(row))
    }

    async fn update_task_activity(
        &self,
        ctx: &Context<'_>,
        input: UpdateTaskActivityInput,
    ) -> async_graphql::Result<TaskActivity> {
        let viewer = ctx.viewer_id()?;
        let row = repo::update_activity::<models::TaskActivity>(
            ctx.db(),
            &viewer,
            &input.id,
            s(input.teammate_id),
        )
        .await
        .gql()?;
        Ok(TaskActivity(row))
    }

    async fn create_task_activity_task(
        &self,
        ctx: &Context<'_>,
        input: CreateTaskActivityTaskInput,
    ) -> async_graphql::Result<TaskActivityTask> {
        let viewer = ctx.viewer_id()?;
        let row = repo::create_activity_task::<models::TaskActivityTask>(
            ctx.db(),
            &viewer,
            input.task_activity_id.0,
            input.task_id.0,
        )
        .await
        .gql()?;
        Ok(TaskActivityTask(row))
    }

    async fn update_task_activity_task(
        &self,
        ctx: &Context<'_>,
        input: UpdateTaskActivityTaskInput,
    ) -> async_graphql::Result<TaskActivityTask> {
        let viewer = ctx.viewer_id()?;
        let row = repo::update_activity_task::<models::TaskActivityTask>(
            ctx.db(),
            &viewer,
            &input.id,
            s(input.task_id),
        )
        .await
        .gql()?;
        Ok(TaskActivityTask(row))
    }

    /// Always `BAD_USER_INPUT`: a workspace activity needs a project and a
    /// workspace, which this input cannot carry.
    async fn create_workspace_activity(
        &self,
        ctx: &Context<'_>,
        input: CreateWorkspaceActivityInput,
    ) -> async_graphql::Result<WorkspaceActivity> {
        let viewer = ctx.viewer_id()?;
        let _ = input.activity_type_id;
        let row = repo::create_workspace_activity(ctx.db(), &viewer, &input.teammate_id)
            .await
            .gql()?;
        Ok(WorkspaceActivity(row))
    }

    async fn update_workspace_activity(
        &self,
        ctx: &Context<'_>,
        input: UpdateWorkspaceActivityInput,
    ) -> async_graphql::Result<WorkspaceActivity> {
        let viewer = ctx.viewer_id()?;
        let row = repo::update_activity::<models::WorkspaceActivity>(
            ctx.db(),
            &viewer,
            &input.id,
            s(input.teammate_id),
        )
        .await
        .gql()?;
        Ok(WorkspaceActivity(row))
    }

    async fn create_workspace_activity_task(
        &self,
        ctx: &Context<'_>,
        input: CreateWorkspaceActivityTaskInput,
    ) -> async_graphql::Result<WorkspaceActivityTask> {
        let viewer = ctx.viewer_id()?;
        let row = repo::create_activity_task::<models::WorkspaceActivityTask>(
            ctx.db(),
            &viewer,
            input.workspace_activity_id.0,
            input.task_id.0,
        )
        .await
        .gql()?;
        Ok(WorkspaceActivityTask(row))
    }

    async fn update_workspace_activity_task(
        &self,
        ctx: &Context<'_>,
        input: UpdateWorkspaceActivityTaskInput,
    ) -> async_graphql::Result<WorkspaceActivityTask> {
        let viewer = ctx.viewer_id()?;
        let row = repo::update_activity_task::<models::WorkspaceActivityTask>(
            ctx.db(),
            &viewer,
            &input.id,
            s(input.task_id),
        )
        .await
        .gql()?;
        Ok(WorkspaceActivityTask(row))
    }

    /// Workspace inferred like `createTaskActivity`.
    async fn create_archived_task_activity(
        &self,
        ctx: &Context<'_>,
        input: CreateArchivedTaskActivityInput,
    ) -> async_graphql::Result<ArchivedTaskActivity> {
        let viewer = ctx.viewer_id()?;
        let row = repo::create_archived_task_activity(
            ctx.db(),
            &viewer,
            input.activity_type_id.0,
            input.teammate_id.0,
        )
        .await
        .gql()?;
        Ok(ArchivedTaskActivity(row))
    }

    async fn update_archived_task_activity(
        &self,
        ctx: &Context<'_>,
        input: UpdateArchivedTaskActivityInput,
    ) -> async_graphql::Result<ArchivedTaskActivity> {
        let viewer = ctx.viewer_id()?;
        let row = repo::update_activity::<models::ArchivedTaskActivity>(
            ctx.db(),
            &viewer,
            &input.id,
            s(input.teammate_id),
        )
        .await
        .gql()?;
        Ok(ArchivedTaskActivity(row))
    }

    async fn create_archived_task_activity_task(
        &self,
        ctx: &Context<'_>,
        input: CreateArchivedTaskActivityTaskInput,
    ) -> async_graphql::Result<ArchivedTaskActivityTask> {
        let viewer = ctx.viewer_id()?;
        let row = repo::create_activity_task::<models::ArchivedTaskActivityTask>(
            ctx.db(),
            &viewer,
            input.archived_task_activity_id.0,
            input.task_id.0,
        )
        .await
        .gql()?;
        Ok(ArchivedTaskActivityTask(row))
    }

    async fn update_archived_task_activity_task(
        &self,
        ctx: &Context<'_>,
        input: UpdateArchivedTaskActivityTaskInput,
    ) -> async_graphql::Result<ArchivedTaskActivityTask> {
        let viewer = ctx.viewer_id()?;
        let row = repo::update_activity_task::<models::ArchivedTaskActivityTask>(
            ctx.db(),
            &viewer,
            &input.id,
            s(input.task_id),
        )
        .await
        .gql()?;
        Ok(ArchivedTaskActivityTask(row))
    }

    /// Always `BAD_USER_INPUT`, like `createWorkspaceActivity`.
    async fn create_archived_workspace_activity(
        &self,
        ctx: &Context<'_>,
        input: CreateArchivedWorkspaceActivityInput,
    ) -> async_graphql::Result<ArchivedWorkspaceActivity> {
        let viewer = ctx.viewer_id()?;
        let _ = input.activity_type_id;
        let row = repo::create_archived_workspace_activity(ctx.db(), &viewer, &input.teammate_id)
            .await
            .gql()?;
        Ok(ArchivedWorkspaceActivity(row))
    }

    async fn update_archived_workspace_activity(
        &self,
        ctx: &Context<'_>,
        input: UpdateArchivedWorkspaceActivityInput,
    ) -> async_graphql::Result<ArchivedWorkspaceActivity> {
        let viewer = ctx.viewer_id()?;
        let row = repo::update_activity::<models::ArchivedWorkspaceActivity>(
            ctx.db(),
            &viewer,
            &input.id,
            s(input.teammate_id),
        )
        .await
        .gql()?;
        Ok(ArchivedWorkspaceActivity(row))
    }

    async fn create_archived_workspace_activity_task(
        &self,
        ctx: &Context<'_>,
        input: CreateArchivedWorkspaceActivityTaskInput,
    ) -> async_graphql::Result<ArchivedWorkspaceActivityTask> {
        let viewer = ctx.viewer_id()?;
        let row = repo::create_activity_task::<models::ArchivedWorkspaceActivityTask>(
            ctx.db(),
            &viewer,
            input.archived_workspace_activity_id.0,
            input.task_id.0,
        )
        .await
        .gql()?;
        Ok(ArchivedWorkspaceActivityTask(row))
    }

    async fn update_archived_workspace_activity_task(
        &self,
        ctx: &Context<'_>,
        input: UpdateArchivedWorkspaceActivityTaskInput,
    ) -> async_graphql::Result<ArchivedWorkspaceActivityTask> {
        let viewer = ctx.viewer_id()?;
        let row = repo::update_activity_task::<models::ArchivedWorkspaceActivityTask>(
            ctx.db(),
            &viewer,
            &input.id,
            s(input.task_id),
        )
        .await
        .gql()?;
        Ok(ArchivedWorkspaceActivityTask(row))
    }
}
