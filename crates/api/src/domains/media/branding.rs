//! Workspace icons and project covers: `workspaceMedia`, `setWorkspaceIcon`,
//! `setProjectCover` and `workspaceMediaUpdated`. Images are uploaded with
//! `POST /api/media/images` first. Business logic:
//! `planio_core::repo::media::branding`.

use async_graphql::{Context, ID, InputObject, Object, SimpleObject, Subscription};
use futures::{Stream, StreamExt};
use planio_core::repo::media::{self, branding as repo};

use crate::{
    context::{CtxExt, GqlResult},
    domains::social::workspace_viewer,
    subscription::{Scope, subscribe},
};

pub const WORKSPACE_MEDIA_UPDATED: &str = "workspaceMediaUpdated";

#[derive(SimpleObject, Clone)]
pub struct ProjectCover {
    pub project_id: ID,
    pub src: String,
}

#[derive(SimpleObject, Clone)]
pub struct TaskCover {
    pub task_id: ID,
    pub src: String,
}

/// A workspace's icon, its projects' covers and its board cards' covers
/// (Planio). Clients fall back to the workspace initial / project color and
/// icon when absent.
#[derive(SimpleObject, Clone)]
pub struct WorkspaceMedia {
    pub workspace_id: ID,
    pub icon_src: Option<String>,
    pub project_covers: Vec<ProjectCover>,
    pub task_covers: Vec<TaskCover>,
}

impl From<repo::WorkspaceMedia> for WorkspaceMedia {
    fn from(m: repo::WorkspaceMedia) -> Self {
        Self {
            workspace_id: m.workspace_id.into(),
            icon_src: m.icon_src,
            project_covers: m
                .project_covers
                .into_iter()
                .map(|c| ProjectCover {
                    project_id: c.project_id.into(),
                    src: c.src,
                })
                .collect(),
            task_covers: m
                .task_covers
                .into_iter()
                .map(|c| TaskCover {
                    task_id: c.task_id.into(),
                    src: c.src,
                })
                .collect(),
        }
    }
}

#[derive(InputObject)]
pub struct SetWorkspaceIconInput {
    pub workspace_id: ID,
    /// The `src` returned by `POST /api/media/images?purpose=workspace_icon`;
    /// null clears the icon.
    pub src: Option<String>,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct SetProjectCoverInput {
    pub project_id: ID,
    /// The `src` returned by `POST /api/media/images?purpose=project_cover`;
    /// null clears the cover.
    pub src: Option<String>,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct SetTaskCoverInput {
    pub task_id: ID,
    /// An image attachment's or link preview's `src`; null clears the cover.
    pub src: Option<String>,
    pub request_id: String,
}

#[derive(Default)]
pub struct BrandingQuery;

#[Object]
impl BrandingQuery {
    /// The workspace's icon and project covers.
    async fn workspace_media(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
    ) -> async_graphql::Result<WorkspaceMedia> {
        let viewer = ctx.viewer_id()?;
        Ok(
            repo::workspace_media(ctx.db(), &media::global(), &viewer, &workspace_id)
                .await
                .gql()?
                .into(),
        )
    }
}

#[derive(Default)]
pub struct BrandingMutation;

#[Object]
impl BrandingMutation {
    /// Set or clear the workspace's icon (any member).
    async fn set_workspace_icon(
        &self,
        ctx: &Context<'_>,
        input: SetWorkspaceIconInput,
    ) -> async_graphql::Result<WorkspaceMedia> {
        let viewer = ctx.viewer_id()?;
        let m = repo::set_workspace_icon(
            ctx.db(),
            &media::global(),
            &viewer,
            &input.workspace_id,
            input.src.as_deref(),
        )
        .await
        .gql()?;
        ctx.bus().emit(
            WORKSPACE_MEDIA_UPDATED,
            &m.workspace_id,
            &input.request_id,
            "",
            &m,
        );
        Ok(m.into())
    }

    /// Set or clear a task's board card cover (any member).
    async fn set_task_cover(
        &self,
        ctx: &Context<'_>,
        input: SetTaskCoverInput,
    ) -> async_graphql::Result<WorkspaceMedia> {
        let viewer = ctx.viewer_id()?;
        let m = repo::set_task_cover(
            ctx.db(),
            &media::global(),
            &viewer,
            &input.task_id,
            input.src.as_deref(),
        )
        .await
        .gql()?;
        ctx.bus().emit(
            WORKSPACE_MEDIA_UPDATED,
            &m.workspace_id,
            &input.request_id,
            "",
            &m,
        );
        Ok(m.into())
    }

    /// Set or clear a project's cover image (any member of its workspace).
    async fn set_project_cover(
        &self,
        ctx: &Context<'_>,
        input: SetProjectCoverInput,
    ) -> async_graphql::Result<WorkspaceMedia> {
        let viewer = ctx.viewer_id()?;
        let m = repo::set_project_cover(
            ctx.db(),
            &media::global(),
            &viewer,
            &input.project_id,
            input.src.as_deref(),
        )
        .await
        .gql()?;
        ctx.bus().emit(
            WORKSPACE_MEDIA_UPDATED,
            &m.workspace_id,
            &input.request_id,
            "",
            &m,
        );
        Ok(m.into())
    }
}

#[derive(Default)]
pub struct BrandingSubscription;

#[Subscription]
impl BrandingSubscription {
    /// The workspace's icon or a project cover changed.
    async fn workspace_media_updated(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = WorkspaceMedia> + use<>> {
        workspace_viewer(ctx, &workspace_id).await?;
        Ok(subscribe::<repo::WorkspaceMedia>(
            ctx.bus(),
            WORKSPACE_MEDIA_UPDATED,
            Scope::Workspace(&workspace_id),
            request_id,
        )
        .map(WorkspaceMedia::from))
    }
}
