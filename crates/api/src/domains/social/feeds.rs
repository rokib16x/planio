//! Task feed (comments). Planio notifies `taskFeedCreated`,
//! `taskFeedUpdated` and `taskFeedDeleted` subscribers of the input's
//! workspace (skipping the same `requestId`); `undeleteTaskFeed` notifies nobody.

use async_graphql::{Context, ID, InputObject, Object, SimpleObject, Subscription};
use futures::{Stream, StreamExt};
use planio_core::{
    models,
    repo::social::feeds::{self as repo, TaskFeedBundle},
};

use super::workspace_viewer;
use crate::{
    context::{CtxExt, GqlResult},
    generated::objects::{TaskFeed, TaskFeedLike, TaskFile},
    scalars::{Map, Time},
    subscription::{Scope, subscribe},
};

#[derive(InputObject)]
pub struct CreateTaskFeedInput {
    pub task_id: ID,
    pub teammate_id: ID,
    pub description: Map,
    pub request_id: String,
    pub workspace_id: ID,
}

#[derive(InputObject)]
pub struct UpdateTaskFeedInput {
    pub id: ID,
    pub task_id: Option<ID>,
    pub teammate_id: Option<ID>,
    pub description: Option<Map>,
    pub is_first: Option<bool>,
    pub is_pinned: Option<bool>,
    pub request_id: String,
    pub workspace_id: ID,
}

#[derive(InputObject)]
pub struct DeleteTaskFeedInput {
    pub id: ID,
    pub request_id: String,
    pub workspace_id: ID,
}

#[derive(InputObject)]
pub struct UndeleteTaskFeedInput {
    pub task_feed: UndeleteTaskFeedTaskFeedInput,
    pub task_feed_likes: Vec<UndeleteTaskFeedTaskFeedLikeInput>,
    pub task_files: Vec<UndeleteTaskFeedTaskFileInput>,
    pub request_id: String,
    pub workspace_id: ID,
}

#[derive(InputObject)]
pub struct UndeleteTaskFeedTaskFeedInput {
    pub id: ID,
    pub task_id: ID,
    pub teammate_id: ID,
    pub description: Map,
    pub is_first: bool,
    pub is_pinned: bool,
    pub created_at: Time,
    pub updated_at: Time,
}

#[derive(InputObject)]
pub struct UndeleteTaskFeedTaskFeedLikeInput {
    pub id: ID,
    pub task_id: ID,
    pub teammate_id: ID,
    pub task_feed_id: ID,
    pub created_at: Time,
    pub updated_at: Time,
}

#[derive(InputObject)]
pub struct UndeleteTaskFeedTaskFileInput {
    pub id: ID,
    pub name: String,
    pub src: String,
    pub task_id: ID,
    pub project_id: ID,
    pub task_feed_id: ID,
    pub file_type_id: ID,
    pub attached: bool,
    pub created_at: Time,
    pub updated_at: Time,
}

#[derive(SimpleObject)]
pub struct DeleteTaskFeedInputPayload {
    pub task_feed: TaskFeed,
    pub task_feed_likes: Vec<TaskFeedLike>,
    pub task_files: Vec<TaskFile>,
}

#[derive(SimpleObject)]
pub struct UndeleteTaskFeedInputPayload {
    pub task_feed: TaskFeed,
    pub task_feed_likes: Vec<TaskFeedLike>,
    pub task_files: Vec<TaskFile>,
}

impl From<TaskFeedBundle> for DeleteTaskFeedInputPayload {
    fn from(b: TaskFeedBundle) -> Self {
        Self {
            task_feed: TaskFeed(b.task_feed),
            task_feed_likes: b.task_feed_likes.into_iter().map(TaskFeedLike).collect(),
            task_files: b.task_files.into_iter().map(TaskFile).collect(),
        }
    }
}

impl From<TaskFeedBundle> for UndeleteTaskFeedInputPayload {
    fn from(b: TaskFeedBundle) -> Self {
        let d = DeleteTaskFeedInputPayload::from(b);
        Self {
            task_feed: d.task_feed,
            task_feed_likes: d.task_feed_likes,
            task_files: d.task_files,
        }
    }
}

impl From<UndeleteTaskFeedInput> for TaskFeedBundle {
    fn from(i: UndeleteTaskFeedInput) -> Self {
        let f = i.task_feed;
        TaskFeedBundle {
            task_feed: models::TaskFeed {
                id: f.id.0,
                description: f.description.0,
                is_first: f.is_first,
                is_pinned: f.is_pinned,
                created_at: f.created_at.0,
                updated_at: f.updated_at.0,
                task_id: f.task_id.0,
                teammate_id: f.teammate_id.0,
            },
            task_feed_likes: i
                .task_feed_likes
                .into_iter()
                .map(|l| models::TaskFeedLike {
                    id: l.id.0,
                    created_at: l.created_at.0,
                    updated_at: l.updated_at.0,
                    task_id: l.task_id.0,
                    task_feed_id: l.task_feed_id.0,
                    teammate_id: l.teammate_id.0,
                })
                .collect(),
            task_files: i
                .task_files
                .into_iter()
                .map(|t| models::TaskFile {
                    id: t.id.0,
                    name: t.name,
                    src: t.src,
                    attached: t.attached,
                    created_at: t.created_at.0,
                    updated_at: t.updated_at.0,
                    file_type_id: t.file_type_id.0,
                    project_id: t.project_id.0,
                    task_id: t.task_id.0,
                    task_feed_id: t.task_feed_id.0,
                })
                .collect(),
        }
    }
}

#[derive(Default)]
pub struct TaskFeedMutation;

#[Object]
impl TaskFeedMutation {
    async fn create_task_feed(
        &self,
        ctx: &Context<'_>,
        input: CreateTaskFeedInput,
    ) -> async_graphql::Result<TaskFeed> {
        let viewer = workspace_viewer(ctx, &input.workspace_id).await?;
        let row = repo::create(
            ctx.db(),
            &viewer,
            repo::CreateTaskFeed {
                task_id: input.task_id.0,
                teammate_id: input.teammate_id.0,
                description: input.description.0,
                workspace_id: input.workspace_id.0.clone(),
            },
        )
        .await
        .gql()?;
        ctx.bus().emit(
            "taskFeedCreated",
            &input.workspace_id,
            &input.request_id,
            &row.id,
            &row,
        );
        Ok(TaskFeed(row))
    }

    async fn update_task_feed(
        &self,
        ctx: &Context<'_>,
        input: UpdateTaskFeedInput,
    ) -> async_graphql::Result<TaskFeed> {
        let viewer = workspace_viewer(ctx, &input.workspace_id).await?;
        let row = repo::update(
            ctx.db(),
            &viewer,
            repo::UpdateTaskFeed {
                id: input.id.0,
                task_id: input.task_id.map(|i| i.0),
                teammate_id: input.teammate_id.map(|i| i.0),
                description: input.description.map(|d| d.0),
                is_first: input.is_first,
                is_pinned: input.is_pinned,
                workspace_id: input.workspace_id.0.clone(),
            },
        )
        .await
        .gql()?;
        ctx.bus().emit(
            "taskFeedUpdated",
            &input.workspace_id,
            &input.request_id,
            &row.id,
            &row,
        );
        Ok(TaskFeed(row))
    }

    async fn delete_task_feed(
        &self,
        ctx: &Context<'_>,
        input: DeleteTaskFeedInput,
    ) -> async_graphql::Result<DeleteTaskFeedInputPayload> {
        let viewer = workspace_viewer(ctx, &input.workspace_id).await?;
        let bundle = repo::delete(ctx.db(), &viewer, &input.id, &input.workspace_id)
            .await
            .gql()?;
        ctx.bus().emit(
            "taskFeedDeleted",
            &input.workspace_id,
            &input.request_id,
            &bundle.task_feed.id,
            &bundle,
        );
        Ok(bundle.into())
    }

    async fn undelete_task_feed(
        &self,
        ctx: &Context<'_>,
        input: UndeleteTaskFeedInput,
    ) -> async_graphql::Result<UndeleteTaskFeedInputPayload> {
        let viewer = workspace_viewer(ctx, &input.workspace_id).await?;
        let workspace_id = input.workspace_id.0.clone();
        let bundle = repo::undelete(ctx.db(), &viewer, &workspace_id, input.into())
            .await
            .gql()?;
        Ok(bundle.into())
    }
}

#[derive(Default)]
pub struct TaskFeedSubscription;

#[Subscription]
impl TaskFeedSubscription {
    async fn task_feed_updated(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = TaskFeed> + use<>> {
        workspace_viewer(ctx, &workspace_id).await?;
        Ok(subscribe::<models::TaskFeed>(
            ctx.bus(),
            "taskFeedUpdated",
            Scope::Workspace(&workspace_id),
            request_id,
        )
        .map(TaskFeed))
    }

    async fn task_feed_created(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = TaskFeed> + use<>> {
        workspace_viewer(ctx, &workspace_id).await?;
        Ok(subscribe::<models::TaskFeed>(
            ctx.bus(),
            "taskFeedCreated",
            Scope::Workspace(&workspace_id),
            request_id,
        )
        .map(TaskFeed))
    }

    async fn task_feed_deleted(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = DeleteTaskFeedInputPayload> + use<>> {
        workspace_viewer(ctx, &workspace_id).await?;
        Ok(subscribe::<TaskFeedBundle>(
            ctx.bus(),
            "taskFeedDeleted",
            Scope::Workspace(&workspace_id),
            request_id,
        )
        .map(DeleteTaskFeedInputPayload::from))
    }
}
