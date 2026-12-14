//! Project and workspace docs with version history
//! (`planio_core::repo::integrations::docs`). Changes are broadcast on
//! `docChanged(docId:)` and `docsChanged(workspaceId:)`; both re-check that
//! the subscriber may still read the doc.

use async_graphql::{Context, ID, InputObject, Object, Subscription};
use futures::{Stream, StreamExt};
use planio_core::repo::integrations::{
    docs::{self, DocPatch, NewDoc},
    events::{DOC_CHANGED, DOCS_CHANGED, DocsChanged},
};

use super::types::{DeleteDocPayload, Doc, DocVersion, DocsChangedEvent};
use crate::{
    context::{CtxExt, GqlResult},
    scalars::Map,
    subscription::{Scope, subscribe},
};

#[derive(InputObject)]
pub struct CreateDocInput {
    pub workspace_id: ID,
    /// Omit for a workspace doc.
    pub project_id: Option<ID>,
    pub parent_id: Option<ID>,
    #[graphql(default)]
    pub title: String,
    pub body: Option<Map>,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct UpdateDocInput {
    pub id: ID,
    pub title: Option<String>,
    pub body: Option<Map>,
    /// The `version` the client edited: a newer saved version answers
    /// `CONFLICT` unless `force` is set.
    pub base_version: Option<i32>,
    #[graphql(default)]
    pub force: bool,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct MoveDocInput {
    pub id: ID,
    /// The new parent page (omit or empty for the top level).
    pub parent_id: Option<ID>,
    /// Place after this sibling (omit: first).
    pub after_id: Option<ID>,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct DeleteDocInput {
    pub id: ID,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct RestoreDocVersionInput {
    pub doc_id: ID,
    pub version_id: ID,
    pub request_id: String,
}

fn emit(ctx: &Context<'_>, d: &docs::Doc, deleted: bool, request_id: &str) {
    if !deleted {
        ctx.bus()
            .emit(DOC_CHANGED, &d.workspace_id, request_id, &d.id, d);
    }
    ctx.bus().emit(
        DOCS_CHANGED,
        &d.workspace_id,
        request_id,
        "",
        &DocsChanged {
            doc_id: d.id.clone(),
            project_id: d.project_id.clone().unwrap_or_default(),
            deleted,
        },
    );
}

#[derive(Default)]
pub struct DocsQuery;

#[Object]
impl DocsQuery {
    /// A project's docs (`projectId`) or the workspace's own docs, parents
    /// before children.
    async fn docs(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
        project_id: Option<ID>,
    ) -> async_graphql::Result<Vec<Doc>> {
        let viewer = ctx.viewer_id()?;
        let project = project_id
            .as_ref()
            .map(|p| p.as_str())
            .filter(|p| !p.is_empty());
        Ok(docs::list(ctx.db(), &viewer, &workspace_id, project)
            .await
            .gql()?
            .into_iter()
            .map(Into::into)
            .collect())
    }

    async fn doc(&self, ctx: &Context<'_>, id: ID) -> async_graphql::Result<Doc> {
        let viewer = ctx.viewer_id()?;
        Ok(docs::get(ctx.db(), &viewer, &id).await.gql()?.into())
    }

    /// Recently edited docs of the workspace the viewer may read.
    async fn recent_docs(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
        limit: Option<i32>,
    ) -> async_graphql::Result<Vec<Doc>> {
        let viewer = ctx.viewer_id()?;
        Ok(docs::recent(
            ctx.db(),
            &viewer,
            &workspace_id,
            i64::from(limit.unwrap_or(20)),
        )
        .await
        .gql()?
        .into_iter()
        .map(Into::into)
        .collect())
    }

    /// Saved versions of a doc, newest first.
    async fn doc_versions(
        &self,
        ctx: &Context<'_>,
        doc_id: ID,
    ) -> async_graphql::Result<Vec<DocVersion>> {
        let viewer = ctx.viewer_id()?;
        Ok(docs::versions(ctx.db(), &viewer, &doc_id)
            .await
            .gql()?
            .into_iter()
            .map(Into::into)
            .collect())
    }
}

#[derive(Default)]
pub struct DocsMutation;

#[Object]
impl DocsMutation {
    async fn create_doc(
        &self,
        ctx: &Context<'_>,
        input: CreateDocInput,
    ) -> async_graphql::Result<Doc> {
        let viewer = ctx.viewer_id()?;
        let d = docs::create(
            ctx.db(),
            &viewer,
            NewDoc {
                workspace_id: input.workspace_id.0,
                project_id: input.project_id.map(|p| p.0),
                parent_id: input.parent_id.map(|p| p.0),
                title: input.title,
                body: input.body.map(|b| b.0),
            },
        )
        .await
        .gql()?;
        emit(ctx, &d, false, &input.request_id);
        Ok(d.into())
    }

    async fn update_doc(
        &self,
        ctx: &Context<'_>,
        input: UpdateDocInput,
    ) -> async_graphql::Result<Doc> {
        let viewer = ctx.viewer_id()?;
        let d = docs::update(
            ctx.db(),
            &viewer,
            &input.id,
            DocPatch {
                title: input.title,
                body: input.body.map(|b| b.0),
                base_version: input.base_version,
                force: input.force,
            },
        )
        .await
        .gql()?;
        emit(ctx, &d, false, &input.request_id);
        Ok(d.into())
    }

    async fn move_doc(&self, ctx: &Context<'_>, input: MoveDocInput) -> async_graphql::Result<Doc> {
        let viewer = ctx.viewer_id()?;
        let d = docs::move_doc(
            ctx.db(),
            &viewer,
            &input.id,
            input.parent_id.as_ref().map(|p| p.as_str()),
            input.after_id.as_ref().map(|p| p.as_str()),
        )
        .await
        .gql()?;
        emit(ctx, &d, false, &input.request_id);
        Ok(d.into())
    }

    /// Delete a doc and its sub-pages.
    async fn delete_doc(
        &self,
        ctx: &Context<'_>,
        input: DeleteDocInput,
    ) -> async_graphql::Result<DeleteDocPayload> {
        let viewer = ctx.viewer_id()?;
        let (d, ids) = docs::delete(ctx.db(), &viewer, &input.id).await.gql()?;
        emit(ctx, &d, true, &input.request_id);
        Ok(DeleteDocPayload {
            id: ID(d.id),
            deleted_ids: ids.into_iter().map(ID).collect(),
        })
    }

    /// Keep the current content as a version.
    async fn save_doc_version(
        &self,
        ctx: &Context<'_>,
        doc_id: ID,
    ) -> async_graphql::Result<DocVersion> {
        let viewer = ctx.viewer_id()?;
        Ok(docs::save_version(ctx.db(), &viewer, &doc_id)
            .await
            .gql()?
            .into())
    }

    /// Bring back an old version (the current content is kept as a version).
    async fn restore_doc_version(
        &self,
        ctx: &Context<'_>,
        input: RestoreDocVersionInput,
    ) -> async_graphql::Result<Doc> {
        let viewer = ctx.viewer_id()?;
        let d = docs::restore(ctx.db(), &viewer, &input.doc_id, &input.version_id)
            .await
            .gql()?;
        emit(ctx, &d, false, &input.request_id);
        Ok(d.into())
    }
}

#[derive(Default)]
pub struct DocsSubscription;

#[Subscription]
impl DocsSubscription {
    /// Saves of one doc by others (skips `requestId`'s own).
    async fn doc_changed(
        &self,
        ctx: &Context<'_>,
        doc_id: ID,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = Doc> + use<>> {
        let viewer = ctx.viewer_id()?;
        docs::get(ctx.db(), &viewer, &doc_id).await.gql()?;
        let db = ctx.db().clone();
        Ok(
            subscribe::<docs::Doc>(ctx.bus(), DOC_CHANGED, Scope::Key(&doc_id), request_id)
                .filter_map(move |d| {
                    let (db, viewer) = (db.clone(), viewer.clone());
                    async move { docs::get(&db, &viewer, &d.id).await.ok().map(|_| d.into()) }
                }),
        )
    }

    /// Docs of the workspace (or its projects) were added, moved, renamed or
    /// deleted; only events about docs the subscriber may read.
    async fn docs_changed(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = DocsChangedEvent> + use<>> {
        let viewer = ctx.viewer_id()?;
        planio_core::repo::util::ensure_member(ctx.db(), &viewer, &workspace_id)
            .await
            .gql()?;
        let db = ctx.db().clone();
        Ok(subscribe::<DocsChanged>(
            ctx.bus(),
            DOCS_CHANGED,
            Scope::Workspace(&workspace_id),
            request_id,
        )
        .filter_map(move |e| {
            let (db, viewer) = (db.clone(), viewer.clone());
            async move {
                let visible = e.project_id.is_empty()
                    || planio_core::repo::planning::project_visible(&db, &viewer, &e.project_id)
                        .await
                        .unwrap_or(false);
                visible.then(|| e.into())
            }
        }))
    }
}
