//! Workspace messages (`planio_core::repo::collab::messages`).

use async_graphql::{Context, ID, InputObject, Object, Subscription};
use futures::{Stream, StreamExt};
use planio_core::repo::collab::{messages as repo, roles::Role};

use super::{
    events::{MESSAGE_CHANGED, MessageBus},
    types::{WorkspaceMessage, WorkspaceMessageEvent, WorkspaceMessageThread},
};
use crate::{
    context::{CtxExt, GqlResult},
    scalars::Map,
    subscription::{Scope, subscribe},
};

#[derive(InputObject)]
pub struct CreateWorkspaceMessageInput {
    pub workspace_id: ID,
    /// The thread to reply to; null starts a thread (needs a title).
    pub parent_id: Option<ID>,
    #[graphql(default)]
    pub title: String,
    /// ProseMirror document.
    pub body: Map,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct UpdateWorkspaceMessageInput {
    pub id: ID,
    pub title: Option<String>,
    pub body: Option<Map>,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct DeleteWorkspaceMessageInput {
    pub id: ID,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct LikeWorkspaceMessageInput {
    pub id: ID,
    pub liked: bool,
    pub request_id: String,
}

fn emit(ctx: &Context<'_>, request_id: &str, m: &repo::Message) {
    ctx.bus().emit(
        MESSAGE_CHANGED,
        &m.row.workspace_id,
        request_id,
        "",
        &MessageBus {
            id: m.row.id.clone(),
            thread_id: m.row.parent_id.clone().unwrap_or_else(|| m.row.id.clone()),
            deleted: false,
            message: Some(m.clone()),
        },
    );
}

/// A reply changes its thread's reply count and activity time: re-send the thread.
async fn emit_thread(ctx: &Context<'_>, viewer: &str, request_id: &str, m: &repo::Message) {
    if let Some(p) = &m.row.parent_id
        && let Ok(t) = repo::get(ctx.db(), viewer, p).await
    {
        emit(ctx, request_id, &t);
    }
}

#[derive(Default)]
pub struct MessageQuery;

#[Object]
impl MessageQuery {
    /// The workspace's threads, most recently active first (members only).
    async fn workspace_messages(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
    ) -> async_graphql::Result<Vec<WorkspaceMessage>> {
        let viewer = ctx.viewer_id()?;
        let rows = repo::threads(ctx.db(), &viewer, &workspace_id)
            .await
            .gql()?;
        Ok(rows.into_iter().map(Into::into).collect())
    }

    /// A thread with its replies.
    async fn workspace_message_thread(
        &self,
        ctx: &Context<'_>,
        id: ID,
    ) -> async_graphql::Result<WorkspaceMessageThread> {
        let viewer = ctx.viewer_id()?;
        let (thread, replies) = repo::thread(ctx.db(), &viewer, &id).await.gql()?;
        Ok(WorkspaceMessageThread {
            thread: thread.into(),
            replies: replies.into_iter().map(Into::into).collect(),
        })
    }
}

#[derive(Default)]
pub struct MessageMutation;

#[Object]
impl MessageMutation {
    /// Start a thread (members and up) or reply (guests too).
    async fn create_workspace_message(
        &self,
        ctx: &Context<'_>,
        input: CreateWorkspaceMessageInput,
    ) -> async_graphql::Result<WorkspaceMessage> {
        let viewer = ctx.viewer_id()?;
        let m = repo::create(
            ctx.db(),
            &viewer,
            &input.workspace_id,
            input.parent_id.as_ref().map(|i| i.as_str()),
            &input.title,
            &input.body.0,
        )
        .await
        .gql()?;
        emit(ctx, &input.request_id, &m);
        emit_thread(ctx, &viewer, &input.request_id, &m).await;
        Ok(m.into())
    }

    /// Edit your own message.
    async fn update_workspace_message(
        &self,
        ctx: &Context<'_>,
        input: UpdateWorkspaceMessageInput,
    ) -> async_graphql::Result<WorkspaceMessage> {
        let viewer = ctx.viewer_id()?;
        let m = repo::update(
            ctx.db(),
            &viewer,
            &input.id,
            input.title.as_deref(),
            input.body.as_ref().map(|b| &b.0),
        )
        .await
        .gql()?;
        emit(ctx, &input.request_id, &m);
        Ok(m.into())
    }

    /// Its author or an admin; a thread takes its replies along.
    async fn delete_workspace_message(
        &self,
        ctx: &Context<'_>,
        input: DeleteWorkspaceMessageInput,
    ) -> async_graphql::Result<ID> {
        let viewer = ctx.viewer_id()?;
        let r = repo::delete(ctx.db(), &viewer, &input.id).await.gql()?;
        ctx.bus().emit(
            MESSAGE_CHANGED,
            &r.workspace_id,
            &input.request_id,
            "",
            &MessageBus {
                id: r.id.clone(),
                thread_id: r.parent_id.clone().unwrap_or_else(|| r.id.clone()),
                deleted: true,
                message: None,
            },
        );
        if let Some(p) = &r.parent_id
            && let Ok(t) = repo::get(ctx.db(), &viewer, p).await
        {
            emit(ctx, &input.request_id, &t);
        }
        Ok(input.id)
    }

    async fn like_workspace_message(
        &self,
        ctx: &Context<'_>,
        input: LikeWorkspaceMessageInput,
    ) -> async_graphql::Result<WorkspaceMessage> {
        let viewer = ctx.viewer_id()?;
        let m = repo::set_like(ctx.db(), &viewer, &input.id, input.liked)
            .await
            .gql()?;
        emit(ctx, &input.request_id, &m);
        Ok(m.into())
    }
}

#[derive(Default)]
pub struct MessageSubscription;

#[Subscription]
impl MessageSubscription {
    /// A message of the workspace was posted, edited, liked or deleted (members only).
    async fn workspace_message_changed(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = WorkspaceMessageEvent> + use<>> {
        let viewer = ctx.viewer_id()?;
        planio_core::repo::collab::require_role(ctx.db(), &viewer, &workspace_id, Role::Guest)
            .await
            .gql()?;
        Ok(subscribe::<MessageBus>(
            ctx.bus(),
            MESSAGE_CHANGED,
            Scope::Workspace(&workspace_id),
            request_id,
        )
        .map(Into::into))
    }
}
