//! `teammate_task`: My Tasks rows, `tasksDueSoon`, and subscriptions filtered
//! by teammate + workspace (the event scope is `"{workspaceId}/{teammateId}"`).

use async_graphql::{Context, ID, InputObject, Object, Subscription};
use futures::{Stream, StreamExt};
use planio_core::{
    models,
    repo::{tasks as repo, util::ensure_member},
};

use crate::{
    context::{CtxExt, GqlResult},
    generated::objects::TeammateTask,
    subscription::{Scope, subscribe},
};

#[derive(InputObject)]
pub struct CreateTeammateTaskInput {
    pub teammate_id: ID,
    pub teammate_task_section_id: ID,
    pub workspace_id: ID,
    pub task_parent_id: Option<ID>,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct DeleteTeammateTaskInput {
    pub id: ID,
    pub task_id: ID,
    pub teammate_id: ID,
    pub workspace_id: ID,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct UpdateTeammateTaskInput {
    pub id: ID,
    pub task_id: Option<ID>,
    pub teammate_id: Option<ID>,
    pub teammate_task_section_id: Option<ID>,
    pub request_id: String,
    pub workspace_id: ID,
}

pub(crate) fn scope(workspace_id: &str, teammate_id: &str) -> String {
    format!("{workspace_id}/{teammate_id}")
}

/// The teammate task must exist and belong to `workspace_id`.
async fn ensure_in_workspace(
    ctx: &Context<'_>,
    id: &str,
    workspace_id: &str,
) -> async_graphql::Result<()> {
    let ws: Option<String> =
        sqlx::query_scalar("SELECT workspace_id FROM teammate_tasks WHERE id = $1")
            .bind(id)
            .fetch_optional(ctx.db())
            .await
            .gql()?;
    match ws {
        None => Err(crate::context::gql_error(planio_core::Error::NotFound(
            format!("teammate_tasks {id}"),
        ))),
        Some(w) if w == workspace_id => Ok(()),
        Some(_) => Err(crate::context::gql_error(planio_core::Error::Forbidden)),
    }
}

/// The teammate must be a member of the workspace and the section theirs in
/// it (security review).
async fn ensure_teammate_section(
    ctx: &Context<'_>,
    teammate_id: &str,
    section_id: &str,
    workspace_id: &str,
) -> async_graphql::Result<()> {
    ensure_member(ctx.db(), teammate_id, workspace_id)
        .await
        .gql()?;
    let ok: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM teammate_task_sections WHERE id = $1 AND teammate_id = $2 AND workspace_id = $3)",
    )
    .bind(section_id)
    .bind(teammate_id)
    .bind(workspace_id)
    .fetch_one(ctx.db())
    .await
    .gql()?;
    if ok {
        Ok(())
    } else {
        Err(crate::context::gql_error(planio_core::Error::Forbidden))
    }
}

#[derive(Default)]
pub struct TeammateTaskQuery;

#[Object]
impl TeammateTaskQuery {
    async fn tasks_due_soon(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
        teammate_id: ID,
    ) -> async_graphql::Result<Vec<TeammateTask>> {
        let viewer = ctx.viewer_id()?;
        ensure_member(ctx.db(), &viewer, &workspace_id)
            .await
            .gql()?;
        let rows = repo::tasks_due_soon(ctx.db(), &workspace_id, &teammate_id)
            .await
            .gql()?;
        Ok(rows.into_iter().map(TeammateTask).collect())
    }
}

#[derive(Default)]
pub struct TeammateTaskMutation;

#[Object]
impl TeammateTaskMutation {
    async fn create_teammate_task(
        &self,
        ctx: &Context<'_>,
        input: CreateTeammateTaskInput,
    ) -> async_graphql::Result<TeammateTask> {
        let viewer = ctx.viewer_id()?;
        let db = ctx.db();
        ensure_member(db, &viewer, &input.workspace_id)
            .await
            .gql()?;
        // For a member, in their section, under a parent the viewer may change.
        ensure_teammate_section(
            ctx,
            &input.teammate_id,
            &input.teammate_task_section_id,
            &input.workspace_id,
        )
        .await?;
        if let Some(parent) = &input.task_parent_id {
            planio_core::repo::tasks::ensure_task_access(db, &viewer, parent, &input.workspace_id)
                .await
                .gql()?;
        }
        let row = repo::create_teammate_task(
            db,
            &input.teammate_id,
            &input.teammate_task_section_id,
            &input.workspace_id,
            input.task_parent_id.as_ref().map(|v| v.as_str()),
        )
        .await
        .gql()?;
        ctx.bus().emit(
            "teammateTaskCreated",
            &row.workspace_id,
            &input.request_id,
            &scope(&row.workspace_id, &row.teammate_id),
            &row,
        );
        Ok(TeammateTask(row))
    }

    async fn update_teammate_task(
        &self,
        ctx: &Context<'_>,
        input: UpdateTeammateTaskInput,
    ) -> async_graphql::Result<TeammateTask> {
        let viewer = ctx.viewer_id()?;
        let db = ctx.db();
        ensure_member(db, &viewer, &input.workspace_id)
            .await
            .gql()?;
        ensure_in_workspace(ctx, &input.id, &input.workspace_id).await?;
        let (cur_task, cur_teammate, cur_section): (String, String, String) = sqlx::query_as(
            "SELECT task_id, teammate_id, teammate_task_section_id FROM teammate_tasks WHERE id = $1",
        )
        .bind(input.id.as_str())
        .fetch_one(db)
        .await
        .gql()?;
        if let Some(task_id) = input.task_id.as_ref().filter(|t| t.as_str() != cur_task) {
            planio_core::repo::tasks::ensure_task_access(db, &viewer, task_id, &input.workspace_id)
                .await
                .gql()?;
        }
        if input.teammate_id.is_some() || input.teammate_task_section_id.is_some() {
            ensure_teammate_section(
                ctx,
                input.teammate_id.as_deref().unwrap_or(&cur_teammate),
                input
                    .teammate_task_section_id
                    .as_deref()
                    .unwrap_or(&cur_section),
                &input.workspace_id,
            )
            .await?;
        }
        let row = repo::update_teammate_task(
            db,
            &input.id,
            input.task_id.as_ref().map(|v| v.as_str()),
            input.teammate_id.as_ref().map(|v| v.as_str()),
            input.teammate_task_section_id.as_ref().map(|v| v.as_str()),
            &input.workspace_id,
        )
        .await
        .gql()?;
        ctx.bus().emit(
            "teammateTaskUpdated",
            &row.workspace_id,
            &input.request_id,
            &scope(&row.workspace_id, &row.teammate_id),
            &row,
        );
        Ok(TeammateTask(row))
    }

    async fn delete_teammate_task(
        &self,
        ctx: &Context<'_>,
        input: DeleteTeammateTaskInput,
    ) -> async_graphql::Result<TeammateTask> {
        let viewer = ctx.viewer_id()?;
        let db = ctx.db();
        ensure_member(db, &viewer, &input.workspace_id)
            .await
            .gql()?;
        ensure_in_workspace(ctx, &input.id, &input.workspace_id).await?;
        let row = repo::delete_teammate_task(db, &input.id).await.gql()?;
        // Scoped to the input's teammate and workspace.
        ctx.bus().emit(
            "teammateTaskDeleted",
            &input.workspace_id,
            &input.request_id,
            &scope(&input.workspace_id, &input.teammate_id),
            &row,
        );
        Ok(TeammateTask(row))
    }
}

#[derive(Default)]
pub struct TeammateTaskSubscription;

impl TeammateTaskSubscription {
    async fn stream(
        ctx: &Context<'_>,
        topic: &'static str,
        teammate_id: &str,
        workspace_id: &str,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = TeammateTask> + use<>> {
        ensure_member(ctx.db(), &ctx.viewer_id()?, workspace_id)
            .await
            .gql()?;
        let key = scope(workspace_id, teammate_id);
        Ok(
            subscribe::<models::TeammateTask>(ctx.bus(), topic, Scope::Key(&key), request_id)
                .map(TeammateTask),
        )
    }
}

#[Subscription]
impl TeammateTaskSubscription {
    async fn teammate_task_updated(
        &self,
        ctx: &Context<'_>,
        teammate_id: ID,
        workspace_id: ID,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = TeammateTask> + use<>> {
        Self::stream(
            ctx,
            "teammateTaskUpdated",
            &teammate_id,
            &workspace_id,
            request_id,
        )
        .await
    }

    async fn teammate_task_created(
        &self,
        ctx: &Context<'_>,
        teammate_id: ID,
        workspace_id: ID,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = TeammateTask> + use<>> {
        Self::stream(
            ctx,
            "teammateTaskCreated",
            &teammate_id,
            &workspace_id,
            request_id,
        )
        .await
    }

    async fn teammate_task_deleted(
        &self,
        ctx: &Context<'_>,
        teammate_id: ID,
        workspace_id: ID,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = TeammateTask> + use<>> {
        Self::stream(
            ctx,
            "teammateTaskDeleted",
            &teammate_id,
            &workspace_id,
            request_id,
        )
        .await
    }
}
