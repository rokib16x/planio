//! Manual order: lists are kept in a shared, persistent order rather than by
//! creation time. One `move*` mutation per ordered list; each places one row
//! after/before a neighbour of the target list in one transaction
//! (`planio_core::repo::ordering`) and returns the moved row first, followed
//! by any rows of the list that had to be renumbered.
//!
//! Every changed row is broadcast on the list's existing `*Updated` topic with
//! that topic's usual scope, so other tabs and teammates see the new order
//! through the subscriptions they already have.

use async_graphql::{Context, ID, InputObject, Object};
use planio_core::repo::ordering as repo;

use super::{
    sections::teammate_task_section::key as section_key, tasks::teammate_task::scope as task_scope,
};
use crate::{
    context::{CtxExt, GqlResult},
    generated::objects::{
        ProjectTask, ProjectTaskSection, Task, TeammateTask, TeammateTaskSection,
    },
};

/// Shared neighbour fields of the move inputs: `afterId` wins when both are
/// set; with neither the row goes to the end of the list.
fn neighbours<'a>(
    after: &'a Option<ID>,
    before: &'a Option<ID>,
) -> (Option<&'a str>, Option<&'a str>) {
    (
        after.as_ref().map(|i| i.as_str()),
        before.as_ref().map(|i| i.as_str()),
    )
}

#[derive(InputObject)]
pub struct MoveTeammateTaskInput {
    pub id: ID,
    /// Target section (the current one to reorder within it).
    pub teammate_task_section_id: ID,
    /// Place the row right after this row of the target section.
    pub after_id: Option<ID>,
    /// Place the row right before this row of the target section.
    pub before_id: Option<ID>,
    pub workspace_id: ID,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct MoveProjectTaskInput {
    pub id: ID,
    /// Target section of the same project.
    pub project_task_section_id: ID,
    /// Place the row right after this row of the target section.
    pub after_id: Option<ID>,
    /// Place the row right before this row of the target section.
    pub before_id: Option<ID>,
    pub workspace_id: ID,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct MoveTeammateTaskSectionInput {
    pub id: ID,
    /// Place the section right after this section.
    pub after_id: Option<ID>,
    /// Place the section right before this section.
    pub before_id: Option<ID>,
    pub workspace_id: ID,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct MoveProjectTaskSectionInput {
    pub id: ID,
    /// Place the section right after this section.
    pub after_id: Option<ID>,
    /// Place the section right before this section.
    pub before_id: Option<ID>,
    pub workspace_id: ID,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct MoveSubtaskInput {
    /// The subtask (it stays under its parent).
    pub id: ID,
    /// Place it right after this subtask of the same parent.
    pub after_id: Option<ID>,
    /// Place it right before this subtask of the same parent.
    pub before_id: Option<ID>,
    pub workspace_id: ID,
    pub request_id: String,
}

#[derive(Default)]
pub struct OrderingMutation;

#[Object]
impl OrderingMutation {
    /// Move a My Tasks row within its section or into another section of the
    /// same teammate. Broadcast on `teammateTaskUpdated`.
    async fn move_teammate_task(
        &self,
        ctx: &Context<'_>,
        input: MoveTeammateTaskInput,
    ) -> async_graphql::Result<Vec<TeammateTask>> {
        let viewer = ctx.viewer_id()?;
        let (after, before) = neighbours(&input.after_id, &input.before_id);
        let moved = repo::move_teammate_task(
            ctx.db(),
            &viewer,
            &input.workspace_id,
            &input.id,
            &input.teammate_task_section_id,
            after,
            before,
        )
        .await
        .gql()?;
        let rows = moved.into_rows();
        for r in &rows {
            let scope = task_scope(&r.workspace_id, &r.teammate_id);
            ctx.bus().emit(
                "teammateTaskUpdated",
                &r.workspace_id,
                &input.request_id,
                &scope,
                r,
            );
        }
        Ok(rows.into_iter().map(TeammateTask).collect())
    }

    /// Move a project row within its section or into another section of the
    /// project. Broadcast on `projectTaskUpdated`.
    async fn move_project_task(
        &self,
        ctx: &Context<'_>,
        input: MoveProjectTaskInput,
    ) -> async_graphql::Result<Vec<ProjectTask>> {
        let viewer = ctx.viewer_id()?;
        let (after, before) = neighbours(&input.after_id, &input.before_id);
        let moved = repo::move_project_task(
            ctx.db(),
            &viewer,
            &input.workspace_id,
            &input.id,
            &input.project_task_section_id,
            after,
            before,
        )
        .await
        .gql()?;
        let rows = moved.into_rows();
        for r in &rows {
            ctx.bus().emit(
                "projectTaskUpdated",
                &input.workspace_id,
                &input.request_id,
                "",
                r,
            );
        }
        Ok(rows.into_iter().map(ProjectTask).collect())
    }

    /// Reorder a My Tasks section. Broadcast on `teammateTaskSectionUpdated`.
    async fn move_teammate_task_section(
        &self,
        ctx: &Context<'_>,
        input: MoveTeammateTaskSectionInput,
    ) -> async_graphql::Result<Vec<TeammateTaskSection>> {
        let viewer = ctx.viewer_id()?;
        let (after, before) = neighbours(&input.after_id, &input.before_id);
        let moved = repo::move_teammate_task_section(
            ctx.db(),
            &viewer,
            &input.workspace_id,
            &input.id,
            after,
            before,
        )
        .await
        .gql()?;
        let rows = moved.into_rows();
        for r in &rows {
            let key = section_key(&r.workspace_id, &r.teammate_id);
            ctx.bus().emit(
                "teammateTaskSectionUpdated",
                &r.workspace_id,
                &input.request_id,
                &key,
                r,
            );
        }
        Ok(rows.into_iter().map(Into::into).collect())
    }

    /// Reorder a project section. Broadcast on `projectTaskSectionUpdated`.
    async fn move_project_task_section(
        &self,
        ctx: &Context<'_>,
        input: MoveProjectTaskSectionInput,
    ) -> async_graphql::Result<Vec<ProjectTaskSection>> {
        let viewer = ctx.viewer_id()?;
        let (after, before) = neighbours(&input.after_id, &input.before_id);
        let moved = repo::move_project_task_section(
            ctx.db(),
            &viewer,
            &input.workspace_id,
            &input.id,
            after,
            before,
        )
        .await
        .gql()?;
        let rows = moved.into_rows();
        for r in &rows {
            ctx.bus().emit(
                "projectTaskSectionUpdated",
                &input.workspace_id,
                &input.request_id,
                "",
                r,
            );
        }
        Ok(rows.into_iter().map(Into::into).collect())
    }

    /// Reorder a subtask under its parent. Broadcast on `taskUpdated`.
    async fn move_subtask(
        &self,
        ctx: &Context<'_>,
        input: MoveSubtaskInput,
    ) -> async_graphql::Result<Vec<Task>> {
        let viewer = ctx.viewer_id()?;
        let (after, before) = neighbours(&input.after_id, &input.before_id);
        let moved = repo::move_subtask(
            ctx.db(),
            &viewer,
            &input.workspace_id,
            &input.id,
            after,
            before,
        )
        .await
        .gql()?;
        let rows = moved.into_rows();
        for r in &rows {
            ctx.bus()
                .emit("taskUpdated", &input.workspace_id, &input.request_id, "", r);
        }
        Ok(rows.into_iter().map(Task).collect())
    }
}
