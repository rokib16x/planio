//! Tools that change data (need the `write` scope).

use rmcp::{
    RoleServer,
    handler::server::{common::Extension, wrapper::Parameters},
    schemars::{self, JsonSchema},
    service::RequestContext,
    tool, tool_router,
};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{ToolResult, done, due_to_utc, nodes, request_id, s};
use crate::{PlanioMcp, Principal, base_url_of, fetch};

#[derive(Debug, Deserialize, JsonSchema, Default)]
pub struct CreateTaskParams {
    /// Task name.
    pub name: String,
    /// Description in Markdown (`@Name` mentions a teammate).
    pub description: Option<String>,
    /// Put the task in this project (its first section unless `section_id` is given).
    /// Without a project the task goes to your My Tasks.
    pub project_id: Option<String>,
    /// Section: a project section (with `project_id`) or one of your My Tasks sections.
    pub section_id: Option<String>,
    /// Workspace (needed only for My Tasks when you belong to several workspaces).
    pub workspace_id: Option<String>,
    /// Make it a subtask of this task.
    pub parent_task_id: Option<String>,
    /// Assignee: `me`, a teammate id, email or name. Tasks in My Tasks are yours by default.
    pub assignee: Option<String>,
    /// Due date, YYYY-MM-DD.
    pub due_date: Option<String>,
    /// Due time, HH:MM (24h), on the due date.
    pub due_time: Option<String>,
    /// UTC offset of the due date/time, e.g. `+06:00` (default `+00:00`).
    pub utc_offset: Option<String>,
    /// `low`, `medium` or `high`.
    pub priority: Option<String>,
    /// Tag names (created in the workspace when missing).
    pub tags: Option<Vec<String>>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AddSubtaskParams {
    /// The parent task.
    pub parent_task_id: String,
    /// Subtask name.
    pub name: String,
    /// Description in Markdown.
    pub description: Option<String>,
    /// Assignee: `me`, a teammate id, email or name.
    pub assignee: Option<String>,
    /// Due date, YYYY-MM-DD.
    pub due_date: Option<String>,
    /// UTC offset of the due date, e.g. `+06:00`.
    pub utc_offset: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct UpdateTaskParams {
    /// Task id.
    pub task_id: String,
    /// New name.
    pub name: Option<String>,
    /// New description in Markdown (replaces the old one).
    pub description: Option<String>,
    /// New assignee (`me`, id, email or name), or `none` to unassign.
    pub assignee: Option<String>,
    /// New due date YYYY-MM-DD, or `none` to clear the due date and time.
    pub due_date: Option<String>,
    /// New due time HH:MM (needs a due date), or `none` to clear it.
    pub due_time: Option<String>,
    /// UTC offset of the due date/time, e.g. `+06:00` (default `+00:00`).
    pub utc_offset: Option<String>,
    /// `low`, `medium`, `high` or `none`.
    pub priority: Option<String>,
    /// `true` to complete the task, `false` to reopen it.
    pub completed: Option<bool>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct MoveTaskParams {
    /// Task id.
    pub task_id: String,
    /// Target section: a section of a project (the task is added to that
    /// project if needed) or one of your My Tasks sections.
    pub section_id: String,
    /// Place it right after this task of the target section.
    pub after_task_id: Option<String>,
    /// Place it right before this task of the target section.
    pub before_task_id: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct TaskParams {
    /// Task id.
    pub task_id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AddCommentParams {
    /// Task id.
    pub task_id: String,
    /// Comment in Markdown; `@Name` mentions a teammate.
    pub text: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct EditCommentParams {
    /// Comment id (from `get_task`).
    pub comment_id: String,
    /// New text in Markdown.
    pub text: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CommentParams {
    /// Comment id (from `get_task`).
    pub comment_id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct LikeParams {
    /// Task id (the task itself is liked unless `comment_id` is given).
    pub task_id: String,
    /// Like this comment of the task instead.
    pub comment_id: Option<String>,
    /// `true` to remove your like.
    pub unlike: Option<bool>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct TagParams {
    /// Task id.
    pub task_id: String,
    /// Tag name or id (adding creates a missing tag).
    pub tag: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CollaboratorParams {
    /// Task id.
    pub task_id: String,
    /// Teammate: `me`, id, email or name.
    pub teammate: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CreateProjectParams {
    /// Project name.
    pub name: String,
    /// Workspace (optional when you belong to one workspace).
    pub workspace_id: Option<String>,
    /// Project description in Markdown.
    pub description: Option<String>,
    /// Due date, YYYY-MM-DD.
    pub due_date: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct UpdateProjectParams {
    /// Project id.
    pub project_id: String,
    /// New name.
    pub name: Option<String>,
    /// New description in Markdown.
    pub description: Option<String>,
    /// New due date YYYY-MM-DD, or `none` to clear it.
    pub due_date: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CreateSectionParams {
    /// Section name.
    pub name: String,
    /// Add it to this project; omit to add it to your My Tasks.
    pub project_id: Option<String>,
    /// Workspace for a My Tasks section (optional when you belong to one).
    pub workspace_id: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RenameSectionParams {
    /// Section id (project or My Tasks).
    pub section_id: String,
    /// New name.
    pub name: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct DeleteSectionParams {
    /// Section id (project or My Tasks).
    pub section_id: String,
    /// `true` to also delete its tasks; by default they move to another section.
    pub delete_tasks: Option<bool>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct UploadParams {
    /// Task id.
    pub task_id: String,
    /// Public http(s) URL to download (PNG, JPEG, GIF, WebP, PDF or text; up to the upload size limit).
    /// The task must be in a project.
    pub url: String,
    /// File name to show (defaults to the name in the URL).
    pub name: Option<String>,
    /// Attach to this comment of the task (default: the task's first story).
    pub comment_id: Option<String>,
}

/// Where a section id points.
enum Section {
    Project {
        project_id: String,
        workspace_id: String,
    },
    MyTasks {
        workspace_id: String,
    },
}

fn is_none(v: &str) -> bool {
    matches!(
        v.trim().to_ascii_lowercase().as_str(),
        "none" | "null" | "clear" | ""
    )
}

#[tool_router(router = write_tools, vis = "pub(crate)")]
impl PlanioMcp {
    /// Create a task in your My Tasks or in a project section, with optional
    /// Markdown description, assignee, due date/time, priority, tags and parent.
    #[tool(annotations(
        title = "Create task",
        read_only_hint = false,
        destructive_hint = false
    ))]
    async fn create_task(
        &self,
        Extension(c): Extension<Principal>,
        Parameters(p): Parameters<CreateTaskParams>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let base = base_url_of(&ctx);
        done(
            async {
                let id = self.create_task_impl(&c, p).await?;
                self.task_details(&c, &id, &base).await
            }
            .await,
        )
    }

    /// Add a subtask under a task.
    #[tool(annotations(
        title = "Add subtask",
        read_only_hint = false,
        destructive_hint = false
    ))]
    async fn add_subtask(
        &self,
        Extension(c): Extension<Principal>,
        Parameters(p): Parameters<AddSubtaskParams>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let base = base_url_of(&ctx);
        done(
            async {
                let id = self
                    .create_task_impl(
                        &c,
                        CreateTaskParams {
                            name: p.name,
                            description: p.description,
                            parent_task_id: Some(p.parent_task_id),
                            assignee: p.assignee,
                            due_date: p.due_date,
                            utc_offset: p.utc_offset,
                            ..Default::default()
                        },
                    )
                    .await?;
                self.task_details(&c, &id, &base).await
            }
            .await,
        )
    }

    /// Change a task: rename, replace the Markdown description, (un)assign,
    /// set or clear the due date/time and priority, complete or reopen.
    #[tool(annotations(
        title = "Update task",
        read_only_hint = false,
        destructive_hint = false
    ))]
    async fn update_task(
        &self,
        Extension(c): Extension<Principal>,
        Parameters(p): Parameters<UpdateTaskParams>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let base = base_url_of(&ctx);
        done(
            async {
                let ws = self.task_workspace(&c, &p.task_id).await?;
                let mut input = serde_json::Map::new();
                if let Some(name) = &p.name {
                    let name = name.trim();
                    if name.is_empty() {
                        return Err("name can't be empty".into());
                    }
                    input.insert("name".into(), json!(name));
                    input.insert("isNew".into(), json!(false));
                }
                if let Some(md) = &p.description {
                    input.insert("description".into(), self.doc(&c, &ws, md).await?);
                }
                match p.due_date.as_deref() {
                    Some(d) if is_none(d) => {
                        input.insert("clearDueDate".into(), json!(true));
                        input.insert("clearDueTime".into(), json!(true));
                    }
                    Some(d) => {
                        let time = p.due_time.as_deref().filter(|t| !is_none(t));
                        let (date, time) = due_to_utc(d, time, p.utc_offset.as_deref())?;
                        input.insert("dueDate".into(), json!(date));
                        if let Some(t) = time {
                            input.insert("dueTime".into(), json!(t));
                        }
                    }
                    None => {}
                }
                match p.due_time.as_deref() {
                    Some(t) if is_none(t) => {
                        input.insert("clearDueTime".into(), json!(true));
                    }
                    Some(_) if p.due_date.is_none() => {
                        return Err("set due_date together with due_time".into());
                    }
                    _ => {}
                }
                if let Some(prio) = &p.priority {
                    match self.priority(&c, prio).await? {
                        Some(id) => input.insert("taskPriorityId".into(), json!(id)),
                        None => input.insert("clearTaskPriority".into(), json!(true)),
                    };
                }
                match p.completed {
                    Some(true) => {
                        input.insert("completed".into(), json!(true));
                        input.insert(
                            "completedAt".into(),
                            json!(
                                chrono::Utc::now()
                                    .to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
                            ),
                        );
                    }
                    Some(false) => {
                        input.insert("completed".into(), json!(false));
                        input.insert("clearCompletedAt".into(), json!(true));
                    }
                    None => {}
                }
                if !input.is_empty() {
                    input.insert("id".into(), json!(p.task_id));
                    input.insert("workspaceId".into(), json!(ws));
                    input.insert("requestId".into(), json!(request_id()));
                    self.gql(
                        &c,
                        "mutation($input: UpdateTaskInput!) { updateTask(input: $input) { id } }",
                        json!({ "input": input }),
                    )
                    .await?;
                }
                if let Some(who) = &p.assignee {
                    self.set_assignee(&c, &ws, &p.task_id, who).await?;
                }
                self.task_details(&c, &p.task_id, &base).await
            }
            .await,
        )
    }

    /// Move a task to a section (of a project or your My Tasks) and/or
    /// reorder it next to another task.
    #[tool(annotations(title = "Move task", read_only_hint = false, destructive_hint = false))]
    async fn move_task(
        &self,
        Extension(c): Extension<Principal>,
        Parameters(p): Parameters<MoveTaskParams>,
    ) -> ToolResult {
        done(self.move_task_impl(&c, p).await)
    }

    /// Move a task to the trash (undo with `undelete_task`).
    #[tool(annotations(title = "Delete task", read_only_hint = false, destructive_hint = true))]
    async fn delete_task(
        &self,
        Extension(c): Extension<Principal>,
        Parameters(p): Parameters<TaskParams>,
    ) -> ToolResult {
        done(
            async {
                let ws = self.task_workspace(&c, &p.task_id).await?;
                self.gql(
                    &c,
                    "mutation($input: DeleteTaskInput!) { deleteTask(input: $input) { deletedTask { id } } }",
                    json!({ "input": { "taskId": p.task_id, "workspaceId": ws, "requestId": request_id() } }),
                )
                .await?;
                Ok(json!({ "deleted": p.task_id }))
            }
            .await,
        )
    }

    /// Restore a task from the trash.
    #[tool(annotations(
        title = "Undelete task",
        read_only_hint = false,
        destructive_hint = false
    ))]
    async fn undelete_task(
        &self,
        Extension(c): Extension<Principal>,
        Parameters(p): Parameters<TaskParams>,
    ) -> ToolResult {
        done(
            async {
                let ws = self.task_workspace(&c, &p.task_id).await?;
                self.gql(
                    &c,
                    "mutation($input: UndeleteTaskInput!) { undeleteTask(input: $input) { deletedTask { id } } }",
                    json!({ "input": { "taskId": p.task_id, "workspaceId": ws, "requestId": request_id() } }),
                )
                .await?;
                Ok(json!({ "restored": p.task_id }))
            }
            .await,
        )
    }

    /// Comment on a task (Markdown; `@Name` mentions a teammate).
    #[tool(annotations(
        title = "Add comment",
        read_only_hint = false,
        destructive_hint = false
    ))]
    async fn add_comment(
        &self,
        Extension(c): Extension<Principal>,
        Parameters(p): Parameters<AddCommentParams>,
    ) -> ToolResult {
        done(
            async {
                if p.text.trim().is_empty() {
                    return Err("text is empty".into());
                }
                let ws = self.task_workspace(&c, &p.task_id).await?;
                let doc = self.doc(&c, &ws, &p.text).await?;
                let d = self
                    .gql(
                        &c,
                        "mutation($input: CreateTaskFeedInput!) { createTaskFeed(input: $input) { id taskId createdAt } }",
                        json!({ "input": {
                            "taskId": p.task_id, "teammateId": c.teammate_id, "description": doc,
                            "workspaceId": ws, "requestId": request_id(),
                        } }),
                    )
                    .await?;
                Ok(json!({ "comment": d["createTaskFeed"] }))
            }
            .await,
        )
    }

    /// Replace the text of one of your comments.
    #[tool(annotations(
        title = "Edit comment",
        read_only_hint = false,
        destructive_hint = false
    ))]
    async fn edit_comment(
        &self,
        Extension(c): Extension<Principal>,
        Parameters(p): Parameters<EditCommentParams>,
    ) -> ToolResult {
        done(
            async {
                let (task_id, ws) = self.comment_task(&c, &p.comment_id).await?;
                let doc = self.doc(&c, &ws, &p.text).await?;
                self.gql(
                    &c,
                    "mutation($input: UpdateTaskFeedInput!) { updateTaskFeed(input: $input) { id } }",
                    json!({ "input": { "id": p.comment_id, "description": doc, "workspaceId": ws, "requestId": request_id() } }),
                )
                .await?;
                Ok(json!({ "updated": p.comment_id, "taskId": task_id }))
            }
            .await,
        )
    }

    /// Delete a comment (and the files attached to it).
    #[tool(annotations(
        title = "Delete comment",
        read_only_hint = false,
        destructive_hint = true
    ))]
    async fn delete_comment(
        &self,
        Extension(c): Extension<Principal>,
        Parameters(p): Parameters<CommentParams>,
    ) -> ToolResult {
        done(
            async {
                let (task_id, ws) = self.comment_task(&c, &p.comment_id).await?;
                self.gql(
                    &c,
                    "mutation($input: DeleteTaskFeedInput!) { deleteTaskFeed(input: $input) { taskFeed { id } } }",
                    json!({ "input": { "id": p.comment_id, "workspaceId": ws, "requestId": request_id() } }),
                )
                .await?;
                Ok(json!({ "deleted": p.comment_id, "taskId": task_id }))
            }
            .await,
        )
    }

    /// Like (or unlike) a task or one of its comments.
    #[tool(annotations(title = "Like", read_only_hint = false, destructive_hint = false))]
    async fn like(
        &self,
        Extension(c): Extension<Principal>,
        Parameters(p): Parameters<LikeParams>,
    ) -> ToolResult {
        done(
            async {
                let ws = self.task_workspace(&c, &p.task_id).await?;
                let unlike = p.unlike == Some(true);
                let rid = request_id();
                match &p.comment_id {
                    None => {
                        let d = self
                            .gql(
                                &c,
                                "query($t: ID!, $me: ID!) { taskLikes(where: {taskID: $t, teammateID: $me}) { edges { node { id } } } }",
                                json!({ "t": p.task_id, "me": c.teammate_id }),
                            )
                            .await?;
                        let existing = nodes(&d["taskLikes"]);
                        if unlike {
                            for l in existing {
                                self.gql(
                                    &c,
                                    "mutation($input: DeleteTaskLikeInput!) { deleteTaskLike(input: $input) { id } }",
                                    json!({ "input": { "id": l["id"], "workspaceId": ws, "requestId": rid } }),
                                )
                                .await?;
                            }
                        } else if existing.is_empty() {
                            self.gql(
                                &c,
                                "mutation($input: CreateTaskLikeInput!) { createTaskLike(input: $input) { id } }",
                                json!({ "input": { "taskId": p.task_id, "teammateId": c.teammate_id, "workspaceId": ws, "requestId": rid } }),
                            )
                            .await?;
                        }
                    }
                    Some(comment) => {
                        let (task_id, _) = self.comment_task(&c, comment).await?;
                        if task_id != p.task_id {
                            return Err("that comment belongs to another task".into());
                        }
                        let d = self
                            .gql(
                                &c,
                                "query($f: ID!, $me: ID!) { taskFeedLikes(where: {taskFeedID: $f, teammateID: $me}) { edges { node { id } } } }",
                                json!({ "f": comment, "me": c.teammate_id }),
                            )
                            .await?;
                        let existing = nodes(&d["taskFeedLikes"]);
                        if unlike {
                            for l in existing {
                                self.gql(
                                    &c,
                                    "mutation($input: DeleteTaskFeedLikeInput!) { deleteTaskFeedLike(input: $input) { id } }",
                                    json!({ "input": { "id": l["id"], "workspaceId": ws, "requestId": rid } }),
                                )
                                .await?;
                            }
                        } else if existing.is_empty() {
                            self.gql(
                                &c,
                                "mutation($input: CreateTaskFeedLikeInput!) { createTaskFeedLike(input: $input) { id } }",
                                json!({ "input": {
                                    "taskId": p.task_id, "taskFeedId": comment, "teammateId": c.teammate_id,
                                    "workspaceId": ws, "requestId": rid,
                                } }),
                            )
                            .await?;
                        }
                    }
                }
                Ok(json!({ "taskId": p.task_id, "commentId": p.comment_id, "liked": !unlike }))
            }
            .await,
        )
    }

    /// Tag a task (the tag is created in the workspace if it doesn't exist).
    #[tool(annotations(title = "Add tag", read_only_hint = false, destructive_hint = false))]
    async fn add_tag(
        &self,
        Extension(c): Extension<Principal>,
        Parameters(p): Parameters<TagParams>,
    ) -> ToolResult {
        done(
            async {
                let ws = self.task_workspace(&c, &p.task_id).await?;
                let tag = self.tag(&c, &ws, &p.tag, true).await?;
                self.add_tag_to(&c, &ws, &p.task_id, &s(&tag, "id")).await?;
                Ok(json!({ "taskId": p.task_id, "tag": tag }))
            }
            .await,
        )
    }

    /// Remove a tag from a task.
    #[tool(annotations(title = "Remove tag", read_only_hint = false, destructive_hint = true))]
    async fn remove_tag(
        &self,
        Extension(c): Extension<Principal>,
        Parameters(p): Parameters<TagParams>,
    ) -> ToolResult {
        done(
            async {
                let ws = self.task_workspace(&c, &p.task_id).await?;
                let tag = self.tag(&c, &ws, &p.tag, false).await?;
                let d = self
                    .gql(
                        &c,
                        "query($t: ID!, $g: ID!) { taskTags(where: {taskID: $t, tagID: $g}) { edges { node { id } } } }",
                        json!({ "t": p.task_id, "g": tag["id"] }),
                    )
                    .await?;
                for row in nodes(&d["taskTags"]) {
                    self.gql(
                        &c,
                        "mutation($input: DeleteTaskTagInput!) { deleteTaskTag(input: $input) { id } }",
                        json!({ "input": { "id": row["id"], "workspaceId": ws, "requestId": request_id() } }),
                    )
                    .await?;
                }
                Ok(json!({ "taskId": p.task_id, "removed": tag }))
            }
            .await,
        )
    }

    /// Add a collaborator (follower) to a task.
    #[tool(annotations(
        title = "Add collaborator",
        read_only_hint = false,
        destructive_hint = false
    ))]
    async fn add_collaborator(
        &self,
        Extension(c): Extension<Principal>,
        Parameters(p): Parameters<CollaboratorParams>,
    ) -> ToolResult {
        done(
            async {
                let ws = self.task_workspace(&c, &p.task_id).await?;
                let who = self.person(&c, &ws, &p.teammate).await?;
                let d = self
                    .gql(
                        &c,
                        "query($t: ID!, $m: ID!) { taskCollaborators(where: {taskID: $t, teammateID: $m}) { edges { node { id } } } }",
                        json!({ "t": p.task_id, "m": who.id }),
                    )
                    .await?;
                if nodes(&d["taskCollaborators"]).is_empty() {
                    self.gql(
                        &c,
                        "mutation($input: CreateTaskCollaboratorInput!) { createTaskCollaborator(input: $input) { id } }",
                        json!({ "input": { "taskId": p.task_id, "teammateId": who.id, "workspaceId": ws, "requestId": request_id() } }),
                    )
                    .await?;
                }
                Ok(json!({ "taskId": p.task_id, "collaborator": who.json() }))
            }
            .await,
        )
    }

    /// Remove a collaborator from a task.
    #[tool(annotations(
        title = "Remove collaborator",
        read_only_hint = false,
        destructive_hint = true
    ))]
    async fn remove_collaborator(
        &self,
        Extension(c): Extension<Principal>,
        Parameters(p): Parameters<CollaboratorParams>,
    ) -> ToolResult {
        done(
            async {
                let ws = self.task_workspace(&c, &p.task_id).await?;
                let who = self.person(&c, &ws, &p.teammate).await?;
                let d = self
                    .gql(
                        &c,
                        "query($t: ID!, $m: ID!) { taskCollaborators(where: {taskID: $t, teammateID: $m}) { edges { node { id } } } }",
                        json!({ "t": p.task_id, "m": who.id }),
                    )
                    .await?;
                for row in nodes(&d["taskCollaborators"]) {
                    self.gql(
                        &c,
                        "mutation($input: DeleteTaskCollaboratorInput!) { deleteTaskCollaborator(input: $input) { id } }",
                        json!({ "input": { "id": row["id"], "workspaceId": ws, "requestId": request_id() } }),
                    )
                    .await?;
                }
                Ok(json!({ "taskId": p.task_id, "removed": who.json() }))
            }
            .await,
        )
    }

    /// Create a project (with a first section) in a workspace.
    #[tool(annotations(
        title = "Create project",
        read_only_hint = false,
        destructive_hint = false
    ))]
    async fn create_project(
        &self,
        Extension(c): Extension<Principal>,
        Parameters(p): Parameters<CreateProjectParams>,
    ) -> ToolResult {
        done(
            async {
                let name = p.name.trim();
                if name.is_empty() {
                    return Err("name can't be empty".into());
                }
                let ws = self.workspace(&c, p.workspace_id.as_deref()).await?;
                let mut input = json!({
                    "workspaceId": ws, "createdBy": c.teammate_id, "name": name, "requestId": request_id(),
                });
                if let Some(md) = &p.description {
                    input["description"] = self.doc(&c, &ws, md).await?;
                }
                if let Some(d) = &p.due_date {
                    input["dueDate"] = json!(due_to_utc(d, None, None)?.0);
                }
                let d = self
                    .gql(
                        &c,
                        "mutation($input: CreateProjectInput!) { createProject(input: $input) { id name workspaceId dueDate } }",
                        json!({ "input": input }),
                    )
                    .await?;
                Ok(json!({ "project": d["createProject"] }))
            }
            .await,
        )
    }

    /// Rename a project or change its Markdown description or due date.
    #[tool(annotations(
        title = "Update project",
        read_only_hint = false,
        destructive_hint = false
    ))]
    async fn update_project(
        &self,
        Extension(c): Extension<Principal>,
        Parameters(p): Parameters<UpdateProjectParams>,
    ) -> ToolResult {
        done(
            async {
                let (ws, _) = self.project(&c, &p.project_id).await?;
                let mut input = json!({ "id": p.project_id, "workspaceId": ws, "requestId": request_id() });
                if let Some(name) = &p.name {
                    if name.trim().is_empty() {
                        return Err("name can't be empty".into());
                    }
                    input["name"] = json!(name.trim());
                }
                if let Some(md) = &p.description {
                    input["description"] = self.doc(&c, &ws, md).await?;
                }
                match p.due_date.as_deref() {
                    Some(d) if is_none(d) => input["clearDueDate"] = json!(true),
                    Some(d) => input["dueDate"] = json!(due_to_utc(d, None, None)?.0),
                    None => {}
                }
                let d = self
                    .gql(
                        &c,
                        "mutation($input: UpdateProjectInput!) { updateProject(input: $input) { id name workspaceId dueDate } }",
                        json!({ "input": input }),
                    )
                    .await?;
                Ok(json!({ "project": d["updateProject"] }))
            }
            .await,
        )
    }

    /// Add a section to a project, or to your My Tasks.
    #[tool(annotations(
        title = "Create section",
        read_only_hint = false,
        destructive_hint = false
    ))]
    async fn create_section(
        &self,
        Extension(c): Extension<Principal>,
        Parameters(p): Parameters<CreateSectionParams>,
    ) -> ToolResult {
        done(
            async {
                let name = p.name.trim();
                if name.is_empty() {
                    return Err("name can't be empty".into());
                }
                let rid = request_id();
                if let Some(project_id) = &p.project_id {
                    let (ws, _) = self.project(&c, project_id).await?;
                    let d = self
                        .gql(
                            &c,
                            "mutation($input: CreateProjectTaskSectionInput!) { createProjectTaskSection(input: $input) { id } }",
                            json!({ "input": { "projectId": project_id, "workspaceId": ws, "requestId": rid } }),
                        )
                        .await?;
                    let id = s(&d, "createProjectTaskSection.id");
                    let d = self
                        .gql(
                            &c,
                            "mutation($input: UpdateProjectTaskSectionInput!) { updateProjectTaskSection(input: $input) { id name projectId } }",
                            json!({ "input": { "id": id, "name": name, "workspaceId": ws, "requestId": rid } }),
                        )
                        .await?;
                    return Ok(json!({ "section": d["updateProjectTaskSection"] }));
                }
                let ws = self.workspace(&c, p.workspace_id.as_deref()).await?;
                let d = self
                    .gql(
                        &c,
                        "mutation($input: CreateTeammateTaskSectionInput!) { createTeammateTaskSection(input: $input) { id } }",
                        json!({ "input": { "teammateId": c.teammate_id, "workspaceId": ws, "requestId": rid } }),
                    )
                    .await?;
                let id = s(&d, "createTeammateTaskSection.id");
                let d = self
                    .gql(
                        &c,
                        "mutation($input: UpdateTeammateTaskSectionInput!) { updateTeammateTaskSection(input: $input) { id name workspaceId } }",
                        json!({ "input": { "id": id, "name": name, "workspaceId": ws, "requestId": rid } }),
                    )
                    .await?;
                Ok(json!({ "section": d["updateTeammateTaskSection"] }))
            }
            .await,
        )
    }

    /// Rename a project or My Tasks section.
    #[tool(annotations(
        title = "Rename section",
        read_only_hint = false,
        destructive_hint = false
    ))]
    async fn rename_section(
        &self,
        Extension(c): Extension<Principal>,
        Parameters(p): Parameters<RenameSectionParams>,
    ) -> ToolResult {
        done(
            async {
                let name = p.name.trim();
                if name.is_empty() {
                    return Err("name can't be empty".into());
                }
                let rid = request_id();
                let d = match self.section(&c, &p.section_id).await? {
                    Section::Project { workspace_id, .. } => {
                        self.gql(
                            &c,
                            "mutation($input: UpdateProjectTaskSectionInput!) { s: updateProjectTaskSection(input: $input) { id name } }",
                            json!({ "input": { "id": p.section_id, "name": name, "workspaceId": workspace_id, "requestId": rid } }),
                        )
                        .await?
                    }
                    Section::MyTasks { workspace_id } => {
                        self.gql(
                            &c,
                            "mutation($input: UpdateTeammateTaskSectionInput!) { s: updateTeammateTaskSection(input: $input) { id name } }",
                            json!({ "input": { "id": p.section_id, "name": name, "workspaceId": workspace_id, "requestId": rid } }),
                        )
                        .await?
                    }
                };
                Ok(json!({ "section": d["s"] }))
            }
            .await,
        )
    }

    /// Delete a section. Its tasks move to another section unless
    /// `delete_tasks` is true.
    #[tool(annotations(
        title = "Delete section",
        read_only_hint = false,
        destructive_hint = true
    ))]
    async fn delete_section(
        &self,
        Extension(c): Extension<Principal>,
        Parameters(p): Parameters<DeleteSectionParams>,
    ) -> ToolResult {
        done(
            async {
                let delete_tasks = p.delete_tasks == Some(true);
                let (mutation, ws) = match self.section(&c, &p.section_id).await? {
                    Section::Project { workspace_id, .. } => (
                        if delete_tasks {
                            "mutation($input: DeleteProjectTaskSectionAndDeleteTasksInput!) { deleteProjectTaskSectionAndDeleteTasks(input: $input) { __typename } }"
                        } else {
                            "mutation($input: DeleteProjectTaskSectionAndKeepTasksInput!) { deleteProjectTaskSectionAndKeepTasks(input: $input) { __typename } }"
                        },
                        workspace_id,
                    ),
                    Section::MyTasks { workspace_id } => (
                        if delete_tasks {
                            "mutation($input: DeleteTeammateTaskSectionAndDeleteTasksInput!) { deleteTeammateTaskSectionAndDeleteTasks(input: $input) { __typename } }"
                        } else {
                            "mutation($input: DeleteTeammateTaskSectionAndKeepTasksInput!) { deleteTeammateTaskSectionAndKeepTasks(input: $input) { __typename } }"
                        },
                        workspace_id,
                    ),
                };
                self.gql(
                    &c,
                    mutation,
                    json!({ "input": { "id": p.section_id, "workspaceId": ws, "requestId": request_id() } }),
                )
                .await?;
                Ok(json!({ "deleted": p.section_id, "tasksDeleted": delete_tasks }))
            }
            .await,
        )
    }

    /// Download a file from a public URL on the server and attach it to a task.
    #[tool(annotations(
        title = "Upload attachment",
        read_only_hint = false,
        destructive_hint = false,
        open_world_hint = true
    ))]
    async fn upload_attachment(
        &self,
        Extension(c): Extension<Principal>,
        Parameters(p): Parameters<UploadParams>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let base = base_url_of(&ctx);
        done(self.upload_impl(&c, p, &base).await)
    }
}

impl PlanioMcp {
    async fn create_task_impl(&self, c: &Principal, p: CreateTaskParams) -> Result<String, String> {
        let name = p.name.trim().to_owned();
        if name.is_empty() {
            return Err("name can't be empty".into());
        }
        let rid = request_id();
        // Where the task goes, and its workspace.
        let (task_id, ws) = if let Some(project_id) = &p.project_id {
            let (ws, _) = self.project(c, project_id).await?;
            let section = match &p.section_id {
                Some(s) => s.clone(),
                None => {
                    let d = self
                        .gql(
                            c,
                            "query($p: ID!) { projectTaskSections(where: {projectID: $p}) { edges { node { id position } } } }",
                            json!({ "p": project_id }),
                        )
                        .await?;
                    let mut sections = nodes(&d["projectTaskSections"]);
                    sections.sort_by(|a, b| {
                        a["position"]
                            .as_f64()
                            .partial_cmp(&b["position"].as_f64())
                            .unwrap_or(std::cmp::Ordering::Equal)
                    });
                    sections
                        .first()
                        .map(|x| s(x, "id"))
                        .ok_or("the project has no sections; create one first")?
                }
            };
            let d = self
                .gql(
                    c,
                    "mutation($input: CreateProjectTaskInput!) { createProjectTask(input: $input) { taskId } }",
                    json!({ "input": {
                        "projectId": project_id, "projectTaskSectionId": section, "createdBy": c.teammate_id,
                        "workspaceId": ws, "taskParentId": p.parent_task_id, "requestId": rid,
                    } }),
                )
                .await?;
            (s(&d, "createProjectTask.taskId"), ws)
        } else if let Some(parent) = &p.parent_task_id {
            let ws = self.task_workspace(c, parent).await?;
            let d = self
                .gql(
                    c,
                    "mutation($input: CreateTaskInput!) { createTask(input: $input) { id } }",
                    json!({ "input": {
                        "createdBy": c.teammate_id, "taskParentId": parent, "isNew": false,
                        "workspaceId": ws, "requestId": rid,
                    } }),
                )
                .await?;
            (s(&d, "createTask.id"), ws)
        } else {
            let ws = self.workspace(c, p.workspace_id.as_deref()).await?;
            let sections = self.my_sections(c, &ws).await?;
            let section = match &p.section_id {
                Some(id) => {
                    if !sections.iter().any(|x| x["id"] == id.as_str()) {
                        return Err(format!(
                            "{id} is not one of your My Tasks sections (use list_sections)"
                        ));
                    }
                    id.clone()
                }
                None => sections
                    .iter()
                    .find(|x| x["recentlyAssigned"] != true)
                    .or(sections.first())
                    .map(|x| s(x, "id"))
                    .ok_or("you have no My Tasks sections")?,
            };
            let d = self
                .gql(
                    c,
                    "mutation($input: CreateTeammateTaskInput!) { createTeammateTask(input: $input) { taskId } }",
                    json!({ "input": {
                        "teammateId": c.teammate_id, "teammateTaskSectionId": section, "workspaceId": ws,
                        "taskParentId": Value::Null, "requestId": rid,
                    } }),
                )
                .await?;
            (s(&d, "createTeammateTask.taskId"), ws)
        };
        if task_id.is_empty() {
            return Err("the task could not be created".into());
        }
        let mut input = json!({
            "id": task_id, "name": name, "isNew": false, "workspaceId": ws, "requestId": rid,
        });
        if let Some(md) = &p.description {
            input["description"] = self.doc(c, &ws, md).await?;
        }
        if let Some(d) = &p.due_date {
            let (date, time) = due_to_utc(d, p.due_time.as_deref(), p.utc_offset.as_deref())?;
            input["dueDate"] = json!(date);
            if let Some(t) = time {
                input["dueTime"] = json!(t);
            }
        } else if p.due_time.is_some() {
            return Err("set due_date together with due_time".into());
        }
        if let Some(prio) = &p.priority
            && let Some(id) = self.priority(c, prio).await?
        {
            input["taskPriorityId"] = json!(id);
        }
        self.gql(
            c,
            "mutation($input: UpdateTaskInput!) { updateTask(input: $input) { id } }",
            json!({ "input": input }),
        )
        .await?;
        if let Some(who) = &p.assignee {
            self.set_assignee(c, &ws, &task_id, who).await?;
        }
        for tag in p.tags.iter().flatten() {
            let t = self.tag(c, &ws, tag, true).await?;
            self.add_tag_to(c, &ws, &task_id, &s(&t, "id")).await?;
        }
        Ok(task_id)
    }

    async fn set_assignee(
        &self,
        c: &Principal,
        ws: &str,
        task_id: &str,
        who: &str,
    ) -> Result<(), String> {
        if is_none(who) {
            let d = self
                .gql(
                    c,
                    "query($id: ID!) { task(where: {id: $id}) { assigneeId } }",
                    json!({ "id": task_id }),
                )
                .await?;
            if !s(&d, "task.assigneeId").is_empty() {
                self.gql(
                    c,
                    "mutation($input: UnassignTaskInput!) { unassignTask(input: $input) { task { id } } }",
                    json!({ "input": { "id": task_id, "workspaceId": ws, "requestId": request_id() } }),
                )
                .await?;
            }
            return Ok(());
        }
        let person = self.person(c, ws, who).await?;
        let d = self
            .gql(
                c,
                "query($id: ID!) { task(where: {id: $id}) { assigneeId } }",
                json!({ "id": task_id }),
            )
            .await?;
        if s(&d, "task.assigneeId") == person.id {
            return Ok(());
        }
        self.gql(
            c,
            "mutation($input: AssignTaskInput!) { assignTask(input: $input) { task { id } } }",
            json!({ "input": { "id": task_id, "assigneeId": person.id, "workspaceId": ws, "requestId": request_id() } }),
        )
        .await?;
        Ok(())
    }

    async fn add_tag_to(
        &self,
        c: &Principal,
        ws: &str,
        task_id: &str,
        tag_id: &str,
    ) -> Result<(), String> {
        let d = self
            .gql(
                c,
                "query($t: ID!, $g: ID!) { taskTags(where: {taskID: $t, tagID: $g}) { edges { node { id } } } }",
                json!({ "t": task_id, "g": tag_id }),
            )
            .await?;
        if nodes(&d["taskTags"]).is_empty() {
            self.gql(
                c,
                "mutation($input: CreateTaskTagInput!) { createTaskTag(input: $input) { id } }",
                json!({ "input": { "taskId": task_id, "tagId": tag_id, "workspaceId": ws, "requestId": request_id() } }),
            )
            .await?;
        }
        Ok(())
    }

    /// The task and workspace of a comment the caller can see.
    async fn comment_task(
        &self,
        c: &Principal,
        comment_id: &str,
    ) -> Result<(String, String), String> {
        let d = self
            .gql(
                c,
                "query($id: ID!) { taskFeed(where: {id: $id}) { id taskId } }",
                json!({ "id": comment_id }),
            )
            .await?;
        let task_id = s(&d, "taskFeed.taskId");
        if task_id.is_empty() {
            return Err(format!("comment {comment_id} not found"));
        }
        let ws = self
            .task_workspace(c, &task_id)
            .await
            .map_err(|_| format!("comment {comment_id} not found"))?;
        Ok((task_id, ws))
    }

    async fn section(&self, c: &Principal, section_id: &str) -> Result<Section, String> {
        match planio_core::id::table_for(section_id) {
            Some("project_task_sections") => {
                let d = self
                    .gql(
                        c,
                        "query($id: ID!) { projectTaskSection(where: {id: $id}) { id projectId } }",
                        json!({ "id": section_id }),
                    )
                    .await?;
                let project_id = s(&d, "projectTaskSection.projectId");
                if project_id.is_empty() {
                    return Err(format!("section {section_id} not found"));
                }
                let (workspace_id, _) = self.project(c, &project_id).await?;
                Ok(Section::Project {
                    project_id,
                    workspace_id,
                })
            }
            Some("teammate_task_sections") => {
                let d = self
                    .gql(
                        c,
                        "query($id: ID!) { teammateTaskSection(where: {id: $id}) { id teammateId workspaceId } }",
                        json!({ "id": section_id }),
                    )
                    .await?;
                if s(&d, "teammateTaskSection.teammateId") != c.teammate_id {
                    return Err(format!(
                        "section {section_id} is not one of your My Tasks sections"
                    ));
                }
                Ok(Section::MyTasks {
                    workspace_id: s(&d, "teammateTaskSection.workspaceId"),
                })
            }
            _ => Err(format!(
                "{section_id} is not a section id (use list_sections)"
            )),
        }
    }

    async fn move_task_impl(&self, c: &Principal, p: MoveTaskParams) -> Result<Value, String> {
        let task_ws = self.task_workspace(c, &p.task_id).await?;
        let rid = request_id();
        match self.section(c, &p.section_id).await? {
            Section::Project {
                project_id,
                workspace_id,
            } => {
                if workspace_id != task_ws {
                    return Err("the section is in another workspace".into());
                }
                let row_of = |task: String| {
                    let project_id = project_id.clone();
                    async move {
                        let d = self
                            .gql(
                                c,
                                "query($t: ID!, $p: ID!) { projectTasks(where: {taskID: $t, projectID: $p}) { edges { node { id } } } }",
                                json!({ "t": task, "p": project_id }),
                            )
                            .await?;
                        Ok::<_, String>(nodes(&d["projectTasks"]).first().map(|n| s(n, "id")))
                    }
                };
                let row = match row_of(p.task_id.clone()).await? {
                    Some(r) => r,
                    None => {
                        let d = self
                            .gql(
                                c,
                                "mutation($input: CreateProjectTaskByTaskIDInput!) { createProjectTaskByTaskId(input: $input) { id } }",
                                json!({ "input": { "projectId": project_id, "taskId": p.task_id, "workspaceId": workspace_id, "requestId": rid } }),
                            )
                            .await?;
                        s(&d, "createProjectTaskByTaskId.id")
                    }
                };
                let after = match &p.after_task_id {
                    Some(t) => Some(
                        row_of(t.clone())
                            .await?
                            .ok_or("after_task_id is not in that project")?,
                    ),
                    None => None,
                };
                let before = match &p.before_task_id {
                    Some(t) => Some(
                        row_of(t.clone())
                            .await?
                            .ok_or("before_task_id is not in that project")?,
                    ),
                    None => None,
                };
                self.gql(
                    c,
                    "mutation($input: MoveProjectTaskInput!) { moveProjectTask(input: $input) { id } }",
                    json!({ "input": {
                        "id": row, "projectTaskSectionId": p.section_id, "afterId": after, "beforeId": before,
                        "workspaceId": workspace_id, "requestId": rid,
                    } }),
                )
                .await?;
                Ok(
                    json!({ "taskId": p.task_id, "projectId": project_id, "sectionId": p.section_id }),
                )
            }
            Section::MyTasks { workspace_id } => {
                if workspace_id != task_ws {
                    return Err("the section is in another workspace".into());
                }
                let row_of = |task: String| async move {
                    let d = self
                        .gql(
                            c,
                            "query($t: ID!, $me: ID!) { teammateTasks(where: {taskID: $t, teammateID: $me}) { edges { node { id } } } }",
                            json!({ "t": task, "me": c.teammate_id }),
                        )
                        .await?;
                    Ok::<_, String>(nodes(&d["teammateTasks"]).first().map(|n| s(n, "id")))
                };
                let row = row_of(p.task_id.clone())
                    .await?
                    .ok_or("the task is not in your My Tasks (assign it to yourself first)")?;
                let after = match &p.after_task_id {
                    Some(t) => Some(
                        row_of(t.clone())
                            .await?
                            .ok_or("after_task_id is not in your My Tasks")?,
                    ),
                    None => None,
                };
                let before = match &p.before_task_id {
                    Some(t) => Some(
                        row_of(t.clone())
                            .await?
                            .ok_or("before_task_id is not in your My Tasks")?,
                    ),
                    None => None,
                };
                self.gql(
                    c,
                    "mutation($input: MoveTeammateTaskInput!) { moveTeammateTask(input: $input) { id } }",
                    json!({ "input": {
                        "id": row, "teammateTaskSectionId": p.section_id, "afterId": after, "beforeId": before,
                        "workspaceId": workspace_id, "requestId": rid,
                    } }),
                )
                .await?;
                Ok(json!({ "taskId": p.task_id, "myTasksSectionId": p.section_id }))
            }
        }
    }

    async fn upload_impl(
        &self,
        c: &Principal,
        p: UploadParams,
        base: &str,
    ) -> Result<Value, String> {
        let ws = self.task_workspace(c, &p.task_id).await?;
        let d = self
            .gql(
                c,
                "query($id: ID!) { task(where: {id: $id}) { id taskFeeds { id isFirst createdAt } projectTasks { projectId } } }",
                json!({ "id": p.task_id }),
            )
            .await?;
        let feeds = d["task"]["taskFeeds"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let feed_id = match &p.comment_id {
            Some(id) => {
                if !feeds.iter().any(|f| f["id"] == id.as_str()) {
                    return Err(format!("comment {id} is not on this task"));
                }
                id.clone()
            }
            None => feeds
                .iter()
                .find(|f| f["isFirst"] == true)
                .or(feeds.first())
                .map(|f| s(f, "id"))
                .ok_or("the task has no story to attach to; add a comment first")?,
        };
        let project_id = d["task"]["projectTasks"]
            .as_array()
            .and_then(|a| a.first())
            .map(|pt| s(pt, "projectId"))
            .unwrap_or_default();
        // Tasks only in My Tasks have no project: their files have an empty projectId.
        let max = self.state.uploads.cfg.max_bytes;
        let fetched = fetch::fetch(&p.url, max, self.state.fetch_allow_private).await?;
        let mut name = p
            .name
            .clone()
            .filter(|n| !n.trim().is_empty())
            .unwrap_or(fetched.name);
        // Text files are recognized by extension: give extension-less text one.
        if !name.contains('.')
            && fetched
                .content_type
                .as_deref()
                .is_some_and(|t| t.starts_with("text/plain") || t.starts_with("text/markdown"))
        {
            name.push_str(
                if fetched
                    .content_type
                    .as_deref()
                    .is_some_and(|t| t.starts_with("text/markdown"))
                {
                    ".md"
                } else {
                    ".txt"
                },
            );
        }
        let (row, workspace_id) = planio_core::repo::social::files::upload_task_file(
            &self.state.db,
            &self.state.uploads,
            &c.teammate_id,
            planio_core::repo::social::files::UploadTaskFile {
                task_id: p.task_id.clone(),
                project_id,
                task_feed_id: feed_id,
                original_name: &name,
                bytes: &fetched.bytes,
            },
        )
        .await
        .map_err(|e| match e {
            planio_core::Error::Invalid(m) => m,
            planio_core::Error::Forbidden => "you can't attach files to this task".into(),
            other => other.to_string(),
        })?;
        debug_assert_eq!(workspace_id, ws);
        // Same event as `POST /api/files`, so open task views add it live.
        self.state.bus.emit(
            planio_api::domains::social::task_files::TASK_FILE_CREATED,
            &workspace_id,
            &request_id(),
            &row.id,
            &row,
        );
        Ok(json!({
            "attachment": {
                "id": row.id, "name": row.name, "url": format!("{base}{}", row.src),
                "commentId": row.task_feed_id, "size": fetched.bytes.len(),
            },
            "taskId": p.task_id,
        }))
    }
}
