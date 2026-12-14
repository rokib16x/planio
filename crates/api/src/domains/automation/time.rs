//! Time tracking: estimates, timers, entries, totals and the project report.
//! Reads need the task (or project) to be visible; writes need write access
//! to the task; entries are edited and deleted by their author only.

use async_graphql::{Context, ID, InputObject, Object, Subscription};
use futures::Stream;
use planio_core::repo::{
    automation::time::{self as repo, TimeChange, TimerChange},
    planning::{self as planning, privacy},
    util::ensure_member,
};

use super::{
    Subject, flush,
    recurrence::parse_day,
    types::{
        MyTimeTotalsObject, MyTimerChange, RunningTimerObject, TaskTimeTotalsObject,
        TimeEntryObject, TimeReportRow, TimeTrackingChange,
    },
    visible_only,
};
use crate::{
    context::{CtxExt, GqlResult, gql_error},
    subscription::{Scope, subscribe},
};

fn minutes_to_seconds(m: i32) -> async_graphql::Result<i32> {
    m.checked_mul(60)
        .ok_or_else(|| gql_error(planio_core::Error::Invalid("too many minutes".into())))
}

#[derive(Default)]
pub struct TimeQuery;

#[Object]
impl TimeQuery {
    /// Time entries of a task, newest first.
    async fn task_time_entries(
        &self,
        ctx: &Context<'_>,
        task_id: ID,
    ) -> async_graphql::Result<Vec<TimeEntryObject>> {
        let viewer = ctx.viewer_id()?;
        privacy::ensure_task_visible(ctx.db(), &viewer, &task_id)
            .await
            .gql()?;
        Ok(repo::entries(ctx.db(), &task_id)
            .await
            .gql()?
            .into_iter()
            .map(Into::into)
            .collect())
    }

    /// Estimate and tracked time of a task.
    async fn task_time_totals(
        &self,
        ctx: &Context<'_>,
        task_id: ID,
    ) -> async_graphql::Result<TaskTimeTotalsObject> {
        let viewer = ctx.viewer_id()?;
        privacy::ensure_task_visible(ctx.db(), &viewer, &task_id)
            .await
            .gql()?;
        Ok(repo::task_totals(ctx.db(), &task_id).await.gql()?.into())
    }

    /// Totals of every task of the workspace with an estimate or tracked time
    /// that the viewer may see (the list's time column).
    async fn workspace_time_totals(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
    ) -> async_graphql::Result<Vec<TaskTimeTotalsObject>> {
        let viewer = ctx.viewer_id()?;
        ensure_member(ctx.db(), &viewer, &workspace_id)
            .await
            .gql()?;
        Ok(repo::workspace_totals(ctx.db(), &viewer, &workspace_id)
            .await
            .gql()?
            .into_iter()
            .map(Into::into)
            .collect())
    }

    /// The viewer's running timer (it survives reloads and devices).
    async fn my_running_timer(
        &self,
        ctx: &Context<'_>,
    ) -> async_graphql::Result<Option<RunningTimerObject>> {
        let viewer = ctx.viewer_id()?;
        Ok(repo::running_timer(ctx.db(), &viewer)
            .await
            .gql()?
            .map(Into::into))
    }

    /// Estimates and tracked time of the viewer's incomplete tasks, and what
    /// they logged this week.
    async fn my_time_totals(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
    ) -> async_graphql::Result<MyTimeTotalsObject> {
        let viewer = ctx.viewer_id()?;
        ensure_member(ctx.db(), &viewer, &workspace_id)
            .await
            .gql()?;
        Ok(repo::my_totals(ctx.db(), &viewer, &workspace_id)
            .await
            .gql()?
            .into())
    }

    /// Tracked time on the project by person and week (`from`/`to` YYYY-MM-DD).
    async fn project_time_report(
        &self,
        ctx: &Context<'_>,
        project_id: ID,
        from: String,
        to: String,
    ) -> async_graphql::Result<Vec<TimeReportRow>> {
        let viewer = ctx.viewer_id()?;
        planning::project_access(ctx.db(), &viewer, &project_id)
            .await
            .gql()?;
        let (from, to) = (parse_day(&from, "from")?, parse_day(&to, "to")?);
        Ok(repo::project_report(ctx.db(), &project_id, from, to)
            .await
            .gql()?
            .into_iter()
            .map(Into::into)
            .collect())
    }

    /// The project's time entries in the range as CSV (one row per entry).
    async fn project_time_report_csv(
        &self,
        ctx: &Context<'_>,
        project_id: ID,
        from: String,
        to: String,
    ) -> async_graphql::Result<String> {
        let viewer = ctx.viewer_id()?;
        planning::project_access(ctx.db(), &viewer, &project_id)
            .await
            .gql()?;
        let (from, to) = (parse_day(&from, "from")?, parse_day(&to, "to")?);
        repo::project_report_csv(ctx.db(), &project_id, from, to)
            .await
            .gql()
    }
}

#[derive(InputObject)]
pub struct SetTaskEstimateInput {
    pub task_id: ID,
    pub workspace_id: ID,
    /// `null` clears the estimate.
    pub minutes: Option<i32>,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct StartTimerInput {
    pub task_id: ID,
    pub workspace_id: ID,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct StopTimerInput {
    pub request_id: String,
}

#[derive(InputObject)]
pub struct LogTimeInput {
    pub task_id: ID,
    pub workspace_id: ID,
    /// YYYY-MM-DD.
    pub date: String,
    pub minutes: i32,
    #[graphql(default)]
    pub note: String,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct UpdateTimeEntryInput {
    pub id: ID,
    pub date: Option<String>,
    pub minutes: Option<i32>,
    pub note: Option<String>,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct DeleteTimeEntryInput {
    pub id: ID,
    pub request_id: String,
}

#[derive(Default)]
pub struct TimeMutation;

#[Object]
impl TimeMutation {
    async fn set_task_estimate(
        &self,
        ctx: &Context<'_>,
        input: SetTaskEstimateInput,
    ) -> async_graphql::Result<TaskTimeTotalsObject> {
        let viewer = ctx.viewer_id()?;
        planning::task_write_access(ctx.db(), &viewer, &input.task_id, &input.workspace_id)
            .await
            .gql()?;
        let (totals, out) = repo::set_estimate(
            ctx.db(),
            &viewer,
            &input.task_id,
            &input.workspace_id,
            input.minutes,
        )
        .await
        .gql()?;
        flush(ctx, out, &input.request_id);
        Ok(totals.into())
    }

    /// Start a timer on the task (the viewer's running timer stops first).
    async fn start_timer(
        &self,
        ctx: &Context<'_>,
        input: StartTimerInput,
    ) -> async_graphql::Result<TimeEntryObject> {
        let viewer = ctx.viewer_id()?;
        planning::task_write_access(ctx.db(), &viewer, &input.task_id, &input.workspace_id)
            .await
            .gql()?;
        let (entry, out) =
            repo::start_timer(ctx.db(), &viewer, &input.task_id, &input.workspace_id)
                .await
                .gql()?;
        flush(ctx, out, &input.request_id);
        Ok(entry.into())
    }

    /// Stop the viewer's running timer (`null` when none ran).
    async fn stop_timer(
        &self,
        ctx: &Context<'_>,
        input: StopTimerInput,
    ) -> async_graphql::Result<Option<TimeEntryObject>> {
        let viewer = ctx.viewer_id()?;
        let (entry, out) = repo::stop_timer(ctx.db(), &viewer).await.gql()?;
        flush(ctx, out, &input.request_id);
        Ok(entry.map(Into::into))
    }

    /// Log time manually.
    async fn log_time(
        &self,
        ctx: &Context<'_>,
        input: LogTimeInput,
    ) -> async_graphql::Result<TimeEntryObject> {
        let viewer = ctx.viewer_id()?;
        planning::task_write_access(ctx.db(), &viewer, &input.task_id, &input.workspace_id)
            .await
            .gql()?;
        let date = parse_day(&input.date, "date")?;
        let (entry, out) = repo::log_time(
            ctx.db(),
            &viewer,
            &input.task_id,
            &input.workspace_id,
            date,
            minutes_to_seconds(input.minutes)?,
            &input.note,
        )
        .await
        .gql()?;
        flush(ctx, out, &input.request_id);
        Ok(entry.into())
    }

    async fn update_time_entry(
        &self,
        ctx: &Context<'_>,
        input: UpdateTimeEntryInput,
    ) -> async_graphql::Result<TimeEntryObject> {
        let viewer = ctx.viewer_id()?;
        let cur = repo::entry(ctx.db(), &input.id).await.gql()?;
        planning::task_write_access(ctx.db(), &viewer, &cur.task_id, &cur.workspace_id)
            .await
            .gql()?;
        let date = input.date.map(|d| parse_day(&d, "date")).transpose()?;
        let seconds = input.minutes.map(minutes_to_seconds).transpose()?;
        let (entry, out) =
            repo::update_entry(ctx.db(), &viewer, &input.id, date, seconds, input.note)
                .await
                .gql()?;
        flush(ctx, out, &input.request_id);
        Ok(entry.into())
    }

    async fn delete_time_entry(
        &self,
        ctx: &Context<'_>,
        input: DeleteTimeEntryInput,
    ) -> async_graphql::Result<TimeEntryObject> {
        let viewer = ctx.viewer_id()?;
        let cur = repo::entry(ctx.db(), &input.id).await.gql()?;
        privacy::ensure_task_visible(ctx.db(), &viewer, &cur.task_id)
            .await
            .gql()?;
        let (entry, out) = repo::delete_entry(ctx.db(), &viewer, &input.id)
            .await
            .gql()?;
        flush(ctx, out, &input.request_id);
        Ok(entry.into())
    }
}

#[derive(Default)]
pub struct TimeSubscription;

#[Subscription]
impl TimeSubscription {
    /// A task's estimate or tracked time changed.
    async fn time_tracking_changed(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = TimeTrackingChange> + use<>> {
        let viewer = ctx.viewer_id()?;
        ensure_member(ctx.db(), &viewer, &workspace_id)
            .await
            .gql()?;
        let s = subscribe::<TimeChange>(
            ctx.bus(),
            repo::TOPIC,
            Scope::Workspace(&workspace_id),
            request_id,
        );
        Ok(visible_only(
            ctx.db().clone(),
            viewer,
            s,
            |c| Subject::Task(c.task_id.clone()),
            |c| TimeTrackingChange {
                task_id: ID(c.task_id),
                totals: c.totals.into(),
            },
        ))
    }

    /// The viewer's timer started or stopped (in another tab or device).
    async fn my_timer_changed(
        &self,
        ctx: &Context<'_>,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = MyTimerChange> + use<>> {
        let viewer = ctx.viewer_id()?;
        let s = subscribe::<TimerChange>(
            ctx.bus(),
            repo::TIMER_TOPIC,
            Scope::Key(&viewer),
            request_id,
        );
        Ok(visible_only(
            ctx.db().clone(),
            viewer,
            s,
            |_| Subject::Anyone,
            |c| MyTimerChange {
                running: c.running.map(Into::into),
            },
        ))
    }
}
