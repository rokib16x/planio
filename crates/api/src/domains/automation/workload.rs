//! The workload view: `workload`, `setWorkloadCapacity`,
//! `rescheduleWorkloadTask` and `workloadCapacityChanged`.

use async_graphql::{Context, ID, InputObject, Object, Subscription};
use futures::Stream;
use planio_core::repo::{
    automation::workload::{self as repo, Capacity, WorkloadFilter},
    collab::roles::{Role, require_role, role_of},
    planning,
    util::ensure_member,
};

use super::{
    Subject, flush,
    recurrence::parse_day,
    types::{CapacityUnit, WorkloadCapacity, WorkloadObject},
    visible_only,
};
use crate::{
    context::{CtxExt, GqlResult, gql_error},
    generated::objects::Task,
    subscription::{Scope, subscribe},
};

#[derive(Default)]
pub struct WorkloadQuery;

#[Object]
impl WorkloadQuery {
    /// Each person's assigned incomplete tasks per day and week between
    /// `from` and `to` (YYYY-MM-DD, at most 120 days), against their capacity.
    /// `projectIds` / `teammateIds` narrow it (empty = all).
    async fn workload(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
        from: String,
        to: String,
        #[graphql(default)] project_ids: Vec<ID>,
        #[graphql(default)] teammate_ids: Vec<ID>,
    ) -> async_graphql::Result<WorkloadObject> {
        let viewer = ctx.viewer_id()?;
        ensure_member(ctx.db(), &viewer, &workspace_id)
            .await
            .gql()?;
        for p in &project_ids {
            planning::project_access(ctx.db(), &viewer, p).await.gql()?;
        }
        let (from, to) = (parse_day(&from, "from")?, parse_day(&to, "to")?);
        Ok(repo::workload(
            ctx.db(),
            &viewer,
            &workspace_id,
            from,
            to,
            WorkloadFilter {
                project_ids: project_ids.into_iter().map(|i| i.0).collect(),
                teammate_ids: teammate_ids.into_iter().map(|i| i.0).collect(),
            },
        )
        .await
        .gql()?
        .into())
    }
}

#[derive(InputObject)]
pub struct SetWorkloadCapacityInput {
    pub workspace_id: ID,
    pub teammate_id: ID,
    pub unit: CapacityUnit,
    pub per_week: f64,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct RescheduleWorkloadTaskInput {
    pub task_id: ID,
    pub workspace_id: ID,
    /// The new due day (YYYY-MM-DD); the start date moves with it.
    pub due_date: Option<String>,
    pub assignee_id: Option<ID>,
    /// Unassign (wins over `assigneeId`).
    pub clear_assignee: Option<bool>,
    pub request_id: String,
}

#[derive(Default)]
pub struct WorkloadMutation;

#[Object]
impl WorkloadMutation {
    /// A teammate's weekly capacity (they may set their own; admins anyone's).
    async fn set_workload_capacity(
        &self,
        ctx: &Context<'_>,
        input: SetWorkloadCapacityInput,
    ) -> async_graphql::Result<WorkloadCapacity> {
        let viewer = ctx.viewer_id()?;
        let db = ctx.db();
        if viewer == input.teammate_id.0 {
            require_role(db, &viewer, &input.workspace_id, Role::Member)
                .await
                .gql()?;
        } else {
            require_role(db, &viewer, &input.workspace_id, Role::Admin)
                .await
                .gql()?;
        }
        if role_of(db, &input.teammate_id, &input.workspace_id)
            .await
            .gql()?
            .is_none()
        {
            return Err(gql_error(planio_core::Error::Invalid(
                "the teammate is not in this workspace".into(),
            )));
        }
        let (cap, out) = repo::set_capacity(
            db,
            &input.workspace_id,
            &input.teammate_id,
            input.unit.as_str(),
            input.per_week,
        )
        .await
        .gql()?;
        flush(ctx, out, &input.request_id);
        Ok(cap.into())
    }

    /// Drag on the workload grid: move the task to another person and / or day.
    async fn reschedule_workload_task(
        &self,
        ctx: &Context<'_>,
        input: RescheduleWorkloadTaskInput,
    ) -> async_graphql::Result<Task> {
        let viewer = ctx.viewer_id()?;
        let db = ctx.db();
        planning::task_write_access(db, &viewer, &input.task_id, &input.workspace_id)
            .await
            .gql()?;
        let due = input
            .due_date
            .as_deref()
            .map(|d| parse_day(d, "dueDate"))
            .transpose()?;
        let assignee = if input.clear_assignee == Some(true) {
            Some(None)
        } else {
            input.assignee_id.map(|a| Some(a.0))
        };
        let (task, out) = repo::reschedule(
            db,
            &viewer,
            &input.task_id,
            &input.workspace_id,
            due,
            assignee,
        )
        .await
        .gql()?;
        flush(ctx, out, &input.request_id);
        Ok(Task(task))
    }
}

#[derive(Default)]
pub struct WorkloadSubscription;

#[Subscription]
impl WorkloadSubscription {
    async fn workload_capacity_changed(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = WorkloadCapacity> + use<>> {
        let viewer = ctx.viewer_id()?;
        ensure_member(ctx.db(), &viewer, &workspace_id)
            .await
            .gql()?;
        let s = subscribe::<Capacity>(
            ctx.bus(),
            repo::CAPACITY_TOPIC,
            Scope::Workspace(&workspace_id),
            request_id,
        );
        Ok(visible_only(
            ctx.db().clone(),
            viewer,
            s,
            |_| Subject::Anyone,
            Into::into,
        ))
    }
}
