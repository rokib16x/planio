//! Importers: `importSources`, `previewImport` (dry run), `startImport`
//! (background job), `importJob(s)` and `importJobUpdated`.

use async_graphql::{Context, ID, InputObject, Object, Subscription};
use futures::{Stream, StreamExt};
use planio_core::repo::integrations::{
    events::IMPORT_JOB_UPDATED,
    importers::{self, Source},
};

use super::types::{ImportJob, ImportMapping, ImportPreview, ImportSource};
use crate::{
    context::{CtxExt, GqlResult},
    subscription::{Scope, subscribe},
};

#[derive(InputObject)]
pub struct PreviewImportInput {
    pub project_id: ID,
    /// See `importSources`.
    pub source: String,
    /// The file's text (CSV or Trello JSON).
    pub content: String,
    /// Column mapping; omit for the source's preset.
    pub mapping: Option<ImportMapping>,
}

#[derive(InputObject)]
pub struct StartImportInput {
    pub project_id: ID,
    pub source: String,
    #[graphql(default)]
    pub file_name: String,
    pub content: String,
    pub mapping: Option<ImportMapping>,
    /// Import a file that was imported into the project before (rows that
    /// were imported are still skipped).
    #[graphql(default)]
    pub force: bool,
}

fn source(s: &str) -> async_graphql::Result<Source> {
    Source::parse(s).gql()
}

#[derive(Default)]
pub struct ImportersQuery;

#[Object]
impl ImportersQuery {
    async fn import_sources(&self) -> Vec<ImportSource> {
        Source::ALL
            .iter()
            .map(|s| ImportSource {
                source: s.as_str().to_owned(),
                label: s.label().to_owned(),
                format: if *s == Source::TrelloJson {
                    "json"
                } else {
                    "csv"
                }
                .to_owned(),
            })
            .collect()
    }

    /// Parse a file and report what importing it would do (nothing is written).
    async fn preview_import(
        &self,
        ctx: &Context<'_>,
        input: PreviewImportInput,
    ) -> async_graphql::Result<ImportPreview> {
        let viewer = ctx.viewer_id()?;
        Ok(importers::preview(
            ctx.db(),
            &viewer,
            &input.project_id,
            source(&input.source)?,
            &input.content,
            input.mapping.map(Into::into),
        )
        .await
        .gql()?
        .into())
    }

    async fn import_job(&self, ctx: &Context<'_>, id: ID) -> async_graphql::Result<ImportJob> {
        let viewer = ctx.viewer_id()?;
        Ok(importers::job(ctx.db(), &viewer, &id).await.gql()?.into())
    }

    /// Recent imports in the workspace (into projects the viewer may see).
    async fn import_jobs(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
        limit: Option<i32>,
    ) -> async_graphql::Result<Vec<ImportJob>> {
        let viewer = ctx.viewer_id()?;
        Ok(importers::jobs(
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
}

#[derive(Default)]
pub struct ImportersMutation;

#[Object]
impl ImportersMutation {
    /// Queue an import and run it in the background; follow it with
    /// `importJob` / `importJobUpdated`.
    async fn start_import(
        &self,
        ctx: &Context<'_>,
        input: StartImportInput,
    ) -> async_graphql::Result<ImportJob> {
        let viewer = ctx.viewer_id()?;
        let job = importers::start(
            ctx.db(),
            &viewer,
            &input.project_id,
            source(&input.source)?,
            &input.file_name,
            &input.content,
            input.mapping.map(Into::into),
            input.force,
        )
        .await
        .gql()?;
        let (db, bus, id) = (ctx.db().clone(), ctx.bus().clone(), job.id.clone());
        tokio::spawn(async move {
            if let Err(e) = importers::run_job(&db, &bus, &id).await {
                tracing::warn!(error = %e, job = %id, "import job failed");
            }
        });
        Ok(job.into())
    }
}

#[derive(Default)]
pub struct ImportersSubscription;

#[Subscription]
impl ImportersSubscription {
    /// Progress and the result of an import.
    async fn import_job_updated(
        &self,
        ctx: &Context<'_>,
        job_id: ID,
    ) -> async_graphql::Result<impl Stream<Item = ImportJob> + use<>> {
        let viewer = ctx.viewer_id()?;
        importers::job(ctx.db(), &viewer, &job_id).await.gql()?;
        Ok(subscribe::<importers::ImportJob>(
            ctx.bus(),
            IMPORT_JOB_UPDATED,
            Scope::Key(&job_id),
            planio_core::id::new_id("sub-"),
        )
        .map(Into::into))
    }
}
