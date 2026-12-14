//! Social / task-detail group: task likes, task feed (comments), feed likes,
//! collaborators, task tags, task files, `mentions` and `me`.
//!
//! Resolvers stay thin: authorization and writes live in
//! `planio_core::repo::social`; resolvers emit the events subscribers need
//! (topics and filters are described in each module).

use async_graphql::{Context, MergedObject, MergedSubscription};
use planio_core::repo::util::ensure_member;

use crate::context::{CtxExt, GqlResult};

pub mod collaborators;
pub mod feed_likes;
pub mod feeds;
pub mod likes;
pub mod me;
pub mod mentions;
pub mod task_files;
pub mod task_tags;

#[derive(MergedObject, Default)]
pub struct SocialQuery(mentions::MentionQuery, me::MeQuery);

#[derive(MergedObject, Default)]
pub struct SocialMutation(
    likes::TaskLikeMutation,
    feeds::TaskFeedMutation,
    feed_likes::TaskFeedLikeMutation,
    collaborators::TaskCollaboratorMutation,
    task_tags::TaskTagMutation,
    task_files::TaskFileMutation,
    me::MeMutation,
);

#[derive(MergedSubscription, Default)]
pub struct SocialSubscription(
    likes::TaskLikeSubscription,
    feeds::TaskFeedSubscription,
    feed_likes::TaskFeedLikeSubscription,
    collaborators::TaskCollaboratorSubscription,
    task_tags::TaskTagSubscription,
    task_files::TaskFileSubscription,
    me::MeSubscription,
);

/// The viewer, after checking they belong to the workspace.
pub(crate) async fn workspace_viewer(
    ctx: &Context<'_>,
    workspace_id: &str,
) -> async_graphql::Result<String> {
    let viewer = ctx.viewer_id()?;
    ensure_member(ctx.db(), &viewer, workspace_id).await.gql()?;
    Ok(viewer)
}
