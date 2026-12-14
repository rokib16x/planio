//! Link attachments: `taskLinks`, `workspaceTaskLinks`, `linkPreview`,
//! `createTaskLink`, `deleteTaskLink` / `undeleteTaskLink` and the
//! workspace-scoped `taskLinkCreated` / `taskLinkDeleted` subscriptions.
//! Business logic: `planio_core::repo::media::links`.

use async_graphql::{Context, Enum, ID, InputObject, Object, SimpleObject, Subscription};
use futures::{Stream, StreamExt};
use planio_core::repo::media::{
    self,
    links::{self as repo, Provider},
    ssrf::Policy,
};

use crate::{
    context::{CtxExt, GqlResult},
    domains::social::workspace_viewer,
    scalars::Time,
    subscription::{Scope, subscribe},
};

pub const TASK_LINK_CREATED: &str = "taskLinkCreated";
pub const TASK_LINK_DELETED: &str = "taskLinkDeleted";

/// Where a link attachment comes from.
#[derive(Enum, Copy, Clone, Eq, PartialEq, Debug)]
pub enum LinkProvider {
    /// Any URL ("Attach a link").
    Link,
    Dropbox,
    GoogleDrive,
    Box,
    Onedrive,
}

impl From<LinkProvider> for Provider {
    fn from(p: LinkProvider) -> Self {
        match p {
            LinkProvider::Link => Provider::Link,
            LinkProvider::Dropbox => Provider::Dropbox,
            LinkProvider::GoogleDrive => Provider::GoogleDrive,
            LinkProvider::Box => Provider::Box,
            LinkProvider::Onedrive => Provider::Onedrive,
        }
    }
}

fn provider_of(s: &str) -> LinkProvider {
    match Provider::parse(s).unwrap_or(Provider::Link) {
        Provider::Link => LinkProvider::Link,
        Provider::Dropbox => LinkProvider::Dropbox,
        Provider::GoogleDrive => LinkProvider::GoogleDrive,
        Provider::Box => LinkProvider::Box,
        Provider::Onedrive => LinkProvider::Onedrive,
    }
}

/// A link attached to a task (Planio).
#[derive(SimpleObject, Clone)]
pub struct TaskLink {
    pub id: ID,
    pub task_id: ID,
    pub workspace_id: ID,
    pub url: String,
    pub title: String,
    pub description: String,
    pub site_name: String,
    pub provider: LinkProvider,
    /// The stored preview image (OpenGraph image or picker thumbnail).
    pub image_src: Option<String>,
    /// The stored favicon.
    pub favicon_src: Option<String>,
    pub created_by: ID,
    pub created_at: Time,
    pub updated_at: Time,
}

impl From<repo::TaskLink> for TaskLink {
    fn from(r: repo::TaskLink) -> Self {
        let m = media::global();
        Self {
            id: r.id.into(),
            task_id: r.task_id.into(),
            workspace_id: r.workspace_id.into(),
            url: r.url,
            title: r.title,
            description: r.description,
            site_name: r.site_name,
            provider: provider_of(&r.provider),
            image_src: r.image_key.map(|k| m.url_for(&k)),
            favicon_src: r.favicon_key.map(|k| m.url_for(&k)),
            created_by: r.created_by.into(),
            created_at: Time(r.created_at),
            updated_at: Time(r.updated_at),
        }
    }
}

/// What a page says about itself (images are only fetched when attaching).
#[derive(SimpleObject)]
pub struct LinkPreview {
    pub url: String,
    pub title: String,
    pub description: String,
    pub site_name: String,
}

#[derive(InputObject)]
pub struct CreateTaskLinkInput {
    pub task_id: ID,
    pub workspace_id: ID,
    /// An http(s) URL (`example.com` is read as `https://example.com`).
    pub url: String,
    /// The name to show (picker links); fetched from the page otherwise.
    pub title: Option<String>,
    /// Default `LINK`.
    pub provider: Option<LinkProvider>,
    /// A picker's thumbnail URL (downloaded and stored).
    pub thumbnail_url: Option<String>,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct DeleteTaskLinkInput {
    pub id: ID,
    pub workspace_id: ID,
    pub request_id: String,
}

#[derive(Default)]
pub struct LinksQuery;

#[Object]
impl LinksQuery {
    /// Link attachments of a task, oldest first.
    async fn task_links(
        &self,
        ctx: &Context<'_>,
        task_id: ID,
    ) -> async_graphql::Result<Vec<TaskLink>> {
        let viewer = ctx.viewer_id()?;
        Ok(repo::for_task(ctx.db(), &viewer, &task_id)
            .await
            .gql()?
            .into_iter()
            .map(Into::into)
            .collect())
    }

    /// Link attachments in a workspace, newest first: of one project's tasks
    /// (`projectId`) or one teammate's My Tasks (`teammateId`).
    async fn workspace_task_links(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
        project_id: Option<ID>,
        teammate_id: Option<ID>,
    ) -> async_graphql::Result<Vec<TaskLink>> {
        let viewer = ctx.viewer_id()?;
        Ok(repo::for_workspace(
            ctx.db(),
            &viewer,
            &workspace_id,
            project_id.as_ref().map(|p| p.as_str()),
            teammate_id.as_ref().map(|t| t.as_str()),
        )
        .await
        .gql()?
        .into_iter()
        .map(Into::into)
        .collect())
    }

    /// Title, description and site name of a page (fetched server-side with
    /// SSRF protection), for the "Attach a link" dialog.
    async fn link_preview(
        &self,
        ctx: &Context<'_>,
        url: String,
        workspace_id: ID,
    ) -> async_graphql::Result<LinkPreview> {
        workspace_viewer(ctx, &workspace_id).await?;
        let p = repo::preview(&url, &Policy::default()).await.gql()?;
        Ok(LinkPreview {
            url: p.url,
            title: p.title,
            description: p.description,
            site_name: p.site_name,
        })
    }
}

#[derive(Default)]
pub struct LinksMutation;

#[Object]
impl LinksMutation {
    /// Attach a link (any URL, or a file picked in a cloud picker) to a task.
    async fn create_task_link(
        &self,
        ctx: &Context<'_>,
        input: CreateTaskLinkInput,
    ) -> async_graphql::Result<TaskLink> {
        let viewer = ctx.viewer_id()?;
        let m = media::global();
        let row = repo::create(
            ctx.db(),
            &m,
            &viewer,
            repo::CreateTaskLink {
                task_id: input.task_id.to_string(),
                workspace_id: Some(input.workspace_id.to_string()),
                url: input.url,
                title: input.title,
                provider: input.provider.unwrap_or(LinkProvider::Link).into(),
                thumbnail_url: input.thumbnail_url,
            },
            &Policy::default(),
        )
        .await
        .gql()?;
        ctx.bus().emit(
            TASK_LINK_CREATED,
            &row.workspace_id,
            &input.request_id,
            &row.task_id,
            &row,
        );
        Ok(row.into())
    }

    /// Delete a link attachment (its creator, the task's assignee or creator).
    /// `undeleteTaskLink` brings it back for a day.
    async fn delete_task_link(
        &self,
        ctx: &Context<'_>,
        input: DeleteTaskLinkInput,
    ) -> async_graphql::Result<TaskLink> {
        let viewer = ctx.viewer_id()?;
        let row = repo::delete(ctx.db(), &viewer, &input.id, &input.workspace_id)
            .await
            .gql()?;
        ctx.bus().emit(
            TASK_LINK_DELETED,
            &row.workspace_id,
            &input.request_id,
            &row.task_id,
            &row,
        );
        Ok(row.into())
    }

    /// Undo `deleteTaskLink`.
    async fn undelete_task_link(
        &self,
        ctx: &Context<'_>,
        input: DeleteTaskLinkInput,
    ) -> async_graphql::Result<TaskLink> {
        let viewer = ctx.viewer_id()?;
        let row = repo::undelete(ctx.db(), &viewer, &input.id, &input.workspace_id)
            .await
            .gql()?;
        ctx.bus().emit(
            TASK_LINK_CREATED,
            &row.workspace_id,
            &input.request_id,
            &row.task_id,
            &row,
        );
        Ok(row.into())
    }
}

#[derive(Default)]
pub struct LinksSubscription;

#[Subscription]
impl LinksSubscription {
    /// A link was attached (or restored) in the workspace.
    async fn task_link_created(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = TaskLink> + use<>> {
        workspace_viewer(ctx, &workspace_id).await?;
        Ok(subscribe::<repo::TaskLink>(
            ctx.bus(),
            TASK_LINK_CREATED,
            Scope::Workspace(&workspace_id),
            request_id,
        )
        .map(TaskLink::from))
    }

    /// A link was deleted in the workspace.
    async fn task_link_deleted(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = TaskLink> + use<>> {
        workspace_viewer(ctx, &workspace_id).await?;
        Ok(subscribe::<repo::TaskLink>(
            ctx.bus(),
            TASK_LINK_DELETED,
            Scope::Workspace(&workspace_id),
            request_id,
        )
        .map(TaskLink::from))
    }
}
