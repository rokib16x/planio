//! My Tasks sections (`teammate_task_section`). Subscribers filter on
//! teammate + workspace, since a teammate's My Tasks sections are private to
//! them; the event scope is `"{workspaceId}:{teammateId}"`.

use async_graphql::{Context, ID, InputObject, Object, SimpleObject, Subscription};
use futures::{Stream, StreamExt};
use planio_core::{
    models,
    repo::{sections::teammate_task_section as repo, util},
};

use super::{member_of, opt};
use crate::{
    context::{CtxExt, GqlResult},
    generated::objects::{TeammateTask, TeammateTaskSection},
    scalars::Time,
    subscription::{Scope, subscribe},
};

pub(crate) fn key(workspace_id: &str, teammate_id: &str) -> String {
    format!("{workspace_id}:{teammate_id}")
}

fn ids(v: Vec<String>) -> Vec<ID> {
    v.into_iter().map(ID).collect()
}

fn strs(v: &[ID]) -> Vec<String> {
    v.iter().map(|i| i.to_string()).collect()
}

#[derive(InputObject)]
pub struct CreateTeammateTaskSectionInput {
    pub workspace_id: ID,
    pub teammate_id: ID,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct UpdateTeammateTaskSectionInput {
    pub id: ID,
    pub workspace_id: Option<ID>,
    pub teammate_id: Option<ID>,
    pub name: Option<String>,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct DeleteTeammateTaskSectionInput {
    pub id: ID,
    pub workspace_id: ID,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct DeleteTeammateTaskSectionAndKeepTasksInput {
    pub id: ID,
    pub workspace_id: ID,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct DeleteTeammateTaskSectionAndDeleteTasksInput {
    pub id: ID,
    pub workspace_id: ID,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct UndeleteTeammateTaskSectionAndKeepTasksInput {
    pub name: String,
    pub created_at: Time,
    pub updated_at: Time,
    pub teammate_id: ID,
    pub kept_teammate_task_ids: Vec<ID>,
    pub workspace_id: ID,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct UndeleteTeammateTaskSectionAndDeleteTasksInput {
    pub name: String,
    pub created_at: Time,
    pub updated_at: Time,
    pub teammate_id: ID,
    pub workspace_id: ID,
    /// Not used: the trash is looked up by task id.
    pub deleted_teammate_task_ids: Vec<ID>,
    pub deleted_task_ids: Vec<ID>,
    pub request_id: String,
}

#[derive(SimpleObject)]
pub struct DeleteTeammateTaskSectionAndKeepTasksPayload {
    pub teammate_task_section: TeammateTaskSection,
    pub kept_teammate_task_section: TeammateTaskSection,
    pub teammate_task_ids: Vec<ID>,
}

impl From<repo::DeletedAndKeptTasks> for DeleteTeammateTaskSectionAndKeepTasksPayload {
    fn from(p: repo::DeletedAndKeptTasks) -> Self {
        Self {
            teammate_task_section: p.teammate_task_section.into(),
            kept_teammate_task_section: p.kept_teammate_task_section.into(),
            teammate_task_ids: ids(p.teammate_task_ids),
        }
    }
}

#[derive(SimpleObject)]
pub struct DeleteTeammateTaskSectionAndDeleteTasksPayload {
    pub teammate_task_section: TeammateTaskSection,
    pub teammate_task_ids: Vec<ID>,
    pub task_ids: Vec<ID>,
}

impl From<repo::DeletedAndDeletedTasks> for DeleteTeammateTaskSectionAndDeleteTasksPayload {
    fn from(p: repo::DeletedAndDeletedTasks) -> Self {
        Self {
            teammate_task_section: p.teammate_task_section.into(),
            teammate_task_ids: ids(p.teammate_task_ids),
            task_ids: ids(p.task_ids),
        }
    }
}

#[derive(SimpleObject)]
pub struct UndeleteTeammateTaskSectionAndKeepTasksPayload {
    pub teammate_task_section: TeammateTaskSection,
    pub teammate_task_ids: Vec<ID>,
}

impl From<repo::UndeletedAndKeptTasks> for UndeleteTeammateTaskSectionAndKeepTasksPayload {
    fn from(p: repo::UndeletedAndKeptTasks) -> Self {
        Self {
            teammate_task_section: p.teammate_task_section.into(),
            teammate_task_ids: ids(p.teammate_task_ids),
        }
    }
}

#[derive(SimpleObject)]
pub struct UndeleteTeammateTaskSectionAndDeleteTasksPayload {
    pub teammate_task_section: TeammateTaskSection,
    pub teammate_tasks: Vec<TeammateTask>,
}

impl From<repo::UndeletedAndDeletedTasks> for UndeleteTeammateTaskSectionAndDeleteTasksPayload {
    fn from(p: repo::UndeletedAndDeletedTasks) -> Self {
        Self {
            teammate_task_section: p.teammate_task_section.into(),
            teammate_tasks: p.teammate_tasks.into_iter().map(TeammateTask).collect(),
        }
    }
}

/// Load a section and check the viewer belongs to its workspace and to the
/// workspace named in the input.
async fn authorize(
    ctx: &Context<'_>,
    id: &ID,
    input_workspace: Option<&ID>,
) -> async_graphql::Result<models::TeammateTaskSection> {
    ctx.viewer_id()?;
    let row: models::TeammateTaskSection = util::find(ctx.db(), id).await.gql()?;
    let mut ws = vec![row.workspace_id.as_str()];
    if let Some(w) = input_workspace {
        ws.push(w.as_str());
    }
    member_of(ctx, &ws).await?;
    Ok(row)
}

#[derive(Default)]
pub struct TeammateTaskSectionMutation;

#[Object]
impl TeammateTaskSectionMutation {
    async fn create_teammate_task_section(
        &self,
        ctx: &Context<'_>,
        input: CreateTeammateTaskSectionInput,
    ) -> async_graphql::Result<TeammateTaskSection> {
        member_of(ctx, &[&input.workspace_id]).await?;
        let t = repo::create(ctx.db(), &input.teammate_id, &input.workspace_id)
            .await
            .gql()?;
        ctx.bus().emit(
            "teammateTaskSectionCreated",
            &t.workspace_id,
            &input.request_id,
            &key(&t.workspace_id, &t.teammate_id),
            &t,
        );
        Ok(t.into())
    }

    async fn update_teammate_task_section(
        &self,
        ctx: &Context<'_>,
        input: UpdateTeammateTaskSectionInput,
    ) -> async_graphql::Result<TeammateTaskSection> {
        authorize(ctx, &input.id, input.workspace_id.as_ref()).await?;
        let t = repo::update(
            ctx.db(),
            &input.id,
            input.name.as_deref(),
            opt(&input.teammate_id),
            opt(&input.workspace_id),
        )
        .await
        .gql()?;
        // Routed on the input's workspace id when given.
        let ws = opt(&input.workspace_id).unwrap_or(&t.workspace_id);
        ctx.bus().emit(
            "teammateTaskSectionUpdated",
            ws,
            &input.request_id,
            &key(ws, &t.teammate_id),
            &t,
        );
        Ok(t.into())
    }

    async fn delete_teammate_task_section(
        &self,
        ctx: &Context<'_>,
        input: DeleteTeammateTaskSectionInput,
    ) -> async_graphql::Result<TeammateTaskSection> {
        authorize(ctx, &input.id, Some(&input.workspace_id)).await?;
        let t = repo::delete(ctx.db(), &input.id).await.gql()?;
        ctx.bus().emit(
            "teammateTaskSectionDeleted",
            &t.workspace_id,
            &input.request_id,
            &key(&t.workspace_id, &t.teammate_id),
            &t,
        );
        Ok(t.into())
    }

    async fn delete_teammate_task_section_and_keep_tasks(
        &self,
        ctx: &Context<'_>,
        input: DeleteTeammateTaskSectionAndKeepTasksInput,
    ) -> async_graphql::Result<DeleteTeammateTaskSectionAndKeepTasksPayload> {
        authorize(ctx, &input.id, Some(&input.workspace_id)).await?;
        let p = repo::delete_and_keep_tasks(ctx.db(), &input.id)
            .await
            .gql()?;
        let s = &p.teammate_task_section;
        ctx.bus().emit(
            "teammateTaskSectionDeletedAndKeepTasks",
            &s.workspace_id,
            &input.request_id,
            &key(&s.workspace_id, &s.teammate_id),
            &p,
        );
        Ok(p.into())
    }

    async fn delete_teammate_task_section_and_delete_tasks(
        &self,
        ctx: &Context<'_>,
        input: DeleteTeammateTaskSectionAndDeleteTasksInput,
    ) -> async_graphql::Result<DeleteTeammateTaskSectionAndDeleteTasksPayload> {
        authorize(ctx, &input.id, Some(&input.workspace_id)).await?;
        let p = repo::delete_and_delete_tasks(ctx.db(), &input.id, &input.workspace_id)
            .await
            .gql()?;
        let s = &p.teammate_task_section;
        ctx.bus().emit(
            "teammateTaskSectionDeletedAndDeleteTasks",
            &s.workspace_id,
            &input.request_id,
            &key(&s.workspace_id, &s.teammate_id),
            &p,
        );
        Ok(p.into())
    }

    async fn undelete_teammate_task_section_and_keep_tasks(
        &self,
        ctx: &Context<'_>,
        input: UndeleteTeammateTaskSectionAndKeepTasksInput,
    ) -> async_graphql::Result<UndeleteTeammateTaskSectionAndKeepTasksPayload> {
        member_of(ctx, &[&input.workspace_id]).await?;
        let restore = repo::Restore {
            name: input.name,
            created_at: input.created_at.0,
            updated_at: input.updated_at.0,
            teammate_id: input.teammate_id.to_string(),
            workspace_id: input.workspace_id.to_string(),
        };
        let p =
            repo::undelete_and_keep_tasks(ctx.db(), &restore, &strs(&input.kept_teammate_task_ids))
                .await
                .gql()?;
        ctx.bus().emit(
            "teammateTaskSectionUndeletedAndKeepTasks",
            &input.workspace_id,
            &input.request_id,
            &key(&input.workspace_id, &input.teammate_id),
            &p,
        );
        Ok(p.into())
    }

    async fn undelete_teammate_task_section_and_delete_tasks(
        &self,
        ctx: &Context<'_>,
        input: UndeleteTeammateTaskSectionAndDeleteTasksInput,
    ) -> async_graphql::Result<UndeleteTeammateTaskSectionAndDeleteTasksPayload> {
        member_of(ctx, &[&input.workspace_id]).await?;
        let restore = repo::Restore {
            name: input.name,
            created_at: input.created_at.0,
            updated_at: input.updated_at.0,
            teammate_id: input.teammate_id.to_string(),
            workspace_id: input.workspace_id.to_string(),
        };
        let p = repo::undelete_and_delete_tasks(ctx.db(), &restore, &strs(&input.deleted_task_ids))
            .await
            .gql()?;
        ctx.bus().emit(
            "teammateTaskSectionUndeletedAndDeleteTasks",
            &input.workspace_id,
            &input.request_id,
            &key(&input.workspace_id, &input.teammate_id),
            &p,
        );
        Ok(p.into())
    }
}

#[derive(Default)]
pub struct TeammateTaskSectionSubscription;

/// Subscribe to a teammate's section events in a workspace.
async fn listen<T>(
    ctx: &Context<'_>,
    topic: &'static str,
    teammate_id: &ID,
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
        Scope::Key(&key(workspace_id, teammate_id)),
        request_id,
    ))
}

#[Subscription]
impl TeammateTaskSectionSubscription {
    async fn teammate_task_section_updated(
        &self,
        ctx: &Context<'_>,
        teammate_id: ID,
        workspace_id: ID,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = TeammateTaskSection> + use<>> {
        let s = listen::<models::TeammateTaskSection>(
            ctx,
            "teammateTaskSectionUpdated",
            &teammate_id,
            &workspace_id,
            request_id,
        );
        Ok(s.await?.map(TeammateTaskSection))
    }

    async fn teammate_task_section_created(
        &self,
        ctx: &Context<'_>,
        teammate_id: ID,
        workspace_id: ID,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = TeammateTaskSection> + use<>> {
        let s = listen::<models::TeammateTaskSection>(
            ctx,
            "teammateTaskSectionCreated",
            &teammate_id,
            &workspace_id,
            request_id,
        );
        Ok(s.await?.map(TeammateTaskSection))
    }

    async fn teammate_task_section_deleted(
        &self,
        ctx: &Context<'_>,
        teammate_id: ID,
        workspace_id: ID,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = TeammateTaskSection> + use<>> {
        let s = listen::<models::TeammateTaskSection>(
            ctx,
            "teammateTaskSectionDeleted",
            &teammate_id,
            &workspace_id,
            request_id,
        );
        Ok(s.await?.map(TeammateTaskSection))
    }

    async fn teammate_task_section_deleted_and_keep_tasks(
        &self,
        ctx: &Context<'_>,
        teammate_id: ID,
        workspace_id: ID,
        request_id: String,
    ) -> async_graphql::Result<
        impl Stream<Item = DeleteTeammateTaskSectionAndKeepTasksPayload> + use<>,
    > {
        let s = listen::<repo::DeletedAndKeptTasks>(
            ctx,
            "teammateTaskSectionDeletedAndKeepTasks",
            &teammate_id,
            &workspace_id,
            request_id,
        );
        Ok(s.await?.map(Into::into))
    }

    async fn teammate_task_section_deleted_and_delete_tasks(
        &self,
        ctx: &Context<'_>,
        teammate_id: ID,
        workspace_id: ID,
        request_id: String,
    ) -> async_graphql::Result<
        impl Stream<Item = DeleteTeammateTaskSectionAndDeleteTasksPayload> + use<>,
    > {
        let s = listen::<repo::DeletedAndDeletedTasks>(
            ctx,
            "teammateTaskSectionDeletedAndDeleteTasks",
            &teammate_id,
            &workspace_id,
            request_id,
        );
        Ok(s.await?.map(Into::into))
    }

    async fn teammate_task_section_undeleted_and_keep_tasks(
        &self,
        ctx: &Context<'_>,
        teammate_id: ID,
        workspace_id: ID,
        request_id: String,
    ) -> async_graphql::Result<
        impl Stream<Item = UndeleteTeammateTaskSectionAndKeepTasksPayload> + use<>,
    > {
        let s = listen::<repo::UndeletedAndKeptTasks>(
            ctx,
            "teammateTaskSectionUndeletedAndKeepTasks",
            &teammate_id,
            &workspace_id,
            request_id,
        );
        Ok(s.await?.map(Into::into))
    }

    async fn teammate_task_section_undeleted_and_delete_tasks(
        &self,
        ctx: &Context<'_>,
        teammate_id: ID,
        workspace_id: ID,
        request_id: String,
    ) -> async_graphql::Result<
        impl Stream<Item = UndeleteTeammateTaskSectionAndDeleteTasksPayload> + use<>,
    > {
        let s = listen::<repo::UndeletedAndDeletedTasks>(
            ctx,
            "teammateTaskSectionUndeletedAndDeleteTasks",
            &teammate_id,
            &workspace_id,
            request_id,
        );
        Ok(s.await?.map(Into::into))
    }
}
