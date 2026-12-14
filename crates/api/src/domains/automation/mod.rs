//! Work management: recurring tasks, project rules, time tracking and the
//! workload view. Business logic lives in `planio_core::repo::automation`;
//! rules run in the server's background worker (`automation::worker`).
//!
//! Events: changes to tasks made by rules and schedulers go out on the usual
//! task topics under the request id `automation`. This domain's own topics:
//! `taskRepeatChanged`, `automationRulesChanged`, `automationRuleRan`,
//! `timeTrackingChanged`, `myTimerChanged` and `workloadCapacityChanged`.
//! Subscriptions re-check visibility per event (the task or project must be
//! visible to the subscriber).

use async_graphql::{Context, MergedObject, MergedSubscription};
use futures::{Stream, StreamExt};
use planio_core::{
    db::Db,
    repo::{automation::Outbox, planning::privacy},
};

use crate::context::CtxExt;

pub mod recurrence;
pub mod rules;
pub mod time;
pub mod types;
pub mod workload;

#[derive(MergedObject, Default)]
pub struct AutomationQuery(
    recurrence::RepeatQuery,
    rules::RulesQuery,
    time::TimeQuery,
    workload::WorkloadQuery,
);

#[derive(MergedObject, Default)]
pub struct AutomationMutation(
    recurrence::RepeatMutation,
    rules::RulesMutation,
    time::TimeMutation,
    workload::WorkloadMutation,
);

#[derive(MergedSubscription, Default)]
pub struct AutomationSubscription(
    recurrence::RepeatSubscription,
    rules::RulesSubscription,
    time::TimeSubscription,
    workload::WorkloadSubscription,
);

/// Broadcast a repo call's events as the caller's request.
pub(crate) fn flush(ctx: &Context<'_>, out: Outbox, request_id: &str) {
    out.flush_as(ctx.bus(), request_id);
}

/// What a live payload is about, for the per-subscriber visibility check.
pub(crate) enum Subject {
    Task(String),
    Project(String),
    Anyone,
}

/// Keep only the events whose subject the viewer may see.
pub(crate) fn visible_only<P, O>(
    db: Db,
    viewer: String,
    stream: impl Stream<Item = P> + Send + 'static,
    subject: fn(&P) -> Subject,
    map: fn(P) -> O,
) -> impl Stream<Item = O> + Send + 'static
where
    P: Send + 'static,
    O: Send + 'static,
{
    stream.filter_map(move |p| {
        let db = db.clone();
        let viewer = viewer.clone();
        async move {
            let ok = match subject(&p) {
                Subject::Task(id) => privacy::task_visible(&db, &viewer, &id)
                    .await
                    .unwrap_or(false),
                Subject::Project(id) => privacy::project_visible(&db, &viewer, &id)
                    .await
                    .unwrap_or(false),
                Subject::Anyone => true,
            };
            ok.then(|| map(p))
        }
    })
}
