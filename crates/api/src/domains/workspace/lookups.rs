//! Lookup tables: colors, icons, project colors/icons, file types, task
//! priorities, task columns, task list statuses and activity types.
//!
//! Writes are admin data: only a teammate who owns at least one workspace may
//! create or update them (`repo::workspace::ensure_lookup_admin`); others get
//! `FORBIDDEN`. Reads are the generated `x(where:)` / `xs(...)` queries.

use async_graphql::{Context, ID, InputObject, Object, Subscription};
use futures::{Stream, StreamExt};
use planio_core::{models, repo::workspace::lookups as repo};

use crate::{
    context::{CtxExt, GqlResult},
    generated::{
        enums::{
            ActivityTypeCode, FileTypeCode, TaskColumnType, TaskListCompletedStatusCode,
            TaskListSortStatusCode, TaskPriorityType,
        },
        objects::{
            ActivityType, Color, FileType, Icon, ProjectBaseColor, ProjectIcon, ProjectLightColor,
            TaskColumn, TaskListCompletedStatus, TaskListSortStatus, TaskPriority,
        },
    },
    subscription::{Scope, subscribe},
};

#[derive(InputObject)]
pub struct CreateColorInput {
    pub name: String,
    pub color: String,
    pub hex: String,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct UpdateColorInput {
    pub id: ID,
    pub name: Option<String>,
    pub color: Option<String>,
    pub hex: Option<String>,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct CreateIconInput {
    pub name: String,
    pub icon: String,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct UpdateIconInput {
    pub id: ID,
    pub name: Option<String>,
    pub icon: Option<String>,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct CreateProjectBaseColorInput {
    pub color_id: ID,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct UpdateProjectBaseColorInput {
    pub id: ID,
    pub color_id: Option<ID>,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct CreateProjectLightColorInput {
    pub color_id: ID,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct UpdateProjectLightColorInput {
    pub id: ID,
    pub color_id: Option<ID>,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct CreateProjectIconInput {
    pub icon_id: ID,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct UpdateProjectIconInput {
    pub id: ID,
    pub icon_id: Option<ID>,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct CreateFileTypeInput {
    pub name: String,
    pub type_code: FileTypeCode,
}

#[derive(InputObject)]
pub struct UpdateFileTypeInput {
    pub id: ID,
    pub type_code: Option<FileTypeCode>,
}

#[derive(InputObject)]
pub struct CreateTaskPriorityInput {
    pub name: String,
    pub priority_type: TaskPriorityType,
    pub color_id: ID,
}

#[derive(InputObject)]
pub struct UpdateTaskPriorityInput {
    pub id: ID,
    pub priority_type: Option<TaskPriorityType>,
    pub color_id: Option<ID>,
}

#[derive(InputObject)]
pub struct CreateTaskColumnInput {
    pub name: String,
    #[graphql(name = "type")]
    pub kind: TaskColumnType,
}

#[derive(InputObject)]
pub struct UpdateTaskColumnInput {
    pub id: ID,
    #[graphql(name = "type")]
    pub kind: Option<TaskColumnType>,
}

#[derive(InputObject)]
pub struct CreateTaskListCompletedStatusInput {
    pub name: String,
    pub status_code: TaskListCompletedStatusCode,
}

#[derive(InputObject)]
pub struct UpdateTaskListCompletedStatusInput {
    pub id: ID,
    pub status_code: Option<TaskListCompletedStatusCode>,
}

#[derive(InputObject)]
pub struct CreateTaskListSortStatusInput {
    pub name: String,
    pub status_code: TaskListSortStatusCode,
}

#[derive(InputObject)]
pub struct UpdateTaskListSortStatusInput {
    pub id: ID,
    pub status_code: Option<TaskListSortStatusCode>,
}

#[derive(InputObject)]
pub struct CreateActivityTypeInput {
    pub name: String,
    pub type_code: ActivityTypeCode,
}

#[derive(InputObject)]
pub struct UpdateActivityTypeInput {
    pub id: ID,
    pub type_code: Option<ActivityTypeCode>,
}

fn s(id: Option<ID>) -> Option<String> {
    id.map(|i| i.0)
}

#[derive(Default)]
pub struct LookupsMutation;

#[Object]
impl LookupsMutation {
    async fn create_color(
        &self,
        ctx: &Context<'_>,
        input: CreateColorInput,
    ) -> async_graphql::Result<Color> {
        let viewer = ctx.viewer_id()?;
        Ok(Color(
            repo::create_color(ctx.db(), &viewer, input.name, input.color, input.hex)
                .await
                .gql()?,
        ))
    }

    /// Broadcast to `colorUpdated` (skipping the same `requestId`).
    async fn update_color(
        &self,
        ctx: &Context<'_>,
        input: UpdateColorInput,
    ) -> async_graphql::Result<Color> {
        let viewer = ctx.viewer_id()?;
        let row = repo::update_color(
            ctx.db(),
            &viewer,
            &input.id,
            input.name,
            input.color,
            input.hex,
        )
        .await
        .gql()?;
        ctx.bus()
            .emit("colorUpdated", "", &input.request_id, &row.id, &row);
        Ok(Color(row))
    }

    async fn create_icon(
        &self,
        ctx: &Context<'_>,
        input: CreateIconInput,
    ) -> async_graphql::Result<Icon> {
        let viewer = ctx.viewer_id()?;
        Ok(Icon(
            repo::create_icon(ctx.db(), &viewer, input.name, input.icon)
                .await
                .gql()?,
        ))
    }

    async fn update_icon(
        &self,
        ctx: &Context<'_>,
        input: UpdateIconInput,
    ) -> async_graphql::Result<Icon> {
        let viewer = ctx.viewer_id()?;
        let row = repo::update_icon(ctx.db(), &viewer, &input.id, input.name, input.icon)
            .await
            .gql()?;
        ctx.bus()
            .emit("iconUpdated", "", &input.request_id, &row.id, &row);
        Ok(Icon(row))
    }

    async fn create_project_base_color(
        &self,
        ctx: &Context<'_>,
        input: CreateProjectBaseColorInput,
    ) -> async_graphql::Result<ProjectBaseColor> {
        let viewer = ctx.viewer_id()?;
        Ok(ProjectBaseColor(
            repo::create_project_base_color(ctx.db(), &viewer, input.color_id.0)
                .await
                .gql()?,
        ))
    }

    async fn update_project_base_color(
        &self,
        ctx: &Context<'_>,
        input: UpdateProjectBaseColorInput,
    ) -> async_graphql::Result<ProjectBaseColor> {
        let viewer = ctx.viewer_id()?;
        let row = repo::update_project_base_color(ctx.db(), &viewer, &input.id, s(input.color_id))
            .await
            .gql()?;
        ctx.bus().emit(
            "projectBaseColorUpdated",
            "",
            &input.request_id,
            &row.id,
            &row,
        );
        Ok(ProjectBaseColor(row))
    }

    async fn create_project_light_color(
        &self,
        ctx: &Context<'_>,
        input: CreateProjectLightColorInput,
    ) -> async_graphql::Result<ProjectLightColor> {
        let viewer = ctx.viewer_id()?;
        Ok(ProjectLightColor(
            repo::create_project_light_color(ctx.db(), &viewer, input.color_id.0)
                .await
                .gql()?,
        ))
    }

    async fn update_project_light_color(
        &self,
        ctx: &Context<'_>,
        input: UpdateProjectLightColorInput,
    ) -> async_graphql::Result<ProjectLightColor> {
        let viewer = ctx.viewer_id()?;
        let row = repo::update_project_light_color(ctx.db(), &viewer, &input.id, s(input.color_id))
            .await
            .gql()?;
        ctx.bus().emit(
            "projectLightColorUpdated",
            "",
            &input.request_id,
            &row.id,
            &row,
        );
        Ok(ProjectLightColor(row))
    }

    async fn create_project_icon(
        &self,
        ctx: &Context<'_>,
        input: CreateProjectIconInput,
    ) -> async_graphql::Result<ProjectIcon> {
        let viewer = ctx.viewer_id()?;
        Ok(ProjectIcon(
            repo::create_project_icon(ctx.db(), &viewer, input.icon_id.0)
                .await
                .gql()?,
        ))
    }

    async fn update_project_icon(
        &self,
        ctx: &Context<'_>,
        input: UpdateProjectIconInput,
    ) -> async_graphql::Result<ProjectIcon> {
        let viewer = ctx.viewer_id()?;
        let row = repo::update_project_icon(ctx.db(), &viewer, &input.id, s(input.icon_id))
            .await
            .gql()?;
        ctx.bus()
            .emit("projectIconUpdated", "", &input.request_id, &row.id, &row);
        Ok(ProjectIcon(row))
    }

    async fn create_file_type(
        &self,
        ctx: &Context<'_>,
        input: CreateFileTypeInput,
    ) -> async_graphql::Result<FileType> {
        let viewer = ctx.viewer_id()?;
        Ok(FileType(
            repo::create_file_type(ctx.db(), &viewer, input.name, input.type_code.as_str())
                .await
                .gql()?,
        ))
    }

    async fn update_file_type(
        &self,
        ctx: &Context<'_>,
        input: UpdateFileTypeInput,
    ) -> async_graphql::Result<FileType> {
        let viewer = ctx.viewer_id()?;
        let code = input.type_code.map(FileTypeCode::as_str);
        Ok(FileType(
            repo::update_file_type(ctx.db(), &viewer, &input.id, code)
                .await
                .gql()?,
        ))
    }

    async fn create_task_priority(
        &self,
        ctx: &Context<'_>,
        input: CreateTaskPriorityInput,
    ) -> async_graphql::Result<TaskPriority> {
        let viewer = ctx.viewer_id()?;
        let row = repo::create_task_priority(
            ctx.db(),
            &viewer,
            input.name,
            input.priority_type.as_str(),
            input.color_id.0,
        )
        .await
        .gql()?;
        Ok(TaskPriority(row))
    }

    async fn update_task_priority(
        &self,
        ctx: &Context<'_>,
        input: UpdateTaskPriorityInput,
    ) -> async_graphql::Result<TaskPriority> {
        let viewer = ctx.viewer_id()?;
        let kind = input.priority_type.map(TaskPriorityType::as_str);
        let row = repo::update_task_priority(ctx.db(), &viewer, &input.id, kind, s(input.color_id))
            .await
            .gql()?;
        Ok(TaskPriority(row))
    }

    async fn create_task_column(
        &self,
        ctx: &Context<'_>,
        input: CreateTaskColumnInput,
    ) -> async_graphql::Result<TaskColumn> {
        let viewer = ctx.viewer_id()?;
        Ok(TaskColumn(
            repo::create_task_column(ctx.db(), &viewer, input.name, input.kind.as_str())
                .await
                .gql()?,
        ))
    }

    /// Not broadcast: no subscription follows task columns.
    async fn update_task_column(
        &self,
        ctx: &Context<'_>,
        input: UpdateTaskColumnInput,
    ) -> async_graphql::Result<TaskColumn> {
        let viewer = ctx.viewer_id()?;
        let kind = input.kind.map(TaskColumnType::as_str);
        Ok(TaskColumn(
            repo::update_task_column(ctx.db(), &viewer, &input.id, kind)
                .await
                .gql()?,
        ))
    }

    async fn create_task_list_completed_status(
        &self,
        ctx: &Context<'_>,
        input: CreateTaskListCompletedStatusInput,
    ) -> async_graphql::Result<TaskListCompletedStatus> {
        let viewer = ctx.viewer_id()?;
        let row = repo::create_task_list_completed_status(
            ctx.db(),
            &viewer,
            input.name,
            input.status_code.as_str(),
        )
        .await
        .gql()?;
        Ok(TaskListCompletedStatus(row))
    }

    async fn update_task_list_completed_status(
        &self,
        ctx: &Context<'_>,
        input: UpdateTaskListCompletedStatusInput,
    ) -> async_graphql::Result<TaskListCompletedStatus> {
        let viewer = ctx.viewer_id()?;
        let code = input.status_code.map(TaskListCompletedStatusCode::as_str);
        let row = repo::update_task_list_completed_status(ctx.db(), &viewer, &input.id, code)
            .await
            .gql()?;
        Ok(TaskListCompletedStatus(row))
    }

    async fn create_task_list_sort_status(
        &self,
        ctx: &Context<'_>,
        input: CreateTaskListSortStatusInput,
    ) -> async_graphql::Result<TaskListSortStatus> {
        let viewer = ctx.viewer_id()?;
        let row = repo::create_task_list_sort_status(
            ctx.db(),
            &viewer,
            input.name,
            input.status_code.as_str(),
        )
        .await
        .gql()?;
        Ok(TaskListSortStatus(row))
    }

    async fn update_task_list_sort_status(
        &self,
        ctx: &Context<'_>,
        input: UpdateTaskListSortStatusInput,
    ) -> async_graphql::Result<TaskListSortStatus> {
        let viewer = ctx.viewer_id()?;
        let code = input.status_code.map(TaskListSortStatusCode::as_str);
        let row = repo::update_task_list_sort_status(ctx.db(), &viewer, &input.id, code)
            .await
            .gql()?;
        Ok(TaskListSortStatus(row))
    }

    async fn create_activity_type(
        &self,
        ctx: &Context<'_>,
        input: CreateActivityTypeInput,
    ) -> async_graphql::Result<ActivityType> {
        let viewer = ctx.viewer_id()?;
        Ok(ActivityType(
            repo::create_activity_type(ctx.db(), &viewer, input.name, input.type_code.as_str())
                .await
                .gql()?,
        ))
    }

    async fn update_activity_type(
        &self,
        ctx: &Context<'_>,
        input: UpdateActivityTypeInput,
    ) -> async_graphql::Result<ActivityType> {
        let viewer = ctx.viewer_id()?;
        let code = input.type_code.map(ActivityTypeCode::as_str);
        Ok(ActivityType(
            repo::update_activity_type(ctx.db(), &viewer, &input.id, code)
                .await
                .gql()?,
        ))
    }
}

#[derive(Default)]
pub struct LookupsSubscription;

#[Subscription]
impl LookupsSubscription {
    async fn color_updated(
        &self,
        ctx: &Context<'_>,
        id: ID,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = Color> + use<>> {
        ctx.viewer_id()?;
        Ok(
            subscribe::<models::Color>(ctx.bus(), "colorUpdated", Scope::Key(&id), request_id)
                .map(Color),
        )
    }

    async fn icon_updated(
        &self,
        ctx: &Context<'_>,
        id: ID,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = Icon> + use<>> {
        ctx.viewer_id()?;
        Ok(
            subscribe::<models::Icon>(ctx.bus(), "iconUpdated", Scope::Key(&id), request_id)
                .map(Icon),
        )
    }

    async fn project_base_color_updated(
        &self,
        ctx: &Context<'_>,
        id: ID,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = ProjectBaseColor> + use<>> {
        ctx.viewer_id()?;
        Ok(subscribe::<models::ProjectBaseColor>(
            ctx.bus(),
            "projectBaseColorUpdated",
            Scope::Key(&id),
            request_id,
        )
        .map(ProjectBaseColor))
    }

    async fn project_light_color_updated(
        &self,
        ctx: &Context<'_>,
        id: ID,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = ProjectLightColor> + use<>> {
        ctx.viewer_id()?;
        Ok(subscribe::<models::ProjectLightColor>(
            ctx.bus(),
            "projectLightColorUpdated",
            Scope::Key(&id),
            request_id,
        )
        .map(ProjectLightColor))
    }

    async fn project_icon_updated(
        &self,
        ctx: &Context<'_>,
        id: ID,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = ProjectIcon> + use<>> {
        ctx.viewer_id()?;
        Ok(subscribe::<models::ProjectIcon>(
            ctx.bus(),
            "projectIconUpdated",
            Scope::Key(&id),
            request_id,
        )
        .map(ProjectIcon))
    }
}
