//! `task`: create/update, delete/undelete, assign/unassign and their
//! subscriptions (all filtered by workspace).

use async_graphql::{Context, ID, InputObject, Object, Subscription};
use chrono::{TimeZone, Utc};
use futures::{Stream, StreamExt};
use planio_core::{
    models,
    repo::{
        tasks::{self as repo, TaskChild},
        util::ensure_member,
    },
};

use crate::{
    context::{CtxExt, GqlResult},
    generated::objects::{DeletedTask, ProjectTask, Task, TeammateTask},
    scalars::{Map, Time},
    subscription::{Scope, subscribe},
};

#[derive(InputObject)]
pub struct CreateTaskInput {
    pub name: Option<String>,
    pub description: Option<Map>,
    pub is_new: Option<bool>,
    pub task_parent_id: Option<ID>,
    pub created_by: ID,
    pub request_id: String,
    pub workspace_id: ID,
}

#[derive(InputObject)]
pub struct UpdateTaskInput {
    pub id: ID,
    pub name: Option<String>,
    pub description: Option<Map>,
    pub task_parent_id: Option<ID>,
    pub task_priority_id: Option<ID>,
    pub assignee_id: Option<ID>,
    pub created_by: Option<ID>,
    pub completed: Option<bool>,
    pub completed_at: Option<Time>,
    pub is_new: Option<bool>,
    pub due_date: Option<Time>,
    pub due_time: Option<Time>,
    #[graphql(name = "addSubTaskIDs")]
    pub add_sub_task_ids: Option<Vec<ID>>,
    pub clear_completed_at: Option<bool>,
    pub clear_due_date: Option<bool>,
    pub clear_due_time: Option<bool>,
    pub clear_task_priority: Option<bool>,
    pub clear_parent_task: Option<bool>,
    pub clear_teammate: Option<bool>,
    #[graphql(name = "removeSubTaskIDs")]
    pub remove_sub_task_ids: Option<Vec<ID>>,
    #[graphql(name = "addTeammateTaskIDs")]
    pub add_teammate_task_ids: Option<Vec<ID>>,
    #[graphql(name = "removeTeammateTaskIDs")]
    pub remove_teammate_task_ids: Option<Vec<ID>>,
    #[graphql(name = "addProjectTaskIDs")]
    pub add_project_task_ids: Option<Vec<ID>>,
    #[graphql(name = "removeProjectTaskIDs")]
    pub remove_project_task_ids: Option<Vec<ID>>,
    #[graphql(name = "addTaskLikeIDs")]
    pub add_task_like_ids: Option<Vec<ID>>,
    #[graphql(name = "removeTaskLikeIDs")]
    pub remove_task_like_ids: Option<Vec<ID>>,
    #[graphql(name = "addTaskTagIDs")]
    pub add_task_tag_ids: Option<Vec<ID>>,
    #[graphql(name = "removeTaskTagIDs")]
    pub remove_task_tag_ids: Option<Vec<ID>>,
    #[graphql(name = "addTaskCollaboratorIDs")]
    pub add_task_collaborator_ids: Option<Vec<ID>>,
    #[graphql(name = "removeTaskCollaboratorIDs")]
    pub remove_task_collaborator_ids: Option<Vec<ID>>,
    #[graphql(name = "addTaskFeedIDs")]
    pub add_task_feed_ids: Option<Vec<ID>>,
    #[graphql(name = "removeTaskFeedIDs")]
    pub remove_task_feed_ids: Option<Vec<ID>>,
    #[graphql(name = "addTaskFeedLikeIDs")]
    pub add_task_feed_like_ids: Option<Vec<ID>>,
    #[graphql(name = "removeTaskFeedLikeIDs")]
    pub remove_task_feed_like_ids: Option<Vec<ID>>,
    #[graphql(name = "addTaskFileIDs")]
    pub add_task_file_ids: Option<Vec<ID>>,
    #[graphql(name = "removeTaskFileIDs")]
    pub remove_task_file_ids: Option<Vec<ID>>,
    pub request_id: String,
    pub workspace_id: ID,
}

fn ids(v: Option<Vec<ID>>) -> Vec<String> {
    v.unwrap_or_default().into_iter().map(|id| id.0).collect()
}

fn id_str(v: Option<ID>) -> Option<String> {
    v.map(|id| id.0)
}

impl UpdateTaskInput {
    fn into_repo(self) -> repo::UpdateTask {
        repo::UpdateTask {
            id: self.id.0,
            name: self.name,
            description: self.description.map(|m| m.0),
            task_parent_id: id_str(self.task_parent_id),
            task_priority_id: id_str(self.task_priority_id),
            assignee_id: id_str(self.assignee_id),
            created_by: id_str(self.created_by),
            completed: self.completed,
            completed_at: self.completed_at.map(|t| t.0),
            is_new: self.is_new,
            due_date: self.due_date.map(|t| t.0),
            due_time: self.due_time.map(|t| t.0),
            clear_completed_at: self.clear_completed_at.unwrap_or(false),
            clear_due_date: self.clear_due_date.unwrap_or(false),
            clear_due_time: self.clear_due_time.unwrap_or(false),
            clear_task_priority: self.clear_task_priority.unwrap_or(false),
            clear_parent_task: self.clear_parent_task.unwrap_or(false),
            clear_teammate: self.clear_teammate.unwrap_or(false),
            add_sub_task_ids: ids(self.add_sub_task_ids),
            remove_sub_task_ids: ids(self.remove_sub_task_ids),
            add_children: vec![
                (TaskChild::TeammateTasks, ids(self.add_teammate_task_ids)),
                (TaskChild::ProjectTasks, ids(self.add_project_task_ids)),
                (TaskChild::TaskLikes, ids(self.add_task_like_ids)),
                (TaskChild::TaskTags, ids(self.add_task_tag_ids)),
                (
                    TaskChild::TaskCollaborators,
                    ids(self.add_task_collaborator_ids),
                ),
                (TaskChild::TaskFeeds, ids(self.add_task_feed_ids)),
                (TaskChild::TaskFeedLikes, ids(self.add_task_feed_like_ids)),
                (TaskChild::TaskFiles, ids(self.add_task_file_ids)),
            ],
            remove_children: vec![
                (TaskChild::TeammateTasks, ids(self.remove_teammate_task_ids)),
                (TaskChild::ProjectTasks, ids(self.remove_project_task_ids)),
                (TaskChild::TaskLikes, ids(self.remove_task_like_ids)),
                (TaskChild::TaskTags, ids(self.remove_task_tag_ids)),
                (
                    TaskChild::TaskCollaborators,
                    ids(self.remove_task_collaborator_ids),
                ),
                (TaskChild::TaskFeeds, ids(self.remove_task_feed_ids)),
                (
                    TaskChild::TaskFeedLikes,
                    ids(self.remove_task_feed_like_ids),
                ),
                (TaskChild::TaskFiles, ids(self.remove_task_file_ids)),
            ],
        }
    }
}

#[derive(InputObject)]
pub struct DeleteTaskInput {
    pub task_id: ID,
    pub workspace_id: ID,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct UndeleteTaskInput {
    pub task_id: ID,
    pub workspace_id: ID,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct DeleteAllTaskInput {
    pub task_ids: Vec<ID>,
    pub workspace_id: ID,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct AssignTaskInput {
    pub id: ID,
    pub assignee_id: ID,
    pub workspace_id: ID,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct UnassignTaskInput {
    pub id: ID,
    pub workspace_id: ID,
    pub request_id: String,
}

/// An empty `TeammateTask` (zero values, id `""`), returned when the deleted
/// task was not in anyone's My Tasks: the payload field is non-null.
fn empty_teammate_task() -> models::TeammateTask {
    let zero = Utc.with_ymd_and_hms(1, 1, 1, 0, 0, 0).unwrap();
    models::TeammateTask {
        id: String::new(),
        created_at: zero,
        updated_at: zero,
        task_id: String::new(),
        teammate_id: String::new(),
        teammate_task_section_id: String::new(),
        workspace_id: String::new(),
        position: 0.0,
    }
}

fn project_tasks(v: &[models::ProjectTask]) -> Vec<ProjectTask> {
    v.iter().cloned().map(ProjectTask).collect()
}

pub struct DeleteTaskPayload(pub repo::DeleteTaskResult);

#[Object]
impl DeleteTaskPayload {
    async fn teammate_task(&self) -> TeammateTask {
        TeammateTask(
            self.0
                .teammate_task
                .clone()
                .unwrap_or_else(empty_teammate_task),
        )
    }
    async fn project_tasks(&self) -> Vec<ProjectTask> {
        project_tasks(&self.0.project_tasks)
    }
    async fn deleted_task(&self) -> DeletedTask {
        DeletedTask(self.0.deleted_task.clone())
    }
}

pub struct UndeleteTaskPayload(pub repo::UndeleteTaskResult);

#[Object]
impl UndeleteTaskPayload {
    async fn teammate_task(&self) -> Option<TeammateTask> {
        self.0.teammate_task.clone().map(TeammateTask)
    }
    async fn project_tasks(&self) -> Vec<ProjectTask> {
        project_tasks(&self.0.project_tasks)
    }
    async fn deleted_task(&self) -> DeletedTask {
        DeletedTask(self.0.deleted_task.clone())
    }
}

pub struct DeleteAllTaskPayload(pub repo::DeleteAllTaskResult);

#[Object]
impl DeleteAllTaskPayload {
    async fn teammate_tasks(&self) -> Vec<TeammateTask> {
        self.0
            .teammate_tasks
            .iter()
            .cloned()
            .map(TeammateTask)
            .collect()
    }
    async fn project_tasks(&self) -> Vec<ProjectTask> {
        project_tasks(&self.0.project_tasks)
    }
    async fn deleted_tasks(&self) -> Vec<DeletedTask> {
        self.0
            .deleted_tasks
            .iter()
            .cloned()
            .map(DeletedTask)
            .collect()
    }
}

pub struct AssignTaskPayload(pub repo::AssignTaskResult);

#[Object]
impl AssignTaskPayload {
    async fn task(&self) -> Task {
        Task(self.0.task.clone())
    }
    async fn teammate_task(&self) -> TeammateTask {
        TeammateTask(self.0.teammate_task.clone())
    }
}

pub struct UnassignTaskPayload(pub repo::UnassignTaskResult);

#[Object]
impl UnassignTaskPayload {
    async fn task(&self) -> Task {
        Task(self.0.task.clone())
    }
    async fn teammate_task_id(&self) -> ID {
        ID(self.0.teammate_task_id.clone())
    }
}

#[derive(Default)]
pub struct TaskMutation;

#[Object]
impl TaskMutation {
    async fn create_task(
        &self,
        ctx: &Context<'_>,
        input: CreateTaskInput,
    ) -> async_graphql::Result<Task> {
        let viewer = ctx.viewer_id()?;
        let db = ctx.db();
        ensure_member(db, &viewer, &input.workspace_id)
            .await
            .gql()?;
        // Tasks are created as the viewer, under a parent they may change.
        if input.created_by.as_str() != viewer {
            return Err(crate::context::gql_error(planio_core::Error::Forbidden));
        }
        if let Some(parent) = &input.task_parent_id {
            repo::ensure_task_access(db, &viewer, parent, &input.workspace_id)
                .await
                .gql()?;
        }
        let row = repo::create_task(
            db,
            &input.created_by,
            input.task_parent_id.as_ref().map(|v| v.as_str()),
        )
        .await
        .gql()?;
        Ok(Task(row))
    }

    async fn update_task(
        &self,
        ctx: &Context<'_>,
        input: UpdateTaskInput,
    ) -> async_graphql::Result<Task> {
        let viewer = ctx.viewer_id()?;
        let db = ctx.db();
        repo::ensure_task_access(db, &viewer, &input.id, &input.workspace_id)
            .await
            .gql()?;
        let (ws, request_id) = (input.workspace_id.0.clone(), input.request_id.clone());
        let update = input.into_repo();
        repo::ensure_update_task_refs(db, &viewer, &ws, &update)
            .await
            .gql()?;
        let row = repo::update_task(db, update).await.gql()?;
        ctx.bus().emit("taskUpdated", &ws, &request_id, "", &row);
        Ok(Task(row))
    }

    async fn delete_task(
        &self,
        ctx: &Context<'_>,
        input: DeleteTaskInput,
    ) -> async_graphql::Result<DeleteTaskPayload> {
        let viewer = ctx.viewer_id()?;
        let db = ctx.db();
        repo::ensure_task_access(db, &viewer, &input.task_id, &input.workspace_id)
            .await
            .gql()?;
        let res = repo::delete_task(db, &input.task_id, &input.workspace_id)
            .await
            .gql()?;
        ctx.bus().emit(
            "taskDeleted",
            &input.workspace_id,
            &input.request_id,
            "",
            &res,
        );
        Ok(DeleteTaskPayload(res))
    }

    /// Not broadcast.
    async fn delete_all_task(
        &self,
        ctx: &Context<'_>,
        input: DeleteAllTaskInput,
    ) -> async_graphql::Result<DeleteAllTaskPayload> {
        let viewer = ctx.viewer_id()?;
        let db = ctx.db();
        for id in &input.task_ids {
            repo::ensure_task_access(db, &viewer, id, &input.workspace_id)
                .await
                .gql()?;
        }
        let task_ids: Vec<String> = input.task_ids.into_iter().map(|id| id.0).collect();
        let res = repo::delete_all_tasks(db, &task_ids, &input.workspace_id)
            .await
            .gql()?;
        Ok(DeleteAllTaskPayload(res))
    }

    async fn undelete_task(
        &self,
        ctx: &Context<'_>,
        input: UndeleteTaskInput,
    ) -> async_graphql::Result<UndeleteTaskPayload> {
        let viewer = ctx.viewer_id()?;
        let db = ctx.db();
        repo::ensure_task_access(db, &viewer, &input.task_id, &input.workspace_id)
            .await
            .gql()?;
        let res = repo::undelete_task(db, &input.task_id).await.gql()?;
        ctx.bus().emit(
            "taskUndeleted",
            &input.workspace_id,
            &input.request_id,
            "",
            &res,
        );
        Ok(UndeleteTaskPayload(res))
    }

    async fn assign_task(
        &self,
        ctx: &Context<'_>,
        input: AssignTaskInput,
    ) -> async_graphql::Result<AssignTaskPayload> {
        let viewer = ctx.viewer_id()?;
        let db = ctx.db();
        repo::ensure_task_access(db, &viewer, &input.id, &input.workspace_id)
            .await
            .gql()?;
        let res = repo::assign_task(db, &input.id, &input.assignee_id, &input.workspace_id)
            .await
            .gql()?;
        ctx.bus().emit(
            "taskAssigned",
            &input.workspace_id,
            &input.request_id,
            "",
            &res,
        );
        Ok(AssignTaskPayload(res))
    }

    async fn unassign_task(
        &self,
        ctx: &Context<'_>,
        input: UnassignTaskInput,
    ) -> async_graphql::Result<UnassignTaskPayload> {
        let viewer = ctx.viewer_id()?;
        let db = ctx.db();
        repo::ensure_task_access(db, &viewer, &input.id, &input.workspace_id)
            .await
            .gql()?;
        let res = repo::unassign_task(db, &input.id).await.gql()?;
        ctx.bus().emit(
            "taskUnassigned",
            &input.workspace_id,
            &input.request_id,
            "",
            &res,
        );
        Ok(UnassignTaskPayload(res))
    }
}

#[derive(Default)]
pub struct TaskSubscription;

#[Subscription]
impl TaskSubscription {
    async fn task_updated(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = Task> + use<>> {
        ensure_member(ctx.db(), &ctx.viewer_id()?, &workspace_id)
            .await
            .gql()?;
        Ok(subscribe::<models::Task>(
            ctx.bus(),
            "taskUpdated",
            Scope::Workspace(&workspace_id),
            request_id,
        )
        .map(Task))
    }

    async fn task_deleted(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = DeleteTaskPayload> + use<>> {
        ensure_member(ctx.db(), &ctx.viewer_id()?, &workspace_id)
            .await
            .gql()?;
        Ok(subscribe::<repo::DeleteTaskResult>(
            ctx.bus(),
            "taskDeleted",
            Scope::Workspace(&workspace_id),
            request_id,
        )
        .map(DeleteTaskPayload))
    }

    async fn task_undeleted(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = UndeleteTaskPayload> + use<>> {
        ensure_member(ctx.db(), &ctx.viewer_id()?, &workspace_id)
            .await
            .gql()?;
        Ok(subscribe::<repo::UndeleteTaskResult>(
            ctx.bus(),
            "taskUndeleted",
            Scope::Workspace(&workspace_id),
            request_id,
        )
        .map(UndeleteTaskPayload))
    }

    async fn task_assigned(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = AssignTaskPayload> + use<>> {
        ensure_member(ctx.db(), &ctx.viewer_id()?, &workspace_id)
            .await
            .gql()?;
        Ok(subscribe::<repo::AssignTaskResult>(
            ctx.bus(),
            "taskAssigned",
            Scope::Workspace(&workspace_id),
            request_id,
        )
        .map(AssignTaskPayload))
    }

    async fn task_unassigned(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = UnassignTaskPayload> + use<>> {
        ensure_member(ctx.db(), &ctx.viewer_id()?, &workspace_id)
            .await
            .gql()?;
        Ok(subscribe::<repo::UnassignTaskResult>(
            ctx.bus(),
            "taskUnassigned",
            Scope::Workspace(&workspace_id),
            request_id,
        )
        .map(UnassignTaskPayload))
    }
}
