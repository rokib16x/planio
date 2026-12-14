//! Goals (`planio_core::repo::collab::goals`).

use async_graphql::{Context, ID, InputObject, MaybeUndefined, Object, Subscription};
use futures::{Stream, StreamExt};
use planio_core::repo::collab::{goals as repo, roles::Role};

use super::{
    events::{GOAL_CHANGED, GoalBus},
    portfolios::maybe,
    types::{Goal, GoalEvent, GoalUpdate},
};
use crate::{
    context::{CtxExt, GqlResult},
    scalars::Time,
    subscription::{Scope, subscribe},
};

#[derive(InputObject)]
pub struct CreateGoalInput {
    pub workspace_id: ID,
    pub name: String,
    pub description: Option<String>,
    pub parent_goal_id: Option<ID>,
    /// Defaults to the creator.
    pub owner_id: Option<ID>,
    pub time_period: Option<String>,
    pub due_date: Option<Time>,
    pub status: Option<String>,
    pub progress_source: Option<String>,
    pub manual_progress: Option<f64>,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct UpdateGoalInput {
    pub id: ID,
    pub name: Option<String>,
    pub description: Option<String>,
    /// `null` makes it a top-level goal.
    pub parent_goal_id: MaybeUndefined<ID>,
    pub owner_id: MaybeUndefined<ID>,
    pub time_period: Option<String>,
    pub due_date: MaybeUndefined<Time>,
    pub status: Option<String>,
    pub progress_source: Option<String>,
    pub manual_progress: Option<f64>,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct DeleteGoalInput {
    pub id: ID,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct GoalLinkInput {
    pub goal_id: ID,
    /// Exactly one of `projectId` / `taskId`.
    pub project_id: Option<ID>,
    pub task_id: Option<ID>,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct CreateGoalUpdateInput {
    pub goal_id: ID,
    /// A status update (also sets the goal's status); null for a comment.
    pub status: Option<String>,
    pub body: String,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct DeleteGoalUpdateInput {
    pub id: ID,
    pub request_id: String,
}

fn emit(ctx: &Context<'_>, request_id: &str, g: &repo::Goal, updates_changed: bool) {
    ctx.bus().emit(
        GOAL_CHANGED,
        &g.row.workspace_id,
        request_id,
        "",
        &GoalBus {
            id: g.row.id.clone(),
            deleted: false,
            updates_changed,
            goal: Some(g.clone()),
        },
    );
}

/// After a change, a parent's computed progress may change too: re-send the ancestors.
async fn emit_with_parents(ctx: &Context<'_>, viewer: &str, request_id: &str, g: &repo::Goal) {
    emit(ctx, request_id, g, false);
    let mut parent = g.row.parent_goal_id.clone();
    let mut hops = 0;
    while let Some(pid) = parent {
        hops += 1;
        if hops > 20 {
            break;
        }
        match repo::get(ctx.db(), viewer, &pid).await {
            Ok(p) => {
                emit(ctx, request_id, &p, false);
                parent = p.row.parent_goal_id.clone();
            }
            Err(_) => break,
        }
    }
}

#[derive(Default)]
pub struct GoalQuery;

#[Object]
impl GoalQuery {
    /// The workspace's goals with computed progress (members only).
    async fn goals(&self, ctx: &Context<'_>, workspace_id: ID) -> async_graphql::Result<Vec<Goal>> {
        let viewer = ctx.viewer_id()?;
        let rows = repo::list(ctx.db(), &viewer, &workspace_id).await.gql()?;
        Ok(rows.into_iter().map(Into::into).collect())
    }

    async fn goal(&self, ctx: &Context<'_>, id: ID) -> async_graphql::Result<Goal> {
        let viewer = ctx.viewer_id()?;
        Ok(repo::get(ctx.db(), &viewer, &id).await.gql()?.into())
    }

    /// Status updates and comments of a goal, oldest first.
    async fn goal_updates(
        &self,
        ctx: &Context<'_>,
        goal_id: ID,
    ) -> async_graphql::Result<Vec<GoalUpdate>> {
        let viewer = ctx.viewer_id()?;
        let rows = repo::updates(ctx.db(), &viewer, &goal_id).await.gql()?;
        Ok(rows.into_iter().map(Into::into).collect())
    }
}

#[derive(Default)]
pub struct GoalMutation;

#[Object]
impl GoalMutation {
    /// Members and up.
    async fn create_goal(
        &self,
        ctx: &Context<'_>,
        input: CreateGoalInput,
    ) -> async_graphql::Result<Goal> {
        let viewer = ctx.viewer_id()?;
        let g = repo::create(
            ctx.db(),
            &viewer,
            &input.workspace_id,
            repo::GoalInput {
                name: Some(input.name),
                description: input.description,
                parent_goal_id: input.parent_goal_id.map(|p| Some(p.0)),
                owner_id: input.owner_id.map(|o| Some(o.0)),
                time_period: input.time_period,
                due_date: input.due_date.map(|d| Some(d.0)),
                status: input.status,
                progress_source: input.progress_source,
                manual_progress: input.manual_progress,
            },
        )
        .await
        .gql()?;
        emit_with_parents(ctx, &viewer, &input.request_id, &g).await;
        Ok(g.into())
    }

    /// Admins, the goal's owner or its creator.
    async fn update_goal(
        &self,
        ctx: &Context<'_>,
        input: UpdateGoalInput,
    ) -> async_graphql::Result<Goal> {
        let viewer = ctx.viewer_id()?;
        let before = repo::get(ctx.db(), &viewer, &input.id).await.gql()?;
        let g = repo::update(
            ctx.db(),
            &viewer,
            &input.id,
            repo::GoalInput {
                name: input.name,
                description: input.description,
                parent_goal_id: maybe(input.parent_goal_id, |p| p.0),
                owner_id: maybe(input.owner_id, |o| o.0),
                time_period: input.time_period,
                due_date: maybe(input.due_date, |d| d.0),
                status: input.status,
                progress_source: input.progress_source,
                manual_progress: input.manual_progress,
            },
        )
        .await
        .gql()?;
        emit_with_parents(ctx, &viewer, &input.request_id, &g).await;
        if before.row.parent_goal_id != g.row.parent_goal_id {
            emit_with_parents(ctx, &viewer, &input.request_id, &before).await;
        }
        Ok(g.into())
    }

    /// Deletes its sub-goals too.
    async fn delete_goal(
        &self,
        ctx: &Context<'_>,
        input: DeleteGoalInput,
    ) -> async_graphql::Result<ID> {
        let viewer = ctx.viewer_id()?;
        let before = repo::get(ctx.db(), &viewer, &input.id).await.gql()?;
        let ws = repo::delete(ctx.db(), &viewer, &input.id).await.gql()?;
        ctx.bus().emit(
            GOAL_CHANGED,
            &ws,
            &input.request_id,
            "",
            &GoalBus {
                id: input.id.to_string(),
                deleted: true,
                updates_changed: false,
                goal: None,
            },
        );
        if let Some(pid) = before.row.parent_goal_id
            && let Ok(p) = repo::get(ctx.db(), &viewer, &pid).await
        {
            emit_with_parents(ctx, &viewer, &input.request_id, &p).await;
        }
        Ok(input.id)
    }

    /// Link a project or a task (its completion can drive the progress).
    async fn link_goal(
        &self,
        ctx: &Context<'_>,
        input: GoalLinkInput,
    ) -> async_graphql::Result<Goal> {
        link(ctx, input, true).await
    }

    async fn unlink_goal(
        &self,
        ctx: &Context<'_>,
        input: GoalLinkInput,
    ) -> async_graphql::Result<Goal> {
        link(ctx, input, false).await
    }

    /// A comment (any member) or a status update (with edit rights).
    async fn create_goal_update(
        &self,
        ctx: &Context<'_>,
        input: CreateGoalUpdateInput,
    ) -> async_graphql::Result<GoalUpdate> {
        let viewer = ctx.viewer_id()?;
        let (u, _) = repo::add_update(ctx.db(), &viewer, &input.goal_id, input.status, &input.body)
            .await
            .gql()?;
        let g = repo::get(ctx.db(), &viewer, &input.goal_id).await.gql()?;
        emit(ctx, &input.request_id, &g, true);
        Ok(u.into())
    }

    /// Your own update, or any as an admin.
    async fn delete_goal_update(
        &self,
        ctx: &Context<'_>,
        input: DeleteGoalUpdateInput,
    ) -> async_graphql::Result<ID> {
        let viewer = ctx.viewer_id()?;
        let (goal_id, _) = repo::delete_update(ctx.db(), &viewer, &input.id)
            .await
            .gql()?;
        let g = repo::get(ctx.db(), &viewer, &goal_id).await.gql()?;
        emit(ctx, &input.request_id, &g, true);
        Ok(input.id)
    }
}

async fn link(ctx: &Context<'_>, input: GoalLinkInput, add: bool) -> async_graphql::Result<Goal> {
    let viewer = ctx.viewer_id()?;
    let g = match (&input.project_id, &input.task_id) {
        (Some(p), None) => repo::set_project(ctx.db(), &viewer, &input.goal_id, p, add).await,
        (None, Some(t)) => repo::set_task(ctx.db(), &viewer, &input.goal_id, t, add).await,
        _ => Err(planio_core::Error::Invalid(
            "give exactly one of projectId and taskId".into(),
        )),
    }
    .gql()?;
    emit_with_parents(ctx, &viewer, &input.request_id, &g).await;
    Ok(g.into())
}

#[derive(Default)]
pub struct GoalSubscription;

#[Subscription]
impl GoalSubscription {
    /// A goal of the workspace was created, changed or deleted, or its updates changed.
    async fn goal_changed(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = GoalEvent> + use<>> {
        let viewer = ctx.viewer_id()?;
        planio_core::repo::collab::require_role(ctx.db(), &viewer, &workspace_id, Role::Guest)
            .await
            .gql()?;
        // The payload was computed for the teammate who made the change; each
        // subscriber gets the goal as *they* see it (linked tasks and projects
        // they may not see are left out of its lists and its progress).
        let db = ctx.db().clone();
        Ok(subscribe::<GoalBus>(
            ctx.bus(),
            GOAL_CHANGED,
            Scope::Workspace(&workspace_id),
            request_id,
        )
        .then(move |mut ev| {
            let (db, viewer) = (db.clone(), viewer.clone());
            async move {
                if ev.goal.is_some() && !ev.deleted {
                    ev.goal = repo::get(&db, &viewer, &ev.id).await.ok();
                }
                ev
            }
        })
        .map(Into::into))
    }
}
