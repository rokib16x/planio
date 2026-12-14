//! Task-level planning: timeline dates, kinds, dependencies, creating a task
//! on the timeline, duplicate, follow-up, make a subtask, convert to a
//! project, merge duplicates, and the print view.

use async_graphql::{Context, ID, InputObject, Object};
use planio_core::{
    models,
    repo::{
        planning::{self as repo, tasks as t, views},
        tasks as task_repo,
        workspace::projects as project_repo,
    },
};

use super::{
    emit_assignment, emit_planning_for_task, emit_project,
    types::{TaskDependencies, TaskDependency, TaskPrintView, TimelineTask},
};
use crate::{
    context::{CtxExt, GqlResult, gql_error},
    generated::{
        enums::TaskKind,
        objects::{Project, Task},
    },
    scalars::Time,
};

#[derive(Default)]
pub struct PlanningTaskQuery;

#[Object]
impl PlanningTaskQuery {
    /// The tasks a task is blocked by and the tasks it blocks.
    async fn task_dependencies(
        &self,
        ctx: &Context<'_>,
        task_id: ID,
    ) -> async_graphql::Result<TaskDependencies> {
        let viewer = ctx.viewer_id()?;
        repo::ensure_task_visible(ctx.db(), &viewer, &task_id)
            .await
            .gql()?;
        let (blocked_by, blocking) = views::task_dependencies(ctx.db(), &viewer, &task_id)
            .await
            .gql()?;
        Ok(TaskDependencies {
            task_id,
            blocked_by: blocked_by.into_iter().map(Into::into).collect(),
            blocking: blocking.into_iter().map(Into::into).collect(),
        })
    }

    /// A task as plain text for printing.
    async fn task_print(
        &self,
        ctx: &Context<'_>,
        task_id: ID,
    ) -> async_graphql::Result<TaskPrintView> {
        let viewer = ctx.viewer_id()?;
        let db = ctx.db();
        repo::ensure_task_visible(db, &viewer, &task_id)
            .await
            .gql()?;
        let ws = task_repo::task_workspace_ids(db, &task_id).await.gql()?;
        let mut member = ws.is_empty();
        for w in &ws {
            if planio_core::repo::util::ensure_member(db, &viewer, w)
                .await
                .is_ok()
            {
                member = true;
            }
        }
        if !member {
            return Err(gql_error(planio_core::Error::Forbidden));
        }
        Ok(views::task_print(db, &viewer, &task_id).await.gql()?.into())
    }
}

#[derive(InputObject)]
pub struct SetTaskDatesInput {
    pub task_id: ID,
    pub workspace_id: ID,
    pub start_date: Option<Time>,
    pub due_date: Option<Time>,
    pub clear_start_date: Option<bool>,
    pub clear_due_date: Option<bool>,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct SetTaskKindInput {
    pub task_id: ID,
    pub workspace_id: ID,
    pub kind: TaskKind,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct CreateTaskDependencyInput {
    /// The task that waits.
    pub task_id: ID,
    /// The task it waits on.
    pub depends_on_task_id: ID,
    pub workspace_id: ID,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct DeleteTaskDependencyInput {
    pub id: ID,
    pub workspace_id: ID,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct CreateTimelineTaskInput {
    pub project_id: ID,
    pub project_task_section_id: ID,
    pub name: String,
    pub start_date: Option<Time>,
    pub due_date: Option<Time>,
    pub workspace_id: ID,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct DuplicateTaskInput {
    pub task_id: ID,
    pub workspace_id: ID,
    pub name: String,
    #[graphql(default)]
    pub assignee: bool,
    #[graphql(default)]
    pub description: bool,
    #[graphql(default)]
    pub subtasks: bool,
    #[graphql(default)]
    pub collaborators: bool,
    #[graphql(default)]
    pub tags: bool,
    #[graphql(default)]
    pub projects: bool,
    #[graphql(default)]
    pub dates: bool,
    #[graphql(default)]
    pub dependencies: bool,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct CreateFollowUpTaskInput {
    pub task_id: ID,
    pub workspace_id: ID,
    pub name: String,
    pub assignee_id: Option<ID>,
    pub due_date: Option<Time>,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct MakeSubtaskInput {
    pub task_id: ID,
    pub parent_task_id: ID,
    pub workspace_id: ID,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct ConvertTaskToProjectInput {
    pub task_id: ID,
    pub workspace_id: ID,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct MergeTasksInput {
    /// The duplicate (it goes to the trash).
    pub task_id: ID,
    /// The task to keep.
    pub into_task_id: ID,
    pub workspace_id: ID,
    pub request_id: String,
}

fn ws_rid<'a>(ws: &'a ID, rid: &'a str) -> (&'a str, &'a str) {
    (ws.as_str(), rid)
}

/// Broadcast a new task and its placements (and assign it), like the task
/// domain's own create paths. Returns the task as it ends up.
async fn emit_new_task(ctx: &Context<'_>, n: t::NewTask, ws: &str, rid: &str) -> models::Task {
    ctx.bus().emit("taskUpdated", ws, rid, "", &n.task);
    for pt in &n.project_tasks {
        ctx.bus().emit("projectTaskCreated", ws, rid, "", pt);
    }
    if let Some(a) = &n.assignee_id
        && let Some(task) = emit_assignment(ctx, &n.task.id, a, ws, rid).await
    {
        return task;
    }
    n.task
}

#[derive(Default)]
pub struct PlanningTaskMutation;

#[Object]
impl PlanningTaskMutation {
    /// Set or clear a task's start and due dates (timeline moves and resizes).
    async fn set_task_dates(
        &self,
        ctx: &Context<'_>,
        input: SetTaskDatesInput,
    ) -> async_graphql::Result<Task> {
        let viewer = ctx.viewer_id()?;
        let db = ctx.db();
        repo::task_write_access(db, &viewer, &input.task_id, &input.workspace_id)
            .await
            .gql()?;
        let start = match (input.start_date, input.clear_start_date.unwrap_or(false)) {
            (Some(s), _) => Some(Some(s.0)),
            (None, true) => Some(None),
            (None, false) => None,
        };
        let due = match (input.due_date, input.clear_due_date.unwrap_or(false)) {
            (Some(d), _) => Some(Some(d.0)),
            (None, true) => Some(None),
            (None, false) => None,
        };
        let row = t::set_dates(db, &input.task_id, start, due).await.gql()?;
        let (ws, rid) = ws_rid(&input.workspace_id, &input.request_id);
        ctx.bus().emit("taskUpdated", ws, rid, "", &row);
        Ok(Task(row))
    }

    /// "Mark as Milestone" / "Mark as Approval" (or back to a plain task).
    async fn set_task_kind(
        &self,
        ctx: &Context<'_>,
        input: SetTaskKindInput,
    ) -> async_graphql::Result<Task> {
        let viewer = ctx.viewer_id()?;
        let db = ctx.db();
        repo::task_write_access(db, &viewer, &input.task_id, &input.workspace_id)
            .await
            .gql()?;
        let row = t::set_kind(db, &input.task_id, input.kind.as_str())
            .await
            .gql()?;
        let (ws, rid) = ws_rid(&input.workspace_id, &input.request_id);
        ctx.bus().emit("taskUpdated", ws, rid, "", &row);
        Ok(Task(row))
    }

    /// "Make dependent": `taskId` waits on `dependsOnTaskId`.
    async fn create_task_dependency(
        &self,
        ctx: &Context<'_>,
        input: CreateTaskDependencyInput,
    ) -> async_graphql::Result<TaskDependency> {
        let viewer = ctx.viewer_id()?;
        let db = ctx.db();
        repo::task_write_access(db, &viewer, &input.task_id, &input.workspace_id)
            .await
            .gql()?;
        repo::task_write_access(db, &viewer, &input.depends_on_task_id, &input.workspace_id)
            .await
            .gql()?;
        let row = t::add_dependency(db, &viewer, &input.task_id, &input.depends_on_task_id)
            .await
            .gql()?;
        emit_planning_for_task(
            ctx,
            &row.task_id,
            &input.workspace_id,
            "taskDependencyCreated",
            &input.request_id,
        )
        .await;
        Ok(row.into())
    }

    async fn delete_task_dependency(
        &self,
        ctx: &Context<'_>,
        input: DeleteTaskDependencyInput,
    ) -> async_graphql::Result<TaskDependency> {
        let viewer = ctx.viewer_id()?;
        let db = ctx.db();
        let row = t::dependency(db, &input.id).await.gql()?;
        repo::task_write_access(db, &viewer, &row.task_id, &input.workspace_id)
            .await
            .gql()?;
        let row = t::delete_dependency(db, &input.id).await.gql()?;
        emit_planning_for_task(
            ctx,
            &row.task_id,
            &input.workspace_id,
            "taskDependencyDeleted",
            &input.request_id,
        )
        .await;
        Ok(row.into())
    }

    /// A task drawn on a timeline row: name and dates, at the end of the section.
    async fn create_timeline_task(
        &self,
        ctx: &Context<'_>,
        input: CreateTimelineTaskInput,
    ) -> async_graphql::Result<TimelineTask> {
        let viewer = ctx.viewer_id()?;
        let db = ctx.db();
        let ws = repo::project_write_access(db, &viewer, &input.project_id)
            .await
            .gql()?;
        if ws != input.workspace_id.as_str() {
            return Err(gql_error(planio_core::Error::Forbidden));
        }
        let name = input.name.trim();
        if name.is_empty() || name.chars().count() > 255 {
            return Err(gql_error(planio_core::Error::Invalid(
                "the task needs a name (at most 255 characters)".into(),
            )));
        }
        let (task, pt) = t::create_in_section(
            db,
            &viewer,
            &input.project_id,
            &input.project_task_section_id,
            name,
            input.start_date.map(|d| d.0),
            input.due_date.map(|d| d.0),
        )
        .await
        .gql()?;
        let rid = &input.request_id;
        ctx.bus().emit("taskUpdated", &ws, rid, "", &task);
        ctx.bus().emit("projectTaskCreated", &ws, rid, "", &pt);
        Ok(TimelineTask {
            id: ID(task.id),
            project_task_id: ID(pt.id),
            project_task_section_id: ID(pt.project_task_section_id),
            name: task.name,
            start_date: task.start_date.as_ref().map(crate::scalars::fmt_time),
            due_date: task.due_date.as_ref().map(crate::scalars::fmt_time),
            completed: task.completed,
            assignee_id: task.assignee_id.map(ID),
            task_kind: task.task_kind,
            position: pt.position,
        })
    }

    /// Copy a task (the chosen parts); the copy goes right after the original
    /// in its projects.
    async fn duplicate_task(
        &self,
        ctx: &Context<'_>,
        input: DuplicateTaskInput,
    ) -> async_graphql::Result<Task> {
        let viewer = ctx.viewer_id()?;
        let db = ctx.db();
        repo::task_write_access(db, &viewer, &input.task_id, &input.workspace_id)
            .await
            .gql()?;
        let n = t::duplicate(
            db,
            &viewer,
            &input.task_id,
            t::DuplicateTask {
                name: input.name,
                assignee: input.assignee,
                description: input.description,
                subtasks: input.subtasks,
                collaborators: input.collaborators,
                tags: input.tags,
                projects: input.projects,
                dates: input.dates,
                dependencies: input.dependencies,
            },
        )
        .await
        .gql()?;
        Ok(Task(
            emit_new_task(ctx, n, &input.workspace_id, &input.request_id).await,
        ))
    }

    /// "Create follow-up task": a new task next to this one in its projects.
    async fn create_follow_up_task(
        &self,
        ctx: &Context<'_>,
        input: CreateFollowUpTaskInput,
    ) -> async_graphql::Result<Task> {
        let viewer = ctx.viewer_id()?;
        let db = ctx.db();
        repo::task_write_access(db, &viewer, &input.task_id, &input.workspace_id)
            .await
            .gql()?;
        if let Some(a) = &input.assignee_id {
            planio_core::repo::util::ensure_member(db, a, &input.workspace_id)
                .await
                .map_err(|_| {
                    gql_error(planio_core::Error::Invalid(
                        "the assignee is not a member of the workspace".into(),
                    ))
                })?;
        }
        let n = t::follow_up(
            db,
            &viewer,
            &input.task_id,
            &input.name,
            input.assignee_id.map(|a| a.0),
            input.due_date.map(|d| d.0),
        )
        .await
        .gql()?;
        Ok(Task(
            emit_new_task(ctx, n, &input.workspace_id, &input.request_id).await,
        ))
    }

    /// "Make a subtask of": the task moves under another task and leaves its
    /// projects.
    async fn make_subtask(
        &self,
        ctx: &Context<'_>,
        input: MakeSubtaskInput,
    ) -> async_graphql::Result<Task> {
        let viewer = ctx.viewer_id()?;
        let db = ctx.db();
        repo::task_write_access(db, &viewer, &input.task_id, &input.workspace_id)
            .await
            .gql()?;
        repo::task_write_access(db, &viewer, &input.parent_task_id, &input.workspace_id)
            .await
            .gql()?;
        let (row, removed) = t::make_subtask(db, &input.task_id, &input.parent_task_id)
            .await
            .gql()?;
        let (ws, rid) = ws_rid(&input.workspace_id, &input.request_id);
        for pt in &removed {
            ctx.bus().emit("projectTaskDeleted", ws, rid, "", pt);
        }
        ctx.bus().emit("taskUpdated", ws, rid, "", &row);
        if let Ok(parent) =
            planio_core::repo::util::find::<models::Task>(db, &input.parent_task_id).await
        {
            ctx.bus().emit("taskUpdated", ws, rid, "", &parent);
        }
        Ok(Task(row))
    }

    /// "Convert to a project": a new project named after the task (its
    /// description and due date too), with the subtasks as its tasks; the
    /// task goes to the trash (Undo with `undeleteTask`).
    async fn convert_task_to_project(
        &self,
        ctx: &Context<'_>,
        input: ConvertTaskToProjectInput,
    ) -> async_graphql::Result<Project> {
        let viewer = ctx.viewer_id()?;
        let db = ctx.db();
        repo::task_write_access(db, &viewer, &input.task_id, &input.workspace_id)
            .await
            .gql()?;
        let task = planio_core::repo::util::find::<models::Task>(db, &input.task_id)
            .await
            .gql()?;
        let name = if task.name.trim().is_empty() {
            "Untitled project".to_owned()
        } else {
            task.name.clone()
        };
        let project = project_repo::create_project(
            db,
            &viewer,
            project_repo::CreateProject {
                workspace_id: input.workspace_id.0.clone(),
                project_base_color_id: None,
                project_light_color_id: None,
                project_icon_id: None,
                created_by: viewer.clone(),
                name,
                description: Some(task.description.clone()),
                description_title: None,
                due_date: task.due_date,
                is_private: false,
            },
        )
        .await
        .gql()?;
        let moved = t::move_subtasks_to_project(db, &input.task_id, &project.id)
            .await
            .gql()?;
        let (ws, rid) = ws_rid(&input.workspace_id, &input.request_id);
        emit_project(ctx, &project, rid);
        for (row, pt) in moved.tasks.iter().zip(&moved.project_tasks) {
            ctx.bus().emit("taskUpdated", ws, rid, "", row);
            ctx.bus().emit("projectTaskCreated", ws, rid, "", pt);
        }
        let res = task_repo::delete_task(db, &input.task_id, ws).await.gql()?;
        ctx.bus().emit("taskDeleted", ws, rid, "", &res);
        Ok(Project(project))
    }

    /// "Merge duplicate tasks": comments, attachments, collaborators, tags,
    /// subtasks and dependencies move to `intoTaskId`; the duplicate goes to the
    /// trash (Undo with `undeleteTask`). Returns the kept task.
    async fn merge_tasks(
        &self,
        ctx: &Context<'_>,
        input: MergeTasksInput,
    ) -> async_graphql::Result<Task> {
        let viewer = ctx.viewer_id()?;
        let db = ctx.db();
        repo::task_write_access(db, &viewer, &input.task_id, &input.workspace_id)
            .await
            .gql()?;
        repo::task_write_access(db, &viewer, &input.into_task_id, &input.workspace_id)
            .await
            .gql()?;
        let row = t::merge_into(db, &viewer, &input.task_id, &input.into_task_id)
            .await
            .gql()?;
        let (ws, rid) = ws_rid(&input.workspace_id, &input.request_id);
        let res = task_repo::delete_task(db, &input.task_id, ws).await.gql()?;
        ctx.bus().emit("taskDeleted", ws, rid, "", &res);
        ctx.bus().emit("taskUpdated", ws, rid, "", &row);
        Ok(Task(row))
    }
}
