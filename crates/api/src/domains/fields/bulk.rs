//! Bulk task actions: one transaction, one broadcast (`tasksBulkChanged`).

use async_graphql::{Context, Enum, ID, InputObject, Object, SimpleObject};
use planio_core::{
    db::Db,
    models,
    repo::fields::{
        self as fields_repo,
        bulk::{self as repo, BulkAction, BulkResult},
    },
};
use serde::{Deserialize, Serialize};

use super::{
    TASKS_BULK_CHANGED,
    types::{CustomFieldValueInput, TaskFieldValue},
};
use crate::{
    context::{CtxExt, GqlResult, gql_error},
    generated::objects::{ProjectTask, Task, TeammateTask},
    scalars::Time,
};

/// What a bulk action does.
#[derive(Enum, Copy, Clone, Eq, PartialEq, Debug)]
pub enum BulkTaskActionType {
    /// `assigneeId` (null unassigns).
    Assign,
    /// `dueDate` (null clears; the due time is cleared).
    SetDueDate,
    /// `fieldId` + `value` (empty clears).
    SetFieldValue,
    /// `tagIds`.
    AddTags,
    RemoveTags,
    /// `sectionId`: a project section (tasks are added to that project; with
    /// `fromProjectId` they leave that project: "move to project") or one of
    /// your My Tasks sections.
    Move,
    /// `completed`.
    SetCompleted,
    /// `priorityId` (null clears).
    SetPriority,
    Duplicate,
    /// To the trash; undo with `bulkUndeleteTasks`.
    Delete,
}

#[derive(InputObject)]
pub struct BulkTaskActionInput {
    #[graphql(name = "type")]
    pub kind: BulkTaskActionType,
    pub assignee_id: Option<ID>,
    pub due_date: Option<Time>,
    pub field_id: Option<ID>,
    pub value: Option<CustomFieldValueInput>,
    #[graphql(default)]
    pub tag_ids: Vec<ID>,
    pub section_id: Option<ID>,
    pub from_project_id: Option<ID>,
    pub completed: Option<bool>,
    pub priority_id: Option<ID>,
}

fn required<T>(v: Option<T>, name: &str) -> async_graphql::Result<T> {
    v.ok_or_else(|| {
        gql_error(planio_core::Error::Invalid(format!(
            "this action needs `{name}`"
        )))
    })
}

impl TryFrom<BulkTaskActionInput> for BulkAction {
    type Error = async_graphql::Error;
    fn try_from(i: BulkTaskActionInput) -> async_graphql::Result<Self> {
        let ids = |v: Vec<ID>| v.into_iter().map(|x| x.0).collect::<Vec<_>>();
        Ok(match i.kind {
            BulkTaskActionType::Assign => BulkAction::Assign {
                assignee_id: i.assignee_id.map(|a| a.0),
            },
            BulkTaskActionType::SetDueDate => BulkAction::SetDueDate {
                due_date: i.due_date.map(|t| t.0),
            },
            BulkTaskActionType::SetFieldValue => BulkAction::SetFieldValue {
                field_id: required(i.field_id, "fieldId")?.0,
                value: i.value.unwrap_or_default().into(),
            },
            BulkTaskActionType::AddTags => BulkAction::AddTags {
                tag_ids: ids(i.tag_ids),
            },
            BulkTaskActionType::RemoveTags => BulkAction::RemoveTags {
                tag_ids: ids(i.tag_ids),
            },
            BulkTaskActionType::Move => BulkAction::Move {
                section_id: required(i.section_id, "sectionId")?.0,
                from_project_id: i.from_project_id.map(|p| p.0),
            },
            BulkTaskActionType::SetCompleted => BulkAction::SetCompleted {
                completed: required(i.completed, "completed")?,
            },
            BulkTaskActionType::SetPriority => BulkAction::SetPriority {
                priority_id: i.priority_id.map(|p| p.0),
            },
            BulkTaskActionType::Duplicate => BulkAction::Duplicate,
            BulkTaskActionType::Delete => BulkAction::Delete,
        })
    }
}

#[derive(InputObject)]
pub struct BulkUpdateTasksInput {
    pub workspace_id: ID,
    /// In the order the tasks should keep (moves append them in this order).
    pub task_ids: Vec<ID>,
    pub action: BulkTaskActionInput,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct BulkUndeleteTasksInput {
    pub workspace_id: ID,
    pub task_ids: Vec<ID>,
    pub request_id: String,
}

/// The tasks a bulk action changed, as the viewer sees them: re-read tasks,
/// their My Tasks and project rows and values, plus what was removed.
#[derive(SimpleObject)]
pub struct BulkTasksChange {
    pub task_ids: Vec<ID>,
    /// Copies made by `DUPLICATE`.
    pub created_task_ids: Vec<ID>,
    /// Tasks moved to the trash by `DELETE`.
    pub deleted_task_ids: Vec<ID>,
    pub tasks: Vec<Task>,
    pub teammate_tasks: Vec<TeammateTask>,
    pub project_tasks: Vec<ProjectTask>,
    pub removed_teammate_task_ids: Vec<ID>,
    pub removed_project_task_ids: Vec<ID>,
    pub field_values: Vec<TaskFieldValue>,
}

/// The bus payload of `tasksBulkChanged`.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub(crate) struct BulkEvent {
    pub result: BulkResult,
}

/// Re-read a bulk result for `viewer` (only what they may see).
pub(crate) async fn resolve(
    db: &Db,
    viewer: &str,
    r: &BulkResult,
) -> planio_core::Result<BulkTasksChange> {
    let ids = &r.task_ids;
    let tasks: Vec<models::Task> = sqlx::query_as(
        "SELECT * FROM tasks WHERE id = ANY($1) AND planio_task_visible(id, $2) ORDER BY id",
    )
    .bind(ids)
    .bind(viewer)
    .fetch_all(db)
    .await?;
    let visible: Vec<String> = tasks.iter().map(|t| t.id.clone()).collect();
    let teammate_tasks: Vec<models::TeammateTask> =
        sqlx::query_as("SELECT * FROM teammate_tasks WHERE task_id = ANY($1) ORDER BY id")
            .bind(&visible)
            .fetch_all(db)
            .await?;
    let project_tasks: Vec<models::ProjectTask> = sqlx::query_as(
        "SELECT * FROM project_tasks WHERE task_id = ANY($1) AND planio_project_visible(project_id, $2) ORDER BY id",
    )
    .bind(&visible)
    .bind(viewer)
    .fetch_all(db)
    .await?;
    let values = fields_repo::values_for_tasks(db, viewer, &visible).await?;
    let id = |v: &Vec<String>| v.iter().cloned().map(ID).collect::<Vec<_>>();
    // Deleted tasks are only named when the viewer could see them.
    let deleted: Vec<String> = if r.deleted_task_ids.is_empty() {
        Vec::new()
    } else {
        sqlx::query_scalar(
            "SELECT id FROM tasks WHERE id = ANY($1) AND planio_task_visible(id, $2) ORDER BY id",
        )
        .bind(&r.deleted_task_ids)
        .bind(viewer)
        .fetch_all(db)
        .await?
    };
    Ok(BulkTasksChange {
        task_ids: id(&visible),
        created_task_ids: r
            .created_task_ids
            .iter()
            .filter(|t| visible.contains(t))
            .cloned()
            .map(ID)
            .collect(),
        deleted_task_ids: id(&deleted),
        tasks: tasks.into_iter().map(Task).collect(),
        teammate_tasks: teammate_tasks.into_iter().map(TeammateTask).collect(),
        project_tasks: project_tasks.into_iter().map(ProjectTask).collect(),
        removed_teammate_task_ids: id(&r.removed_teammate_task_ids),
        removed_project_task_ids: id(&r.removed_project_task_ids),
        field_values: values.into_iter().map(Into::into).collect(),
    })
}

#[derive(Default)]
pub struct BulkMutation;

#[Object]
impl BulkMutation {
    /// Apply one action to many tasks (at most 500) in one transaction:
    /// every task is checked first (workspace member, task visible and
    /// writable) and nothing changes if any check fails. One
    /// `tasksBulkChanged` event is broadcast.
    async fn bulk_update_tasks(
        &self,
        ctx: &Context<'_>,
        input: BulkUpdateTasksInput,
    ) -> async_graphql::Result<BulkTasksChange> {
        let viewer = ctx.viewer_id()?;
        let action: BulkAction = input.action.try_into()?;
        let ids: Vec<String> = input.task_ids.into_iter().map(|i| i.0).collect();
        let res = repo::bulk_update(ctx.db(), &viewer, &input.workspace_id, &ids, &action)
            .await
            .gql()?;
        ctx.bus().emit(
            TASKS_BULK_CHANGED,
            &input.workspace_id,
            &input.request_id,
            "",
            &BulkEvent {
                result: res.clone(),
            },
        );
        resolve(ctx.db(), &viewer, &res).await.gql()
    }

    /// Undo a bulk delete: restore the tasks where they were.
    async fn bulk_undelete_tasks(
        &self,
        ctx: &Context<'_>,
        input: BulkUndeleteTasksInput,
    ) -> async_graphql::Result<BulkTasksChange> {
        let viewer = ctx.viewer_id()?;
        let ids: Vec<String> = input.task_ids.into_iter().map(|i| i.0).collect();
        let res = repo::undelete_tasks(ctx.db(), &viewer, &input.workspace_id, &ids)
            .await
            .gql()?;
        ctx.bus().emit(
            TASKS_BULK_CHANGED,
            &input.workspace_id,
            &input.request_id,
            "",
            &BulkEvent {
                result: res.clone(),
            },
        );
        resolve(ctx.db(), &viewer, &res).await.gql()
    }
}
