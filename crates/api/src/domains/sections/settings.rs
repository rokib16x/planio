//! Task sections, task columns, list statuses and the My Tasks tab status.
//! Each `xUpdated(id:, requestId:)` subscription follows one row; creates are
//! not broadcast.

use async_graphql::{Context, ID, InputObject, Object, Subscription};
use futures::{Stream, StreamExt};
use planio_core::{
    id::Prefixed,
    models,
    repo::{
        sections::{project_workspace, settings as repo},
        util,
    },
};

use super::{member_of, opt};
use crate::{
    context::{CtxExt, GqlResult},
    generated::{
        enums::{TaskListCompletedStatusCode, TaskListSortStatusCode, TeammateTaskTabStatusCode},
        objects::{
            ProjectTaskColumn, ProjectTaskListStatus, TaskSection, TeammateTaskColumn,
            TeammateTaskListStatus, TeammateTaskTabStatus,
        },
    },
    subscription::{Scope, subscribe},
};

// ---- inputs ----------------------------------------------------------------

#[derive(InputObject)]
pub struct CreateTaskSectionInput {
    pub name: String,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct UpdateTaskSectionInput {
    pub id: ID,
    pub name: Option<String>,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct CreateTeammateTaskColumnInput {
    pub task_column_id: ID,
    pub teammate_id: ID,
    pub width: String,
    pub disabled: bool,
    pub customizable: bool,
    pub order: i32,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct UpdateTeammateTaskColumnInput {
    pub id: ID,
    pub width: Option<String>,
    pub disabled: Option<bool>,
    pub customizable: Option<bool>,
    pub order: Option<i32>,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct UpdateTeammateTaskColumnOrderInput {
    pub ids: Vec<ID>,
}

#[derive(InputObject)]
pub struct CreateTeammateTaskListStatusInput {
    pub workspace_id: ID,
    pub teammate_id: ID,
    pub task_list_completed_status_id: ID,
    pub task_list_sort_status_id: ID,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct UpdateTeammateTaskListStatusInput {
    pub id: ID,
    pub teammate_id: Option<ID>,
    pub task_list_completed_status_id: Option<ID>,
    pub task_list_sort_status_id: Option<ID>,
    pub task_list_sort_status_code: Option<TaskListSortStatusCode>,
    pub task_list_completed_status_code: Option<TaskListCompletedStatusCode>,
    pub workspace_id: ID,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct CreateTeammateTaskTabStatusInput {
    pub workspace_id: ID,
    pub teammate_id: ID,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct UpdateTeammateTaskTabStatusInput {
    pub id: ID,
    pub workspace_id: Option<ID>,
    pub teammate_id: Option<ID>,
    pub status_code: Option<TeammateTaskTabStatusCode>,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct CreateProjectTaskColumnInput {
    pub task_column_id: ID,
    pub project_id: ID,
    pub width: String,
    pub disabled: bool,
    pub customizable: bool,
    pub order: i32,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct UpdateProjectTaskColumnInput {
    pub id: ID,
    pub width: Option<String>,
    pub disabled: Option<bool>,
    pub customizable: Option<bool>,
    pub order: Option<i32>,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct CreateProjectTaskListStatusInput {
    pub project_id: ID,
    pub task_list_completed_status_id: ID,
    pub task_list_sort_status_id: ID,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct UpdateProjectTaskListStatusInput {
    pub id: ID,
    pub project_id: Option<ID>,
    pub task_list_completed_status_id: Option<ID>,
    pub task_list_sort_status_id: Option<ID>,
    pub request_id: String,
}

// ---- authorization ---------------------------------------------------------

/// The workspace a row belongs to (rows without one return `None`).
trait InWorkspace: Prefixed + for<'r> sqlx::FromRow<'r, sqlx::postgres::PgRow> + Send + Unpin {
    async fn workspace(&self, ctx: &Context<'_>) -> async_graphql::Result<String>;
}

impl InWorkspace for models::TeammateTaskColumn {
    async fn workspace(&self, _: &Context<'_>) -> async_graphql::Result<String> {
        Ok(self.workspace_id.clone())
    }
}
impl InWorkspace for models::TeammateTaskListStatus {
    async fn workspace(&self, _: &Context<'_>) -> async_graphql::Result<String> {
        Ok(self.workspace_id.clone())
    }
}
impl InWorkspace for models::TeammateTaskTabStatus {
    async fn workspace(&self, _: &Context<'_>) -> async_graphql::Result<String> {
        Ok(self.workspace_id.clone())
    }
}
impl InWorkspace for models::ProjectTaskColumn {
    async fn workspace(&self, ctx: &Context<'_>) -> async_graphql::Result<String> {
        project_workspace(ctx.db(), &self.project_id).await.gql()
    }
}
impl InWorkspace for models::ProjectTaskListStatus {
    async fn workspace(&self, ctx: &Context<'_>) -> async_graphql::Result<String> {
        project_workspace(ctx.db(), &self.project_id).await.gql()
    }
}

/// Load a row and check the viewer belongs to its workspace; returns that workspace.
async fn authorize<T: InWorkspace>(ctx: &Context<'_>, id: &str) -> async_graphql::Result<String> {
    ctx.viewer_id()?;
    let row: T = util::find(ctx.db(), id).await.gql()?;
    let ws = row.workspace(ctx).await?;
    member_of(ctx, &[&ws]).await?;
    Ok(ws)
}

async fn authorize_project(ctx: &Context<'_>, project_id: &str) -> async_graphql::Result<String> {
    ctx.viewer_id()?;
    let ws = project_workspace(ctx.db(), project_id).await.gql()?;
    member_of(ctx, &[&ws]).await?;
    Ok(ws)
}

/// Subscribe to updates of one row the viewer may see.
async fn follow<T>(
    ctx: &Context<'_>,
    topic: &'static str,
    id: &ID,
    request_id: String,
) -> async_graphql::Result<impl Stream<Item = T> + Send + 'static + use<T>>
where
    T: InWorkspace + serde::de::DeserializeOwned + 'static,
{
    authorize::<T>(ctx, id).await?;
    Ok(subscribe::<T>(ctx.bus(), topic, Scope::Key(id), request_id))
}

// ---- mutations -------------------------------------------------------------

#[derive(Default)]
pub struct SettingsMutation;

#[Object]
impl SettingsMutation {
    async fn create_task_section(
        &self,
        ctx: &Context<'_>,
        input: CreateTaskSectionInput,
    ) -> async_graphql::Result<TaskSection> {
        ctx.viewer_id()?;
        Ok(repo::create_task_section(ctx.db(), &input.name)
            .await
            .gql()?
            .into())
    }

    async fn update_task_section(
        &self,
        ctx: &Context<'_>,
        input: UpdateTaskSectionInput,
    ) -> async_graphql::Result<TaskSection> {
        // Task sections are global lookup rows (no workspace).
        ctx.viewer_id()?;
        let t = repo::update_task_section(ctx.db(), &input.id, input.name.as_deref())
            .await
            .gql()?;
        ctx.bus()
            .emit("taskSectionUpdated", "", &input.request_id, &t.id, &t);
        Ok(t.into())
    }

    async fn create_teammate_task_column(
        &self,
        ctx: &Context<'_>,
        input: CreateTeammateTaskColumnInput,
    ) -> async_graphql::Result<TeammateTaskColumn> {
        ctx.viewer_id()?;
        let ws = repo::teammate_only_workspace(ctx.db(), &input.teammate_id)
            .await
            .gql()?;
        member_of(ctx, &[&ws]).await?;
        let c = repo::NewColumn {
            task_column_id: &input.task_column_id,
            width: &input.width,
            disabled: input.disabled,
            customizable: input.customizable,
            order: input.order,
        };
        Ok(
            repo::create_teammate_task_column(ctx.db(), &input.teammate_id, &ws, &c)
                .await
                .gql()?
                .into(),
        )
    }

    async fn update_teammate_task_column(
        &self,
        ctx: &Context<'_>,
        input: UpdateTeammateTaskColumnInput,
    ) -> async_graphql::Result<TeammateTaskColumn> {
        authorize::<models::TeammateTaskColumn>(ctx, &input.id).await?;
        let p = repo::ColumnPatch {
            width: input.width.as_deref(),
            disabled: input.disabled,
            customizable: input.customizable,
            order: input.order,
        };
        let t = repo::update_teammate_task_column(ctx.db(), &input.id, &p)
            .await
            .gql()?;
        ctx.bus().emit(
            "teammateTaskColumnUpdated",
            &t.workspace_id,
            &input.request_id,
            &t.id,
            &t,
        );
        Ok(t.into())
    }

    async fn update_teammate_task_column_order(
        &self,
        ctx: &Context<'_>,
        input: UpdateTeammateTaskColumnOrderInput,
    ) -> async_graphql::Result<Vec<TeammateTaskColumn>> {
        ctx.viewer_id()?;
        let ids: Vec<String> = input.ids.iter().map(|i| i.to_string()).collect();
        let rows = repo::teammate_task_columns(ctx.db(), &ids).await.gql()?;
        let mut ws: Vec<&str> = rows.iter().map(|r| r.workspace_id.as_str()).collect();
        ws.sort_unstable();
        ws.dedup();
        member_of(ctx, &ws).await?;
        let rows = repo::update_teammate_task_column_order(ctx.db(), &ids)
            .await
            .gql()?;
        Ok(rows.into_iter().map(TeammateTaskColumn).collect())
    }

    async fn create_teammate_task_list_status(
        &self,
        ctx: &Context<'_>,
        input: CreateTeammateTaskListStatusInput,
    ) -> async_graphql::Result<TeammateTaskListStatus> {
        member_of(ctx, &[&input.workspace_id]).await?;
        Ok(repo::create_teammate_task_list_status(
            ctx.db(),
            &input.workspace_id,
            &input.teammate_id,
            &input.task_list_completed_status_id,
            &input.task_list_sort_status_id,
        )
        .await
        .gql()?
        .into())
    }

    async fn update_teammate_task_list_status(
        &self,
        ctx: &Context<'_>,
        input: UpdateTeammateTaskListStatusInput,
    ) -> async_graphql::Result<TeammateTaskListStatus> {
        authorize::<models::TeammateTaskListStatus>(ctx, &input.id).await?;
        member_of(ctx, &[&input.workspace_id]).await?;
        let p = repo::ListStatusPatch {
            workspace_id: Some(&input.workspace_id),
            teammate_id: opt(&input.teammate_id),
            project_id: None,
            completed_status_id: opt(&input.task_list_completed_status_id),
            sort_status_id: opt(&input.task_list_sort_status_id),
            completed_status_code: input.task_list_completed_status_code.map(|c| c.as_str()),
            sort_status_code: input.task_list_sort_status_code.map(|c| c.as_str()),
        };
        let t = repo::update_teammate_task_list_status(ctx.db(), &input.id, &p)
            .await
            .gql()?;
        ctx.bus().emit(
            "teammateTaskListStatusUpdated",
            &t.workspace_id,
            &input.request_id,
            &t.id,
            &t,
        );
        Ok(t.into())
    }

    async fn create_teammate_task_tab_status(
        &self,
        ctx: &Context<'_>,
        input: CreateTeammateTaskTabStatusInput,
    ) -> async_graphql::Result<TeammateTaskTabStatus> {
        member_of(ctx, &[&input.workspace_id]).await?;
        Ok(
            repo::create_teammate_task_tab_status(
                ctx.db(),
                &input.workspace_id,
                &input.teammate_id,
            )
            .await
            .gql()?
            .into(),
        )
    }

    async fn update_teammate_task_tab_status(
        &self,
        ctx: &Context<'_>,
        input: UpdateTeammateTaskTabStatusInput,
    ) -> async_graphql::Result<TeammateTaskTabStatus> {
        authorize::<models::TeammateTaskTabStatus>(ctx, &input.id).await?;
        if let Some(ws) = &input.workspace_id {
            member_of(ctx, &[ws]).await?;
        }
        let t = repo::update_teammate_task_tab_status(
            ctx.db(),
            &input.id,
            opt(&input.workspace_id),
            opt(&input.teammate_id),
            input.status_code.map(|c| c.as_str()),
        )
        .await
        .gql()?;
        ctx.bus().emit(
            "teammateTaskTabStatusUpdated",
            &t.workspace_id,
            &input.request_id,
            &t.id,
            &t,
        );
        Ok(t.into())
    }

    async fn create_project_task_column(
        &self,
        ctx: &Context<'_>,
        input: CreateProjectTaskColumnInput,
    ) -> async_graphql::Result<ProjectTaskColumn> {
        authorize_project(ctx, &input.project_id).await?;
        let c = repo::NewColumn {
            task_column_id: &input.task_column_id,
            width: &input.width,
            disabled: input.disabled,
            customizable: input.customizable,
            order: input.order,
        };
        Ok(
            repo::create_project_task_column(ctx.db(), &input.project_id, &c)
                .await
                .gql()?
                .into(),
        )
    }

    async fn update_project_task_column(
        &self,
        ctx: &Context<'_>,
        input: UpdateProjectTaskColumnInput,
    ) -> async_graphql::Result<ProjectTaskColumn> {
        let ws = authorize::<models::ProjectTaskColumn>(ctx, &input.id).await?;
        let p = repo::ColumnPatch {
            width: input.width.as_deref(),
            disabled: input.disabled,
            customizable: input.customizable,
            order: input.order,
        };
        let t = repo::update_project_task_column(ctx.db(), &input.id, &p)
            .await
            .gql()?;
        ctx.bus().emit(
            "projectTaskColumnUpdated",
            &ws,
            &input.request_id,
            &t.id,
            &t,
        );
        Ok(t.into())
    }

    async fn create_project_task_list_status(
        &self,
        ctx: &Context<'_>,
        input: CreateProjectTaskListStatusInput,
    ) -> async_graphql::Result<ProjectTaskListStatus> {
        authorize_project(ctx, &input.project_id).await?;
        Ok(repo::create_project_task_list_status(
            ctx.db(),
            &input.project_id,
            &input.task_list_completed_status_id,
            &input.task_list_sort_status_id,
        )
        .await
        .gql()?
        .into())
    }

    async fn update_project_task_list_status(
        &self,
        ctx: &Context<'_>,
        input: UpdateProjectTaskListStatusInput,
    ) -> async_graphql::Result<ProjectTaskListStatus> {
        let ws = authorize::<models::ProjectTaskListStatus>(ctx, &input.id).await?;
        if let Some(project_id) = &input.project_id {
            authorize_project(ctx, project_id).await?;
        }
        let p = repo::ListStatusPatch {
            project_id: opt(&input.project_id),
            completed_status_id: opt(&input.task_list_completed_status_id),
            sort_status_id: opt(&input.task_list_sort_status_id),
            ..Default::default()
        };
        let t = repo::update_project_task_list_status(ctx.db(), &input.id, &p)
            .await
            .gql()?;
        ctx.bus().emit(
            "projectTaskListStatusUpdated",
            &ws,
            &input.request_id,
            &t.id,
            &t,
        );
        Ok(t.into())
    }
}

// ---- subscriptions ---------------------------------------------------------

#[derive(Default)]
pub struct SettingsSubscription;

#[Subscription]
impl SettingsSubscription {
    async fn task_section_updated(
        &self,
        ctx: &Context<'_>,
        id: ID,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = TaskSection> + use<>> {
        ctx.viewer_id()?;
        Ok(subscribe::<models::TaskSection>(
            ctx.bus(),
            "taskSectionUpdated",
            Scope::Key(&id),
            request_id,
        )
        .map(TaskSection))
    }

    async fn teammate_task_column_updated(
        &self,
        ctx: &Context<'_>,
        id: ID,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = TeammateTaskColumn> + use<>> {
        let s =
            follow::<models::TeammateTaskColumn>(ctx, "teammateTaskColumnUpdated", &id, request_id);
        Ok(s.await?.map(TeammateTaskColumn))
    }

    async fn teammate_task_list_status_updated(
        &self,
        ctx: &Context<'_>,
        id: ID,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = TeammateTaskListStatus> + use<>> {
        let s = follow::<models::TeammateTaskListStatus>(
            ctx,
            "teammateTaskListStatusUpdated",
            &id,
            request_id,
        );
        Ok(s.await?.map(TeammateTaskListStatus))
    }

    async fn teammate_task_tab_status_updated(
        &self,
        ctx: &Context<'_>,
        id: ID,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = TeammateTaskTabStatus> + use<>> {
        let s = follow::<models::TeammateTaskTabStatus>(
            ctx,
            "teammateTaskTabStatusUpdated",
            &id,
            request_id,
        );
        Ok(s.await?.map(TeammateTaskTabStatus))
    }

    async fn project_task_column_updated(
        &self,
        ctx: &Context<'_>,
        id: ID,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = ProjectTaskColumn> + use<>> {
        let s =
            follow::<models::ProjectTaskColumn>(ctx, "projectTaskColumnUpdated", &id, request_id);
        Ok(s.await?.map(ProjectTaskColumn))
    }

    async fn project_task_list_status_updated(
        &self,
        ctx: &Context<'_>,
        id: ID,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = ProjectTaskListStatus> + use<>> {
        let s = follow::<models::ProjectTaskListStatus>(
            ctx,
            "projectTaskListStatusUpdated",
            &id,
            request_id,
        );
        Ok(s.await?.map(ProjectTaskListStatus))
    }
}
