//! Custom field values.

use async_graphql::{Context, ID, InputObject, Object, SimpleObject};
use planio_core::repo::{
    fields::{self as repo, values},
    planning::project_access,
    util::ensure_member,
};
use serde::{Deserialize, Serialize};

use super::{
    TASK_FIELD_VALUES_CHANGED,
    types::{CustomField, CustomFieldValueInput, TaskFieldValue},
};
use crate::context::{CtxExt, GqlResult};

/// The fields shown on a task and its values.
#[derive(SimpleObject)]
pub struct TaskCustomFields {
    pub task_id: ID,
    /// The fields of the task's projects (in project order), then other
    /// fields it has a value for.
    pub fields: Vec<CustomField>,
    pub values: Vec<TaskFieldValue>,
}

/// A task/field pair (a cleared value).
#[derive(SimpleObject, Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskFieldRef {
    pub task_id: ID,
    pub field_id: ID,
}

/// What `taskFieldValuesChanged` carries (and what the bus stores; the
/// subscription drops the tasks a subscriber may not see).
#[derive(SimpleObject, Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskFieldValuesChange {
    pub values: Vec<TaskFieldValue>,
    pub cleared: Vec<TaskFieldRef>,
}

#[derive(Default)]
pub struct FieldValuesQuery;

#[Object]
impl FieldValuesQuery {
    /// Values of the given tasks (only tasks the viewer may see).
    async fn task_field_values(
        &self,
        ctx: &Context<'_>,
        task_ids: Vec<ID>,
    ) -> async_graphql::Result<Vec<TaskFieldValue>> {
        let viewer = ctx.viewer_id()?;
        if task_ids.len() > 2000 {
            return Err(async_graphql::Error::new("at most 2000 tasks"));
        }
        let ids: Vec<String> = task_ids.into_iter().map(|i| i.0).collect();
        let rows = repo::values_for_tasks(ctx.db(), &viewer, &ids)
            .await
            .gql()?;
        Ok(rows.into_iter().map(Into::into).collect())
    }

    /// Values of a project's tasks and subtasks.
    async fn project_field_values(
        &self,
        ctx: &Context<'_>,
        project_id: ID,
    ) -> async_graphql::Result<Vec<TaskFieldValue>> {
        let viewer = ctx.viewer_id()?;
        project_access(ctx.db(), &viewer, &project_id).await.gql()?;
        let rows = values::values_for_project(ctx.db(), &viewer, &project_id)
            .await
            .gql()?;
        Ok(rows.into_iter().map(Into::into).collect())
    }

    /// Values of the tasks in the viewer's My Tasks.
    async fn my_tasks_field_values(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
    ) -> async_graphql::Result<Vec<TaskFieldValue>> {
        let viewer = ctx.viewer_id()?;
        ensure_member(ctx.db(), &viewer, &workspace_id)
            .await
            .gql()?;
        let rows = values::values_for_my_tasks(ctx.db(), &viewer, &workspace_id)
            .await
            .gql()?;
        Ok(rows.into_iter().map(Into::into).collect())
    }

    /// The fields and values of one task (task detail).
    async fn task_custom_fields(
        &self,
        ctx: &Context<'_>,
        task_id: ID,
    ) -> async_graphql::Result<TaskCustomFields> {
        let viewer = ctx.viewer_id()?;
        let fields = values::task_fields(ctx.db(), &viewer, &task_id)
            .await
            .gql()?;
        let vals = repo::values_for_tasks(ctx.db(), &viewer, std::slice::from_ref(&task_id.0))
            .await
            .gql()?;
        Ok(TaskCustomFields {
            task_id,
            fields: fields.into_iter().map(Into::into).collect(),
            values: vals.into_iter().map(Into::into).collect(),
        })
    }
}

#[derive(InputObject)]
pub struct SetTaskFieldValueInput {
    pub task_id: ID,
    pub field_id: ID,
    pub workspace_id: ID,
    /// Empty (or omitted) clears the value.
    #[graphql(default)]
    pub value: CustomFieldValueInput,
    pub request_id: String,
}

/// The stored value (null when cleared).
#[derive(SimpleObject)]
pub struct SetTaskFieldValuePayload {
    pub task_id: ID,
    pub field_id: ID,
    pub value: Option<TaskFieldValue>,
}

/// Broadcast changed values (one event).
pub(crate) fn emit_values(
    ctx: &Context<'_>,
    workspace_id: &str,
    request_id: &str,
    change: &TaskFieldValuesChange,
) {
    if change.values.is_empty() && change.cleared.is_empty() {
        return;
    }
    use crate::context::CtxExt as _;
    ctx.bus().emit(
        TASK_FIELD_VALUES_CHANGED,
        workspace_id,
        request_id,
        "",
        change,
    );
}

#[derive(Default)]
pub struct FieldValuesMutation;

#[Object]
impl FieldValuesMutation {
    /// Set (or clear) a task's value of a field. The value must fit the
    /// field's type; the viewer must be able to change the task.
    async fn set_task_field_value(
        &self,
        ctx: &Context<'_>,
        input: SetTaskFieldValueInput,
    ) -> async_graphql::Result<SetTaskFieldValuePayload> {
        let viewer = ctx.viewer_id()?;
        let v = repo::set_field_value_as(
            ctx.db(),
            &viewer,
            &input.workspace_id,
            &input.task_id,
            &input.field_id,
            &input.value.into(),
        )
        .await
        .gql()?;
        let value: Option<TaskFieldValue> = v.map(Into::into);
        let change = match &value {
            Some(v) => TaskFieldValuesChange {
                values: vec![v.clone()],
                cleared: vec![],
            },
            None => TaskFieldValuesChange {
                values: vec![],
                cleared: vec![TaskFieldRef {
                    task_id: input.task_id.clone(),
                    field_id: input.field_id.clone(),
                }],
            },
        };
        emit_values(ctx, &input.workspace_id, &input.request_id, &change);
        Ok(SetTaskFieldValuePayload {
            task_id: input.task_id,
            field_id: input.field_id,
            value,
        })
    }
}
