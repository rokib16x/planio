//! Fields domain group: custom fields (workspace library and project fields,
//! options, values), saved views and bulk task actions. Business logic lives
//! in `planio_core::repo::fields`.
//!
//! Events (one per change; subscribers get only what they may see):
//! - `customFieldsChanged(workspaceId:)`: a field definition, its options, a
//!   project's field list or column settings changed → re-read the fields;
//! - `taskFieldValuesChanged(workspaceId:)`: values were set or cleared (one
//!   event for a whole batch), filtered per subscriber by task privacy;
//! - `savedViewsChanged(workspaceId:)`: a view was created, changed or
//!   deleted (personal views only reach their owner);
//! - `tasksBulkChanged(workspaceId:)`: one event per bulk action, re-read for
//!   each subscriber (tasks, My Tasks and project rows, values).

use async_graphql::{Context, MergedObject, MergedSubscription};

pub mod bulk;
pub mod defs;
pub mod live;
pub mod types;
pub mod values;
pub mod views;

use crate::context::CtxExt;

#[derive(MergedObject, Default)]
pub struct FieldsQuery(
    defs::FieldDefsQuery,
    values::FieldValuesQuery,
    views::SavedViewsQuery,
);

#[derive(MergedObject, Default)]
pub struct FieldsMutation(
    defs::FieldDefsMutation,
    values::FieldValuesMutation,
    views::SavedViewsMutation,
    bulk::BulkMutation,
);

#[derive(MergedSubscription, Default)]
pub struct FieldsSubscription(live::FieldsLiveSubscription);

pub(crate) const CUSTOM_FIELDS_CHANGED: &str = "customFieldsChanged";
pub(crate) const TASK_FIELD_VALUES_CHANGED: &str = "taskFieldValuesChanged";
pub(crate) const SAVED_VIEWS_CHANGED: &str = "savedViewsChanged";
pub(crate) const TASKS_BULK_CHANGED: &str = "tasksBulkChanged";

/// `customFieldsChanged`.
pub(crate) fn emit_fields(
    ctx: &Context<'_>,
    workspace_id: &str,
    project_id: Option<&str>,
    field_id: Option<&str>,
    request_id: &str,
) {
    ctx.bus().emit(
        CUSTOM_FIELDS_CHANGED,
        workspace_id,
        request_id,
        "",
        &types::CustomFieldsChange {
            workspace_id: workspace_id.into(),
            project_id: project_id.map(Into::into),
            field_id: field_id.map(Into::into),
        },
    );
}
