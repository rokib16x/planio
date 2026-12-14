//! Recurring tasks: `taskRepeat`, `repeatingTaskIds`, `repeatPreview`,
//! `setTaskRepeat`, `clearTaskRepeat` and `taskRepeatChanged`.

use async_graphql::{Context, ID, InputObject, Object, Subscription};
use chrono::NaiveDate;
use futures::Stream;
use planio_core::{
    models::automation::{RepeatRule, upcoming},
    repo::{
        automation::recurrence::{self as repo, RecurrenceChange, SetRepeat},
        planning::{self as planning, privacy},
        util::ensure_member,
    },
};

use super::{
    Subject, flush,
    types::{RepeatMode, TaskRepeat, TaskRepeatChange},
    visible_only,
};
use crate::{
    context::{CtxExt, GqlResult, gql_error},
    scalars::Any,
    subscription::{Scope, subscribe},
};

pub(crate) fn parse_day(s: &str, field: &str) -> async_graphql::Result<NaiveDate> {
    NaiveDate::parse_from_str(s.trim(), "%Y-%m-%d").map_err(|_| {
        gql_error(planio_core::Error::Invalid(format!(
            "{field} must be YYYY-MM-DD, got `{s}`"
        )))
    })
}

fn parse_rule(v: &Any) -> async_graphql::Result<RepeatRule> {
    let mut rule: RepeatRule = serde_json::from_value(v.0.clone()).map_err(|e| {
        gql_error(planio_core::Error::Invalid(format!(
            "invalid repeat rule: {e}"
        )))
    })?;
    rule.validate()
        .map_err(|e| gql_error(planio_core::Error::Invalid(e)))?;
    Ok(rule)
}

/// The repeat with its next dates after the current occurrence (`last`).
fn with_upcoming(r: repo::Recurrence, last: Option<NaiveDate>) -> TaskRepeat {
    let rule: Option<RepeatRule> = serde_json::from_value(r.rule.clone()).ok();
    let (anchor, until, max, done) = (r.anchor_date, r.until_date, r.max_count, r.occurrences);
    let mut out = TaskRepeat::from(r);
    if let (Some(rule), Some(last)) = (rule, last) {
        out.upcoming = upcoming(&rule, anchor, last, until, max, done, 5)
            .into_iter()
            .map(|d| d.format("%Y-%m-%d").to_string())
            .collect();
    }
    out
}

async fn full(ctx: &Context<'_>, r: repo::Recurrence) -> async_graphql::Result<TaskRepeat> {
    let last = repo::current_day(ctx.db(), &r).await.gql()?;
    Ok(with_upcoming(r, Some(last)))
}

#[derive(Default)]
pub struct RepeatQuery;

#[Object]
impl RepeatQuery {
    /// How the task repeats (`null` when it doesn't).
    async fn task_repeat(
        &self,
        ctx: &Context<'_>,
        task_id: ID,
    ) -> async_graphql::Result<Option<TaskRepeat>> {
        let viewer = ctx.viewer_id()?;
        privacy::ensure_task_visible(ctx.db(), &viewer, &task_id)
            .await
            .gql()?;
        match repo::get(ctx.db(), &task_id).await.gql()? {
            Some(r) => Ok(Some(full(ctx, r).await?)),
            None => Ok(None),
        }
    }

    /// Ids of the workspace's repeating tasks the viewer may see (row icons).
    async fn repeating_task_ids(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
    ) -> async_graphql::Result<Vec<ID>> {
        let viewer = ctx.viewer_id()?;
        ensure_member(ctx.db(), &viewer, &workspace_id)
            .await
            .gql()?;
        Ok(repo::repeating_task_ids(ctx.db(), &viewer, &workspace_id)
            .await
            .gql()?
            .into_iter()
            .map(ID)
            .collect())
    }

    /// The next `count` dates (YYYY-MM-DD) of a repeat rule after `from`
    /// (which also sets the phase of "every N" intervals).
    async fn repeat_preview(
        &self,
        ctx: &Context<'_>,
        rule: Any,
        from: String,
        until_date: Option<String>,
        max_count: Option<i32>,
        #[graphql(default = 5)] count: i32,
    ) -> async_graphql::Result<Vec<String>> {
        ctx.viewer_id()?;
        let rule = parse_rule(&rule)?;
        let from = parse_day(&from, "from")?;
        let until = until_date.map(|u| parse_day(&u, "untilDate")).transpose()?;
        Ok(upcoming(
            &rule,
            from,
            from,
            until,
            max_count,
            1,
            count.clamp(1, 100) as usize,
        )
        .into_iter()
        .map(|d| d.format("%Y-%m-%d").to_string())
        .collect())
    }
}

#[derive(InputObject)]
pub struct SetTaskRepeatInput {
    pub task_id: ID,
    pub workspace_id: ID,
    pub mode: RepeatMode,
    /// `{ frequency: DAILY|WEEKLY|MONTHLY|YEARLY, interval?, weekdays?: [0-6],
    /// monthly?: { by: DAY_OF_MONTH, day } | { by: NTH_WEEKDAY, nth, weekday },
    /// month?, preset? }`.
    pub rule: Any,
    /// Last possible date (YYYY-MM-DD).
    pub until_date: Option<String>,
    /// Total number of occurrences, this one included.
    pub max_count: Option<i32>,
    #[graphql(default = true)]
    pub copy_subtasks: bool,
    /// IANA zone; defaults to the viewer's time-zone preference.
    pub time_zone: Option<String>,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct ClearTaskRepeatInput {
    pub task_id: ID,
    pub workspace_id: ID,
    pub request_id: String,
}

#[derive(Default)]
pub struct RepeatMutation;

#[Object]
impl RepeatMutation {
    /// Make a task repeat (or change how it repeats).
    async fn set_task_repeat(
        &self,
        ctx: &Context<'_>,
        input: SetTaskRepeatInput,
    ) -> async_graphql::Result<TaskRepeat> {
        let viewer = ctx.viewer_id()?;
        let db = ctx.db();
        planning::task_write_access(db, &viewer, &input.task_id, &input.workspace_id)
            .await
            .gql()?;
        let rule = parse_rule(&input.rule)?;
        let until = input
            .until_date
            .as_deref()
            .filter(|s| !s.is_empty())
            .map(|u| parse_day(u, "untilDate"))
            .transpose()?;
        let (rec, out) = repo::set(
            db,
            &viewer,
            &input.task_id,
            &input.workspace_id,
            SetRepeat {
                mode: input.mode.into(),
                rule,
                until_date: until,
                max_count: input.max_count,
                copy_subtasks: input.copy_subtasks,
                time_zone: input.time_zone,
            },
        )
        .await
        .gql()?;
        flush(ctx, out, &input.request_id);
        full(ctx, rec).await
    }

    /// Stop a task from repeating. True when it repeated.
    async fn clear_task_repeat(
        &self,
        ctx: &Context<'_>,
        input: ClearTaskRepeatInput,
    ) -> async_graphql::Result<bool> {
        let viewer = ctx.viewer_id()?;
        let db = ctx.db();
        planning::task_write_access(db, &viewer, &input.task_id, &input.workspace_id)
            .await
            .gql()?;
        let (had, out) = repo::clear(db, &input.task_id, &input.workspace_id)
            .await
            .gql()?;
        flush(ctx, out, &input.request_id);
        Ok(had)
    }
}

#[derive(Default)]
pub struct RepeatSubscription;

#[Subscription]
impl RepeatSubscription {
    /// A task of the workspace started or stopped repeating, or its rule changed.
    async fn task_repeat_changed(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = TaskRepeatChange> + use<>> {
        let viewer = ctx.viewer_id()?;
        ensure_member(ctx.db(), &viewer, &workspace_id)
            .await
            .gql()?;
        let s = subscribe::<RecurrenceChange>(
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
            |c| TaskRepeatChange {
                task_id: ID(c.task_id),
                repeat: c.recurrence.map(|r| with_upcoming(r, None)),
            },
        ))
    }
}
