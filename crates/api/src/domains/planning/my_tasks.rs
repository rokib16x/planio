//! My Tasks actions (the `/my_tasks` title menu): the viewer's secret
//! calendar feed of their My Tasks in a workspace, the CSV/JSON export (the
//! JSON drives `/print/my_tasks`) and the CSV import behind "Add tasks via
//! Email". Business logic in `planio_core::repo::planning::my_tasks`.

use async_graphql::{Context, ID, InputObject, Object, SimpleObject};
use planio_core::repo::planning::my_tasks as repo;

use super::types::{ProjectExportFile, ProjectExportFormat};
use crate::{
    context::{CtxExt, GqlResult},
    domains::tasks::teammate_task::scope,
    scalars::fmt_time,
};

/// The viewer's secret iCalendar feed of their My Tasks in a workspace.
#[derive(SimpleObject, Clone)]
pub struct MyTasksCalendarFeed {
    pub id: ID,
    pub workspace_id: ID,
    /// Path of the feed (`/ical/<token>.ics`); prefix it with the site origin.
    pub path: String,
    pub created_at: String,
}

impl From<repo::MyTasksCalendarFeed> for MyTasksCalendarFeed {
    fn from(f: repo::MyTasksCalendarFeed) -> Self {
        Self {
            id: ID(f.id),
            workspace_id: ID(f.workspace_id),
            path: format!("/ical/{}.ics", f.token),
            created_at: fmt_time(&f.created_at),
        }
    }
}

/// What `importMyTasksCsv` created.
#[derive(SimpleObject, Clone)]
pub struct MyTasksImportResult {
    pub workspace_id: ID,
    pub tasks_created: i32,
    /// The new tasks' ids, in CSV order.
    pub task_ids: Vec<ID>,
}

#[derive(InputObject)]
pub struct MyTasksCalendarFeedInput {
    pub workspace_id: ID,
}

#[derive(InputObject)]
pub struct ImportMyTasksCsvInput {
    pub workspace_id: ID,
    /// The CSV text (header row first; see `importMyTasksCsv`).
    pub csv: String,
    pub request_id: String,
}

/// Most bytes of CSV one import accepts.
const MAX_CSV_BYTES: usize = 2 * 1024 * 1024;

#[derive(Default)]
pub struct MyTasksQuery;

#[Object]
impl MyTasksQuery {
    /// The viewer's My Tasks in the workspace as a file (CSV: the project
    /// export's columns plus `Projects`; JSON: sections with their tasks).
    /// Only tasks the viewer may see.
    async fn export_my_tasks(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
        format: ProjectExportFormat,
    ) -> async_graphql::Result<ProjectExportFile> {
        let viewer = ctx.viewer_id()?;
        let db = ctx.db();
        let file = match format {
            ProjectExportFormat::Csv => repo::csv(db, &viewer, &workspace_id).await,
            ProjectExportFormat::Json => repo::json(db, &viewer, &workspace_id).await,
        }
        .gql()?;
        Ok(file.into())
    }

    /// The viewer's My Tasks calendar feed in the workspace, if they created one.
    async fn my_tasks_calendar_feed(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
    ) -> async_graphql::Result<Option<MyTasksCalendarFeed>> {
        let viewer = ctx.viewer_id()?;
        let row = repo::calendar_feed(ctx.db(), &viewer, &workspace_id)
            .await
            .gql()?;
        Ok(row.map(Into::into))
    }
}

#[derive(Default)]
pub struct MyTasksMutation;

#[Object]
impl MyTasksMutation {
    /// Create the viewer's secret My Tasks calendar feed for the workspace, or
    /// replace its URL with a new one (the old URL stops working).
    async fn regenerate_my_tasks_calendar_feed(
        &self,
        ctx: &Context<'_>,
        input: MyTasksCalendarFeedInput,
    ) -> async_graphql::Result<MyTasksCalendarFeed> {
        let viewer = ctx.viewer_id()?;
        let row = repo::regenerate_calendar_feed(ctx.db(), &viewer, &input.workspace_id)
            .await
            .gql()?;
        Ok(row.into())
    }

    /// Turn the viewer's My Tasks calendar feed off. True when there was one.
    async fn revoke_my_tasks_calendar_feed(
        &self,
        ctx: &Context<'_>,
        input: MyTasksCalendarFeedInput,
    ) -> async_graphql::Result<bool> {
        let viewer = ctx.viewer_id()?;
        repo::revoke_calendar_feed(ctx.db(), &viewer, &input.workspace_id)
            .await
            .gql()
    }

    /// Create tasks in the viewer's My Tasks (assigned to them) from CSV.
    /// Columns (header names, any case): `Name` (required), `Section` (a My
    /// Tasks section; else "Recently assigned"), `Start Date`, `Due Date`,
    /// `Description`, `Completed`. "Add tasks via Email" sends the pasted
    /// email as `Name,Description`.
    async fn import_my_tasks_csv(
        &self,
        ctx: &Context<'_>,
        input: ImportMyTasksCsvInput,
    ) -> async_graphql::Result<MyTasksImportResult> {
        let viewer = ctx.viewer_id()?;
        if input.csv.len() > MAX_CSV_BYTES {
            return Err(crate::context::gql_error(planio_core::Error::Invalid(
                "the CSV file is larger than 2 MB".into(),
            )));
        }
        let ws = input.workspace_id.to_string();
        let out = repo::import_csv(ctx.db(), &viewer, &ws, &input.csv)
            .await
            .gql()?;
        let rid = &input.request_id;
        let key = scope(&ws, &viewer);
        for (t, tt) in &out.tasks {
            ctx.bus().emit("taskUpdated", &ws, rid, "", t);
            ctx.bus().emit("teammateTaskCreated", &ws, rid, &key, tt);
        }
        Ok(MyTasksImportResult {
            workspace_id: input.workspace_id,
            tasks_created: i32::try_from(out.tasks.len()).unwrap_or(i32::MAX),
            task_ids: out.tasks.iter().map(|(t, _)| ID(t.id.clone())).collect(),
        })
    }
}
