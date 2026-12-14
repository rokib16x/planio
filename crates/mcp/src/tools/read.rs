//! Read-only tools (available to `read` tokens).

use std::collections::HashMap;

use rmcp::{
    handler::server::{common::Extension, wrapper::Parameters},
    schemars::{self, JsonSchema},
    tool, tool_router,
};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{ToolResult, day_bounds, done, local_day, nodes, opt, parse_offset, s};
use crate::{PlanioMcp, Principal};

/// Task fields every listing shows.
pub(crate) const TASK_FIELDS: &str = "id name completed completedAt dueDate dueTime assigneeId taskParentId isNew taskPriority { name }";

/// A compact task, with the assignee's name.
pub(crate) fn task_summary(t: &Value, names: &HashMap<String, String>) -> Value {
    let assignee = s(t, "assigneeId");
    json!({
        "id": t["id"],
        "name": t["name"],
        "completed": t["completed"],
        "dueDate": opt(&t["dueDate"]),
        "dueTime": opt(&t["dueTime"]),
        "priority": t["taskPriority"]["name"].clone(),
        "assignee": if assignee.is_empty() { Value::Null } else {
            json!({ "id": assignee, "name": names.get(&assignee) })
        },
        "parentTaskId": opt(&t["taskParentId"]),
    })
}

#[derive(Debug, Deserialize, JsonSchema, Default)]
pub struct WorkspaceParams {
    /// Workspace id (from `whoami`). Optional when you belong to one workspace.
    pub workspace_id: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SectionsParams {
    /// List this project's sections. Omit to list your My Tasks sections.
    pub project_id: Option<String>,
    /// Workspace for My Tasks sections (optional when you belong to one workspace).
    pub workspace_id: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SearchParams {
    /// Text to look for (case-insensitive, matches anywhere in names/emails).
    pub query: String,
    /// Workspace to search (optional when you belong to one workspace).
    pub workspace_id: Option<String>,
    /// What to search: any of `tasks`, `projects`, `people` (default: all).
    pub kinds: Option<Vec<String>>,
    /// Include completed tasks (default false).
    pub include_completed: Option<bool>,
    /// Maximum results per kind (default 20, max 100).
    pub limit: Option<u32>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct TaskIdParams {
    /// Task id.
    pub task_id: String,
}

#[derive(Debug, Deserialize, JsonSchema, Default)]
pub struct MyTasksParams {
    /// Workspace (optional when you belong to one workspace).
    pub workspace_id: Option<String>,
    /// `false` (default) for open tasks, `true` for completed ones; omit the
    /// field with `include_all` to get both.
    pub completed: Option<bool>,
    /// Return open and completed tasks.
    pub include_all: Option<bool>,
    /// Only tasks due on or after this day (YYYY-MM-DD).
    pub due_after: Option<String>,
    /// Only tasks due on or before this day (YYYY-MM-DD).
    pub due_before: Option<String>,
    /// UTC offset for interpreting days, e.g. `+06:00` (default `+00:00`).
    pub utc_offset: Option<String>,
    /// Maximum tasks (default 100, max 500).
    pub limit: Option<u32>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ProjectTasksParams {
    /// Project id.
    pub project_id: String,
    /// Only this section.
    pub section_id: Option<String>,
    /// `false` (default) for open tasks, `true` for completed ones.
    pub completed: Option<bool>,
    /// Return open and completed tasks.
    pub include_all: Option<bool>,
    /// Maximum tasks (default 200, max 500).
    pub limit: Option<u32>,
}

#[derive(Debug, Deserialize, JsonSchema, Default)]
pub struct InboxParams {
    /// Workspace (optional when you belong to one workspace).
    pub workspace_id: Option<String>,
    /// Maximum entries, newest first (default 30, max 200).
    pub limit: Option<u32>,
}

fn task_filter(completed: Option<bool>, include_all: Option<bool>) -> Option<bool> {
    if include_all == Some(true) {
        None
    } else {
        Some(completed.unwrap_or(false))
    }
}

#[tool_router(router = read_tools, vis = "pub(crate)")]
impl PlanioMcp {
    /// Who you are in Planio: your teammate id, name, email, your workspaces,
    /// and what this token may do.
    #[tool(annotations(title = "Who am I", read_only_hint = true))]
    async fn whoami(&self, Extension(c): Extension<Principal>) -> ToolResult {
        done(
            async {
                let me = self.gql(&c, "{ me { id name email } }", json!({})).await?;
                let workspaces = self.workspaces(&c).await?;
                Ok(json!({
                    "teammate": me["me"],
                    "workspaces": workspaces,
                    "scopes": c.token.as_ref().map(|t| t.scopes.clone())
                        .unwrap_or_else(|| vec!["read".into(), "write".into()]),
                }))
            }
            .await,
        )
    }

    /// List the workspaces you belong to.
    #[tool(annotations(title = "List workspaces", read_only_hint = true))]
    async fn list_workspaces(&self, Extension(c): Extension<Principal>) -> ToolResult {
        done(
            self.workspaces(&c)
                .await
                .map(|w| json!({ "workspaces": w })),
        )
    }

    /// List the projects of a workspace (id, name, due date).
    #[tool(annotations(title = "List projects", read_only_hint = true))]
    async fn list_projects(
        &self,
        Extension(c): Extension<Principal>,
        Parameters(p): Parameters<WorkspaceParams>,
    ) -> ToolResult {
        done(
            async {
                let ws = self.workspace(&c, p.workspace_id.as_deref()).await?;
                let d = self
                    .gql(
                        &c,
                        "query($ws: ID!) { projects(where: {workspaceID: $ws}) { edges { node { id name dueDate createdAt } } } }",
                        json!({ "ws": ws }),
                    )
                    .await?;
                let mut projects: Vec<Value> = nodes(&d["projects"])
                    .into_iter()
                    .map(|p| json!({ "id": p["id"], "name": p["name"], "dueDate": opt(&p["dueDate"]) }))
                    .collect();
                projects.sort_by_key(|p| s(p, "name").to_lowercase());
                Ok(json!({ "workspaceId": ws, "projects": projects }))
            }
            .await,
        )
    }

    /// List the sections of a project, or of your My Tasks list, in order.
    #[tool(annotations(title = "List sections", read_only_hint = true))]
    async fn list_sections(
        &self,
        Extension(c): Extension<Principal>,
        Parameters(p): Parameters<SectionsParams>,
    ) -> ToolResult {
        done(
            async {
                if let Some(project_id) = p.project_id.as_deref() {
                    self.project(&c, project_id).await?;
                    let d = self
                        .gql(
                            &c,
                            "query($p: ID!) { projectTaskSections(where: {projectID: $p}) { edges { node { id name position } } } }",
                            json!({ "p": project_id }),
                        )
                        .await?;
                    let mut sections = nodes(&d["projectTaskSections"]);
                    sections.sort_by(|a, b| {
                        a["position"].as_f64().partial_cmp(&b["position"].as_f64()).unwrap_or(std::cmp::Ordering::Equal)
                    });
                    let sections: Vec<Value> = sections
                        .iter()
                        .map(|x| json!({ "id": x["id"], "name": x["name"] }))
                        .collect();
                    return Ok(json!({ "projectId": project_id, "sections": sections }));
                }
                let ws = self.workspace(&c, p.workspace_id.as_deref()).await?;
                let sections = self.my_sections(&c, &ws).await?;
                Ok(json!({ "workspaceId": ws, "myTasksSections": sections }))
            }
            .await,
        )
    }

    /// List the teammates of a workspace (id, name, email).
    #[tool(annotations(title = "List teammates", read_only_hint = true))]
    async fn list_teammates(
        &self,
        Extension(c): Extension<Principal>,
        Parameters(p): Parameters<WorkspaceParams>,
    ) -> ToolResult {
        done(
            async {
                let ws = self.workspace(&c, p.workspace_id.as_deref()).await?;
                let people: Vec<Value> = self
                    .people(&c, &ws)
                    .await?
                    .iter()
                    .map(|p| p.json())
                    .collect();
                Ok(json!({ "workspaceId": ws, "teammates": people }))
            }
            .await,
        )
    }

    /// List the tags of a workspace.
    #[tool(annotations(title = "List tags", read_only_hint = true))]
    async fn list_tags(
        &self,
        Extension(c): Extension<Principal>,
        Parameters(p): Parameters<WorkspaceParams>,
    ) -> ToolResult {
        done(
            async {
                let ws = self.workspace(&c, p.workspace_id.as_deref()).await?;
                let d = self
                    .gql(
                        &c,
                        "query($ws: ID!) { workspaceTags(workspaceId: $ws) { id name color { name color } } }",
                        json!({ "ws": ws }),
                    )
                    .await?;
                Ok(json!({ "workspaceId": ws, "tags": d["workspaceTags"] }))
            }
            .await,
        )
    }

    /// Search a workspace's tasks (in My Tasks lists and projects), projects
    /// and people by name.
    #[tool(annotations(title = "Search", read_only_hint = true))]
    async fn search(
        &self,
        Extension(c): Extension<Principal>,
        Parameters(p): Parameters<SearchParams>,
    ) -> ToolResult {
        done(
            async {
                let q = p.query.trim();
                if q.is_empty() {
                    return Err("query is empty".into());
                }
                let ws = self.workspace(&c, p.workspace_id.as_deref()).await?;
                let limit = p.limit.unwrap_or(20).clamp(1, 100);
                let kinds = p.kinds.clone().unwrap_or_default();
                let want = |k: &str| kinds.is_empty() || kinds.iter().any(|x| x.eq_ignore_ascii_case(k));
                let people = self.people(&c, &ws).await?;
                let names: HashMap<String, String> =
                    people.iter().map(|p| (p.id.clone(), p.name.clone())).collect();
                let mut out = json!({ "workspaceId": ws });
                if want("tasks") {
                    let mut filter = json!({
                        "nameContainsFold": q,
                        "or": [
                            { "hasTeammateTasksWith": [{ "workspaceID": ws }] },
                            { "hasProjectTasksWith": [{ "hasProjectWith": [{ "workspaceID": ws }] }] },
                        ],
                    });
                    if p.include_completed != Some(true) {
                        filter["completed"] = json!(false);
                    }
                    let d = self
                        .gql(
                            &c,
                            &format!("query($w: TaskWhereInput, $n: Int) {{ tasks(first: $n, where: $w) {{ edges {{ node {{ {TASK_FIELDS} projectTasks {{ project {{ id name }} }} }} }} }} }}"),
                            json!({ "w": filter, "n": limit }),
                        )
                        .await?;
                    let tasks: Vec<Value> = nodes(&d["tasks"])
                        .iter()
                        .map(|t| {
                            let mut v = task_summary(t, &names);
                            v["projects"] = json!(t["projectTasks"].as_array().map(|a| a.iter().map(|x| x["project"].clone()).collect::<Vec<_>>()));
                            v
                        })
                        .collect();
                    out["tasks"] = json!(tasks);
                }
                if want("projects") {
                    let d = self
                        .gql(
                            &c,
                            "query($ws: ID!, $q: String!, $n: Int) { projects(first: $n, where: {workspaceID: $ws, nameContainsFold: $q}) { edges { node { id name dueDate } } } }",
                            json!({ "ws": ws, "q": q, "n": limit }),
                        )
                        .await?;
                    out["projects"] = json!(nodes(&d["projects"]));
                }
                if want("people") {
                    let lower = q.to_lowercase();
                    let found: Vec<Value> = people
                        .iter()
                        .filter(|p| p.name.to_lowercase().contains(&lower) || p.email.to_lowercase().contains(&lower))
                        .take(limit as usize)
                        .map(|p| p.json())
                        .collect();
                    out["people"] = json!(found);
                }
                Ok(out)
            }
            .await,
        )
    }

    /// Everything about one task: name, Markdown description, status, due
    /// date/time, priority, assignee, projects and sections, tags,
    /// collaborators, subtasks, comments (Markdown), likes and attachments.
    #[tool(annotations(title = "Get task", read_only_hint = true))]
    async fn get_task(
        &self,
        Extension(c): Extension<Principal>,
        Parameters(p): Parameters<TaskIdParams>,
        ctx: rmcp::service::RequestContext<rmcp::RoleServer>,
    ) -> ToolResult {
        let base = crate::base_url_of(&ctx);
        done(self.task_details(&c, &p.task_id, &base).await)
    }

    /// Your My Tasks list (tasks assigned to you), with section, due date and
    /// priority. Filter by completion and a due-date range.
    #[tool(annotations(title = "List My Tasks", read_only_hint = true))]
    async fn list_my_tasks(
        &self,
        Extension(c): Extension<Principal>,
        Parameters(p): Parameters<MyTasksParams>,
    ) -> ToolResult {
        done(
            async {
                let ws = self.workspace(&c, p.workspace_id.as_deref()).await?;
                let offset = parse_offset(p.utc_offset.as_deref().unwrap_or("+00:00"))?;
                let mut filter = serde_json::Map::new();
                if let Some(done) = task_filter(p.completed, p.include_all) {
                    filter.insert("completed".into(), json!(done));
                }
                if let Some(d) = p.due_after.as_deref() {
                    filter.insert("dueDateGTE".into(), json!(day_bounds(d, &offset, false)?));
                }
                if let Some(d) = p.due_before.as_deref() {
                    filter.insert("dueDateLTE".into(), json!(day_bounds(d, &offset, true)?));
                }
                let d = self
                    .gql(
                        &c,
                        &format!("query($me: ID!, $ws: ID!, $t: [TaskWhereInput!]) {{ teammateTasks(where: {{teammateID: $me, workspaceID: $ws, hasTaskWith: $t}}) {{ edges {{ node {{ id position teammateTaskSection {{ id name position }} task {{ {TASK_FIELDS} }} }} }} }} }}"),
                        json!({ "me": c.teammate_id, "ws": ws, "t": [Value::Object(filter)] }),
                    )
                    .await?;
                let mut rows = nodes(&d["teammateTasks"]);
                let pos = |v: &Value, k: &str| v.pointer(k).and_then(Value::as_f64).unwrap_or(0.0);
                rows.sort_by(|a, b| {
                    (pos(a, "/teammateTaskSection/position"), pos(a, "/position"))
                        .partial_cmp(&(pos(b, "/teammateTaskSection/position"), pos(b, "/position")))
                        .unwrap_or(std::cmp::Ordering::Equal)
                });
                let limit = p.limit.unwrap_or(100).clamp(1, 500) as usize;
                let total = rows.len();
                let names = HashMap::from([(c.teammate_id.clone(), "you".to_owned())]);
                let tasks: Vec<Value> = rows
                    .iter()
                    .take(limit)
                    .map(|r| {
                        let mut t = task_summary(&r["task"], &names);
                        t["section"] = json!({ "id": r["teammateTaskSection"]["id"], "name": r["teammateTaskSection"]["name"] });
                        t["dueDay"] = json!(local_day(&s(&r["task"], "dueDate"), &offset));
                        t
                    })
                    .collect();
                Ok(json!({ "workspaceId": ws, "total": total, "tasks": tasks }))
            }
            .await,
        )
    }

    /// The tasks of a project in board/list order, grouped by section.
    #[tool(annotations(title = "List project tasks", read_only_hint = true))]
    async fn list_project_tasks(
        &self,
        Extension(c): Extension<Principal>,
        Parameters(p): Parameters<ProjectTasksParams>,
    ) -> ToolResult {
        done(
            async {
                let (ws, project) = self.project(&c, &p.project_id).await?;
                let mut where_ = json!({ "projectID": p.project_id });
                if let Some(section) = &p.section_id {
                    where_["projectTaskSectionID"] = json!(section);
                }
                if let Some(done) = task_filter(p.completed, p.include_all) {
                    where_["hasTaskWith"] = json!([{ "completed": done }]);
                }
                let d = self
                    .gql(
                        &c,
                        &format!("query($w: ProjectTaskWhereInput) {{ projectTasks(where: $w) {{ edges {{ node {{ id position projectTaskSection {{ id name position }} task {{ {TASK_FIELDS} }} }} }} }} }}"),
                        json!({ "w": where_ }),
                    )
                    .await?;
                let mut rows = nodes(&d["projectTasks"]);
                let pos = |v: &Value, k: &str| v.pointer(k).and_then(Value::as_f64).unwrap_or(0.0);
                rows.sort_by(|a, b| {
                    (pos(a, "/projectTaskSection/position"), pos(a, "/position"))
                        .partial_cmp(&(pos(b, "/projectTaskSection/position"), pos(b, "/position")))
                        .unwrap_or(std::cmp::Ordering::Equal)
                });
                let names: HashMap<String, String> = self
                    .people(&c, &ws)
                    .await?
                    .into_iter()
                    .map(|p| (p.id, p.name))
                    .collect();
                let limit = p.limit.unwrap_or(200).clamp(1, 500) as usize;
                let tasks: Vec<Value> = rows
                    .iter()
                    .take(limit)
                    .map(|r| {
                        let mut t = task_summary(&r["task"], &names);
                        t["section"] = json!({ "id": r["projectTaskSection"]["id"], "name": r["projectTaskSection"]["name"] });
                        t
                    })
                    .collect();
                Ok(json!({
                    "project": { "id": project["id"], "name": project["name"], "workspaceId": ws },
                    "total": rows.len(),
                    "tasks": tasks,
                }))
            }
            .await,
        )
    }

    /// Your Inbox: recent notifications in a workspace, newest first (same as
    /// `list_notifications`).
    #[tool(annotations(title = "List Inbox", read_only_hint = true))]
    async fn list_inbox(
        &self,
        Extension(c): Extension<Principal>,
        Parameters(p): Parameters<InboxParams>,
    ) -> ToolResult {
        done(
            self.notifications_impl(
                &c,
                super::notify::ListNotificationsParams {
                    workspace_id: p.workspace_id,
                    limit: p.limit,
                    ..Default::default()
                },
            )
            .await,
        )
    }

    /// The files attached to a task (name, type, download URL, comment it belongs to).
    #[tool(annotations(title = "List attachments", read_only_hint = true))]
    async fn list_attachments(
        &self,
        Extension(c): Extension<Principal>,
        Parameters(p): Parameters<TaskIdParams>,
        ctx: rmcp::service::RequestContext<rmcp::RoleServer>,
    ) -> ToolResult {
        let base = crate::base_url_of(&ctx);
        done(
            async {
                self.task_workspace(&c, &p.task_id).await?;
                let d = self
                    .gql(
                        &c,
                        "query($id: ID!) { taskFiles(where: {taskID: $id}) { edges { node { id name src taskFeedId createdAt fileType { typeCode } } } } }",
                        json!({ "id": p.task_id }),
                    )
                    .await?;
                let files: Vec<Value> = nodes(&d["taskFiles"])
                    .iter()
                    .map(|f| attachment(f, &base))
                    .collect();
                Ok(json!({ "taskId": p.task_id, "attachments": files }))
            }
            .await,
        )
    }
}

pub(crate) fn attachment(f: &Value, base: &str) -> Value {
    json!({
        "id": f["id"], "name": f["name"], "type": f["fileType"]["typeCode"],
        "url": format!("{base}{}", s(f, "src")), "commentId": f["taskFeedId"], "createdAt": f["createdAt"],
    })
}

impl PlanioMcp {
    /// My Tasks sections of the caller in a workspace, in order.
    pub(crate) async fn my_sections(&self, c: &Principal, ws: &str) -> Result<Vec<Value>, String> {
        let d = self
            .gql(
                c,
                "query($me: ID!, $ws: ID!) { teammateTaskSections(where: {teammateID: $me, workspaceID: $ws}) { edges { node { id name assigned position } } } }",
                json!({ "me": c.teammate_id, "ws": ws }),
            )
            .await?;
        let mut sections = nodes(&d["teammateTaskSections"]);
        sections.sort_by(|a, b| {
            a["position"]
                .as_f64()
                .partial_cmp(&b["position"].as_f64())
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        Ok(sections
            .iter()
            .map(|x| json!({ "id": x["id"], "name": x["name"], "recentlyAssigned": x["assigned"] }))
            .collect())
    }

    /// The full task view used by `get_task` (and returned by writes).
    pub(crate) async fn task_details(
        &self,
        c: &Principal,
        task_id: &str,
        base: &str,
    ) -> Result<Value, String> {
        let ws = self.task_workspace(c, task_id).await?;
        let d = self
            .gql(
                c,
                "query($id: ID!) {
                  task(where: {id: $id}) {
                    id name description completed completedAt dueDate dueTime isNew createdAt updatedAt
                    assigneeId createdBy taskParentId taskPriority { name }
                    parentTask { id name }
                    subTasks { id name completed dueDate assigneeId position }
                    taskTags { id tag { id name } }
                    taskCollaborators { id teammate { id name email } }
                    taskFiles { id name src taskFeedId createdAt fileType { typeCode } }
                    taskFeeds { id teammateId description isFirst isPinned createdAt updatedAt }
                    taskFeedLikes { id teammateId taskFeedId }
                    taskLikes { id teammateId }
                    projectTasks { id projectId project { id name } projectTaskSection { id name } }
                  }
                  teammateTasks(where: {taskID: $id}) { edges { node { id teammateId teammateTaskSection { id name } } } }
                  deletedTasks(where: {taskID: $id}) { edges { node { id } } }
                }",
                json!({ "id": task_id }),
            )
            .await?;
        let t = &d["task"];
        if t.is_null() {
            return Err(format!("task {task_id} not found"));
        }
        let people = self.people(c, &ws).await?;
        let names: HashMap<String, String> = people
            .iter()
            .map(|p| (p.id.clone(), p.name.clone()))
            .collect();
        let name_of = |id: &str| names.get(id).cloned().unwrap_or_else(|| id.to_owned());

        // Hide trashed subtasks.
        let sub_ids: Vec<String> = t["subTasks"]
            .as_array()
            .map(|a| a.iter().map(|x| s(x, "id")).collect())
            .unwrap_or_default();
        let trashed: Vec<String> = if sub_ids.is_empty() {
            Vec::new()
        } else {
            let d = self
                .gql(
                    c,
                    "query($ids: [ID!]) { deletedTasks(where: {taskIDIn: $ids}) { edges { node { taskId } } } }",
                    json!({ "ids": sub_ids }),
                )
                .await?;
            nodes(&d["deletedTasks"])
                .iter()
                .map(|x| s(x, "taskId"))
                .collect()
        };
        let mut subtasks: Vec<Value> = t["subTasks"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .filter(|x| !trashed.contains(&s(x, "id")))
            .collect();
        subtasks.sort_by(|a, b| {
            a["position"]
                .as_f64()
                .partial_cmp(&b["position"].as_f64())
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        let subtasks: Vec<Value> = subtasks
            .iter()
            .map(|x| {
                let a = s(x, "assigneeId");
                json!({
                    "id": x["id"], "name": x["name"], "completed": x["completed"], "dueDate": opt(&x["dueDate"]),
                    "assignee": if a.is_empty() { Value::Null } else { json!(name_of(&a)) },
                })
            })
            .collect();

        let feed_likes = t["taskFeedLikes"].as_array().cloned().unwrap_or_default();
        let mut feeds = t["taskFeeds"].as_array().cloned().unwrap_or_default();
        feeds.sort_by_key(|f| s(f, "createdAt"));
        let comments: Vec<Value> = feeds
            .iter()
            .filter(|f| !(f["isFirst"] == true && crate::markdown::to_markdown(&f["description"], &|_, _| None).is_empty()))
            .map(|f| {
                let id = s(f, "id");
                let likes: Vec<String> = feed_likes
                    .iter()
                    .filter(|l| s(l, "taskFeedId") == id)
                    .map(|l| name_of(&s(l, "teammateId")))
                    .collect();
                json!({
                    "id": id, "author": { "id": f["teammateId"], "name": name_of(&s(f, "teammateId")) },
                    "text": self.md(&f["description"], &names), "pinned": f["isPinned"],
                    "createdAt": f["createdAt"], "updatedAt": f["updatedAt"], "likes": likes,
                })
            })
            .collect();
        let first_feed = feeds
            .iter()
            .find(|f| f["isFirst"] == true)
            .map(|f| f["id"].clone());

        let assignee = s(t, "assigneeId");
        let projects: Vec<Value> = t["projectTasks"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .iter()
            .map(|pt| json!({ "id": pt["project"]["id"], "name": pt["project"]["name"], "section": pt["projectTaskSection"] }))
            .collect();
        let my_tasks: Vec<Value> = nodes(&d["teammateTasks"])
            .iter()
            .map(|tt| json!({ "teammate": name_of(&s(tt, "teammateId")), "section": tt["teammateTaskSection"] }))
            .collect();
        Ok(json!({
            "id": t["id"],
            "workspaceId": ws,
            "url": format!("{base}/my_tasks/list/task/{task_id}"),
            "name": t["name"],
            "description": self.md(&t["description"], &names),
            "completed": t["completed"],
            "completedAt": opt(&t["completedAt"]),
            "deleted": !nodes(&d["deletedTasks"]).is_empty(),
            "dueDate": opt(&t["dueDate"]),
            "dueTime": opt(&t["dueTime"]),
            "priority": t["taskPriority"]["name"].clone(),
            "assignee": if assignee.is_empty() { Value::Null } else { json!({ "id": assignee, "name": name_of(&assignee) }) },
            "createdBy": { "id": t["createdBy"], "name": name_of(&s(t, "createdBy")) },
            "createdAt": t["createdAt"],
            "updatedAt": t["updatedAt"],
            "parentTask": t["parentTask"],
            "projects": projects,
            "myTasks": my_tasks,
            "tags": t["taskTags"].as_array().map(|a| a.iter().map(|x| x["tag"].clone()).collect::<Vec<_>>()),
            "collaborators": t["taskCollaborators"].as_array().map(|a| a.iter().map(|x| x["teammate"].clone()).collect::<Vec<_>>()),
            "likes": t["taskLikes"].as_array().map(|a| a.iter().map(|x| json!(name_of(&s(x, "teammateId")))).collect::<Vec<_>>()),
            "subtasks": subtasks,
            "comments": comments,
            "firstCommentId": first_feed,
            "attachments": t["taskFiles"].as_array().map(|a| a.iter().map(|f| attachment(f, base)).collect::<Vec<_>>()),
        }))
    }
}
