//! Project sections (`project_task_section`). Subscribers filter on the
//! workspace id given in the mutation input.

use async_graphql::{Context, ID, InputObject, Object, SimpleObject, Subscription};
use futures::{Stream, StreamExt};
use planio_core::{
    models,
    repo::{
        sections::{project_task_section as repo, project_workspace},
        util,
    },
};
use sqlx::{Postgres, QueryBuilder};

use super::{member_of, opt};
use crate::{
    context::{CtxExt, GqlResult},
    filter::SqlFilter,
    generated::{
        objects::{ProjectTask, ProjectTaskSection},
        where_inputs::ProjectTaskSectionWhereInput,
    },
    scalars::Time,
    subscription::{Scope, subscribe},
};

fn ids(v: Vec<String>) -> Vec<ID> {
    v.into_iter().map(ID).collect()
}

fn strs(v: &[ID]) -> Vec<String> {
    v.iter().map(|i| i.to_string()).collect()
}

#[derive(InputObject)]
pub struct CreateProjectTaskSectionInput {
    pub project_id: ID,
    pub request_id: String,
    pub workspace_id: ID,
}

#[derive(InputObject)]
pub struct UpdateProjectTaskSectionInput {
    pub id: ID,
    pub project_id: Option<ID>,
    pub name: Option<String>,
    pub request_id: String,
    pub workspace_id: ID,
}

#[derive(InputObject)]
pub struct DeleteProjectTaskSectionInput {
    pub id: ID,
    pub workspace_id: ID,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct DeleteProjectTaskSectionAndKeepTasksInput {
    pub id: ID,
    pub workspace_id: ID,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct DeleteProjectTaskSectionAndDeleteTasksInput {
    pub id: ID,
    pub workspace_id: ID,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct UndeleteProjectTaskSectionAndKeepTasksInput {
    pub name: String,
    pub created_at: Time,
    pub updated_at: Time,
    pub project_id: ID,
    pub kept_project_task_ids: Vec<ID>,
    pub workspace_id: ID,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct UndeleteProjectTaskSectionAndDeleteTasksInput {
    pub name: String,
    pub created_at: Time,
    pub updated_at: Time,
    pub project_id: ID,
    /// Not used: the trash is looked up by task id.
    pub deleted_project_task_ids: Vec<ID>,
    pub deleted_task_ids: Vec<ID>,
    pub workspace_id: ID,
    pub request_id: String,
}

#[derive(SimpleObject)]
pub struct DeleteProjectTaskSectionAndKeepTasksPayload {
    pub project_task_section: ProjectTaskSection,
    pub kept_project_task_section: ProjectTaskSection,
    pub project_task_ids: Vec<ID>,
}

impl From<repo::DeletedAndKeptTasks> for DeleteProjectTaskSectionAndKeepTasksPayload {
    fn from(p: repo::DeletedAndKeptTasks) -> Self {
        Self {
            project_task_section: p.project_task_section.into(),
            kept_project_task_section: p.kept_project_task_section.into(),
            project_task_ids: ids(p.project_task_ids),
        }
    }
}

#[derive(SimpleObject)]
pub struct DeleteProjectTaskSectionAndDeleteTasksPayload {
    pub project_task_section: ProjectTaskSection,
    pub project_task_ids: Vec<ID>,
    pub task_ids: Vec<ID>,
}

impl From<repo::DeletedAndDeletedTasks> for DeleteProjectTaskSectionAndDeleteTasksPayload {
    fn from(p: repo::DeletedAndDeletedTasks) -> Self {
        Self {
            project_task_section: p.project_task_section.into(),
            project_task_ids: ids(p.project_task_ids),
            task_ids: ids(p.task_ids),
        }
    }
}

#[derive(SimpleObject)]
pub struct UndeleteProjectTaskSectionAndKeepTasksPayload {
    pub project_task_section: ProjectTaskSection,
    pub project_task_ids: Vec<ID>,
}

impl From<repo::UndeletedAndKeptTasks> for UndeleteProjectTaskSectionAndKeepTasksPayload {
    fn from(p: repo::UndeletedAndKeptTasks) -> Self {
        Self {
            project_task_section: p.project_task_section.into(),
            project_task_ids: ids(p.project_task_ids),
        }
    }
}

#[derive(SimpleObject)]
pub struct UndeleteProjectTaskSectionAndDeleteTasksPayload {
    pub project_task_section: ProjectTaskSection,
    pub project_tasks: Vec<ProjectTask>,
}

impl From<repo::UndeletedAndDeletedTasks> for UndeleteProjectTaskSectionAndDeleteTasksPayload {
    fn from(p: repo::UndeletedAndDeletedTasks) -> Self {
        Self {
            project_task_section: p.project_task_section.into(),
            project_tasks: p.project_tasks.into_iter().map(ProjectTask).collect(),
        }
    }
}

/// The viewer must belong to the project's workspace and to the input's.
async fn authorize_project(
    ctx: &Context<'_>,
    project_id: &str,
    input_workspace: &str,
) -> async_graphql::Result<()> {
    ctx.viewer_id()?;
    let ws = project_workspace(ctx.db(), project_id).await.gql()?;
    let viewer = member_of(ctx, &[&ws, input_workspace]).await?;
    planio_core::repo::planning::ensure_project_writable(ctx.db(), &viewer, project_id)
        .await
        .gql()?;
    Ok(())
}

async fn authorize_section(
    ctx: &Context<'_>,
    id: &str,
    input_workspace: &str,
) -> async_graphql::Result<()> {
    ctx.viewer_id()?;
    let row: models::ProjectTaskSection = util::find(ctx.db(), id).await.gql()?;
    authorize_project(ctx, &row.project_id, input_workspace).await
}

#[derive(Default)]
pub struct ProjectTaskSectionQuery;

#[Object]
impl ProjectTaskSectionQuery {
    /// Sections of the project the task belongs to.
    async fn project_task_sections_by_task_id(
        &self,
        ctx: &Context<'_>,
        task_id: ID,
        #[graphql(name = "where")] filter: Option<ProjectTaskSectionWhereInput>,
    ) -> async_graphql::Result<Vec<ProjectTaskSection>> {
        ctx.viewer_id()?;
        let Some(project_id) = repo::project_of_task(ctx.db(), &task_id).await.gql()? else {
            return Ok(vec![]);
        };
        let ws = project_workspace(ctx.db(), &project_id).await.gql()?;
        let viewer = member_of(ctx, &[&ws]).await?;
        if !planio_core::repo::planning::project_visible(ctx.db(), &viewer, &project_id)
            .await
            .gql()?
        {
            return Ok(vec![]);
        }
        let mut qb = QueryBuilder::<Postgres>::new(
            r#"SELECT t.* FROM "project_task_sections" t WHERE t."project_id" = "#,
        );
        qb.push_bind(project_id);
        if let Some(w) = &filter {
            qb.push(" AND ");
            w.push_sql(&mut qb, "t", &viewer);
        }
        // The sections' manual order (the section picker lists them like the board).
        qb.push(r#" ORDER BY t."position", t."created_at", t."id""#);
        let rows: Vec<models::ProjectTaskSection> =
            qb.build_query_as().fetch_all(ctx.db()).await.gql()?;
        Ok(rows.into_iter().map(ProjectTaskSection).collect())
    }
}

#[derive(Default)]
pub struct ProjectTaskSectionMutation;

#[Object]
impl ProjectTaskSectionMutation {
    async fn create_project_task_section(
        &self,
        ctx: &Context<'_>,
        input: CreateProjectTaskSectionInput,
    ) -> async_graphql::Result<ProjectTaskSection> {
        authorize_project(ctx, &input.project_id, &input.workspace_id).await?;
        let p = repo::create(ctx.db(), &input.project_id).await.gql()?;
        ctx.bus().emit(
            "projectTaskSectionCreated",
            &input.workspace_id,
            &input.request_id,
            "",
            &p,
        );
        Ok(p.into())
    }

    async fn update_project_task_section(
        &self,
        ctx: &Context<'_>,
        input: UpdateProjectTaskSectionInput,
    ) -> async_graphql::Result<ProjectTaskSection> {
        authorize_section(ctx, &input.id, &input.workspace_id).await?;
        if let Some(project_id) = &input.project_id {
            authorize_project(ctx, project_id, &input.workspace_id).await?;
        }
        let p = repo::update(
            ctx.db(),
            &input.id,
            input.name.as_deref(),
            opt(&input.project_id),
        )
        .await
        .gql()?;
        ctx.bus().emit(
            "projectTaskSectionUpdated",
            &input.workspace_id,
            &input.request_id,
            "",
            &p,
        );
        Ok(p.into())
    }

    async fn delete_project_task_section(
        &self,
        ctx: &Context<'_>,
        input: DeleteProjectTaskSectionInput,
    ) -> async_graphql::Result<ProjectTaskSection> {
        authorize_section(ctx, &input.id, &input.workspace_id).await?;
        let p = repo::delete(ctx.db(), &input.id).await.gql()?;
        ctx.bus().emit(
            "projectTaskSectionDeleted",
            &input.workspace_id,
            &input.request_id,
            "",
            &p,
        );
        Ok(p.into())
    }

    async fn delete_project_task_section_and_keep_tasks(
        &self,
        ctx: &Context<'_>,
        input: DeleteProjectTaskSectionAndKeepTasksInput,
    ) -> async_graphql::Result<DeleteProjectTaskSectionAndKeepTasksPayload> {
        authorize_section(ctx, &input.id, &input.workspace_id).await?;
        let p = repo::delete_and_keep_tasks(ctx.db(), &input.id)
            .await
            .gql()?;
        ctx.bus().emit(
            "projectTaskSectionDeletedAndKeepTasks",
            &input.workspace_id,
            &input.request_id,
            "",
            &p,
        );
        Ok(p.into())
    }

    async fn delete_project_task_section_and_delete_tasks(
        &self,
        ctx: &Context<'_>,
        input: DeleteProjectTaskSectionAndDeleteTasksInput,
    ) -> async_graphql::Result<DeleteProjectTaskSectionAndDeleteTasksPayload> {
        authorize_section(ctx, &input.id, &input.workspace_id).await?;
        let p = repo::delete_and_delete_tasks(ctx.db(), &input.id, &input.workspace_id)
            .await
            .gql()?;
        ctx.bus().emit(
            "projectTaskSectionDeletedAndDeleteTasks",
            &input.workspace_id,
            &input.request_id,
            "",
            &p,
        );
        Ok(p.into())
    }

    async fn undelete_project_task_section_and_keep_tasks(
        &self,
        ctx: &Context<'_>,
        input: UndeleteProjectTaskSectionAndKeepTasksInput,
    ) -> async_graphql::Result<UndeleteProjectTaskSectionAndKeepTasksPayload> {
        authorize_project(ctx, &input.project_id, &input.workspace_id).await?;
        let restore = repo::Restore {
            name: input.name,
            created_at: input.created_at.0,
            updated_at: input.updated_at.0,
            project_id: input.project_id.to_string(),
        };
        let p =
            repo::undelete_and_keep_tasks(ctx.db(), &restore, &strs(&input.kept_project_task_ids))
                .await
                .gql()?;
        ctx.bus().emit(
            "projectTaskSectionUndeletedAndKeepTasks",
            &input.workspace_id,
            &input.request_id,
            "",
            &p,
        );
        Ok(p.into())
    }

    async fn undelete_project_task_section_and_delete_tasks(
        &self,
        ctx: &Context<'_>,
        input: UndeleteProjectTaskSectionAndDeleteTasksInput,
    ) -> async_graphql::Result<UndeleteProjectTaskSectionAndDeleteTasksPayload> {
        authorize_project(ctx, &input.project_id, &input.workspace_id).await?;
        let restore = repo::Restore {
            name: input.name,
            created_at: input.created_at.0,
            updated_at: input.updated_at.0,
            project_id: input.project_id.to_string(),
        };
        let p = repo::undelete_and_delete_tasks(ctx.db(), &restore, &strs(&input.deleted_task_ids))
            .await
            .gql()?;
        ctx.bus().emit(
            "projectTaskSectionUndeletedAndDeleteTasks",
            &input.workspace_id,
            &input.request_id,
            "",
            &p,
        );
        Ok(p.into())
    }
}

#[derive(Default)]
pub struct ProjectTaskSectionSubscription;

async fn listen<T>(
    ctx: &Context<'_>,
    topic: &'static str,
    workspace_id: &ID,
    request_id: String,
) -> async_graphql::Result<impl Stream<Item = T> + Send + 'static + use<T>>
where
    T: serde::de::DeserializeOwned + Send + 'static,
{
    member_of(ctx, &[workspace_id]).await?;
    Ok(subscribe::<T>(
        ctx.bus(),
        topic,
        Scope::Workspace(workspace_id),
        request_id,
    ))
}

#[Subscription]
impl ProjectTaskSectionSubscription {
    async fn project_task_section_updated(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = ProjectTaskSection> + use<>> {
        let s = listen::<models::ProjectTaskSection>(
            ctx,
            "projectTaskSectionUpdated",
            &workspace_id,
            request_id,
        );
        Ok(s.await?.map(ProjectTaskSection))
    }

    async fn project_task_section_created(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = ProjectTaskSection> + use<>> {
        let s = listen::<models::ProjectTaskSection>(
            ctx,
            "projectTaskSectionCreated",
            &workspace_id,
            request_id,
        );
        Ok(s.await?.map(ProjectTaskSection))
    }

    async fn project_task_section_deleted(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = ProjectTaskSection> + use<>> {
        let s = listen::<models::ProjectTaskSection>(
            ctx,
            "projectTaskSectionDeleted",
            &workspace_id,
            request_id,
        );
        Ok(s.await?.map(ProjectTaskSection))
    }

    async fn project_task_section_deleted_and_keep_tasks(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
        request_id: String,
    ) -> async_graphql::Result<
        impl Stream<Item = DeleteProjectTaskSectionAndKeepTasksPayload> + use<>,
    > {
        let s = listen::<repo::DeletedAndKeptTasks>(
            ctx,
            "projectTaskSectionDeletedAndKeepTasks",
            &workspace_id,
            request_id,
        );
        Ok(s.await?.map(Into::into))
    }

    async fn project_task_section_deleted_and_delete_tasks(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
        request_id: String,
    ) -> async_graphql::Result<
        impl Stream<Item = DeleteProjectTaskSectionAndDeleteTasksPayload> + use<>,
    > {
        let s = listen::<repo::DeletedAndDeletedTasks>(
            ctx,
            "projectTaskSectionDeletedAndDeleteTasks",
            &workspace_id,
            request_id,
        );
        Ok(s.await?.map(Into::into))
    }

    async fn project_task_section_undeleted_and_keep_tasks(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
        request_id: String,
    ) -> async_graphql::Result<
        impl Stream<Item = UndeleteProjectTaskSectionAndKeepTasksPayload> + use<>,
    > {
        let s = listen::<repo::UndeletedAndKeptTasks>(
            ctx,
            "projectTaskSectionUndeletedAndKeepTasks",
            &workspace_id,
            request_id,
        );
        Ok(s.await?.map(Into::into))
    }

    async fn project_task_section_undeleted_and_delete_tasks(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
        request_id: String,
    ) -> async_graphql::Result<
        impl Stream<Item = UndeleteProjectTaskSectionAndDeleteTasksPayload> + use<>,
    > {
        let s = listen::<repo::UndeletedAndDeletedTasks>(
            ctx,
            "projectTaskSectionUndeletedAndDeleteTasks",
            &workspace_id,
            request_id,
        );
        Ok(s.await?.map(Into::into))
    }
}
