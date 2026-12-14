//! Task mutations shared by every task view (tasks, My Tasks rows, project rows,
//! tags, likes). All are optimistic: the shared stores
//! change first, the mutation runs, and a failure restores the snapshot and toasts.

use chrono::NaiveDate;
use leptos::{prelude::*, task::spawn_local};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};

use super::{dates, graphql as q, model::*};
use crate::{
    api::{gql, handle_error},
    components::ui::{Toasts, use_toasts},
    realtime::request_id_value,
    state::{
        entities::{EntityState, OrderKey, ProjectTask, Task, TaskLike, TaskTag, TeammateTask},
        global::GlobalState,
    },
};

/// Run a document in the background; `ok` gets the decoded data, `err` runs (after the
/// error toast) on failure.
pub fn run<T: DeserializeOwned + 'static>(
    toasts: Toasts,
    title: &'static str,
    doc: &'static str,
    vars: Value,
    ok: impl FnOnce(T) + 'static,
    err: impl FnOnce() + 'static,
) {
    spawn_local(async move {
        // The callbacks run outside any view; reading stores there must not subscribe.
        match gql::<T>(doc, vars).await {
            Ok(d) => untrack(|| ok(d)),
            Err(e) => {
                untrack(err);
                let e = handle_error(e);
                toasts.error(title, e.to_string());
            }
        }
    });
}

/// A client-side id for optimistic rows (replaced by the server's on success).
pub fn temp_id(prefix: &str) -> String {
    format!(
        "tmp-{prefix}-{:x}{:x}",
        (js_sys::Math::random() * 1e15) as u64,
        (js_sys::Math::random() * 1e15) as u64
    )
}

pub fn is_temp(id: &str) -> bool {
    id.starts_with("tmp-")
}

/// The optimistic position of a row put at `index` of `list` (the positions of
/// the target list without it, in order): the midpoint of its neighbours, or
/// one past the first/last — the server's rule. When the gap is used up the
/// guess ties with a neighbour until the server's renumbered rows arrive.
pub fn local_position(list: &[Option<f64>], index: usize) -> f64 {
    let prev = index
        .checked_sub(1)
        .and_then(|i| list.get(i))
        .copied()
        .flatten();
    let next = list.get(index).copied().flatten();
    match (prev, next) {
        (Some(p), Some(n)) => p + (n - p) / 2.0,
        (Some(p), None) => p + 1.0,
        (None, Some(n)) => n - 1.0,
        (None, None) => list.iter().flatten().fold(0.0, |a: f64, b| a.max(*b)) + 1.0,
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AssignData {
    assign_task: AssignPayload,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AssignPayload {
    teammate_task: Option<TeammateTaskRes>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct UnassignData {
    unassign_task: UnassignPayload,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct UnassignPayload {
    teammate_task_id: Option<String>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct UndeleteData {
    undelete_task: UndeletePayload,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UndeletePayload {
    pub teammate_task: Option<TeammateTaskRes>,
    #[serde(default)]
    pub project_tasks: Vec<ProjectTaskRow>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CreateTeammateTaskData {
    create_teammate_task: TeammateTaskRes,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CreateProjectTaskData {
    create_project_task: ProjectTaskRes,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CreateProjectTaskByTaskIdData {
    create_project_task_by_task_id: ProjectTaskRes,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CreateTaskTagData {
    create_task_tag: TaskTagRes,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CreateTaskLikeData {
    create_task_like: TaskLike,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SubTasksData {
    tasks: crate::api::Connection<TaskRes>,
}

/// `Copy` handle with every task command.
#[derive(Clone, Copy)]
pub struct TaskCommands {
    pub es: EntityState,
    pub g: GlobalState,
    pub toasts: Toasts,
    rid: StoredValue<String>,
}

impl TaskCommands {
    /// Must be created inside the app (needs the stores, toaster and request id).
    pub fn new() -> Self {
        Self {
            es: expect_context::<EntityState>(),
            g: expect_context::<GlobalState>(),
            toasts: use_toasts(),
            rid: request_id_value(),
        }
    }

    pub fn request_id(&self) -> String {
        self.rid.get_value()
    }

    fn workspace_id(&self) -> String {
        self.g
            .workspace
            .with_untracked(|w| w.as_ref().map(|w| w.id.clone()))
            .unwrap_or_default()
    }

    fn me_id(&self) -> String {
        self.g
            .me
            .with_untracked(|m| m.as_ref().map(|m| m.id.clone()))
            .unwrap_or_default()
    }

    /// Apply locally, send `input` (merged with id/workspace/request).
    pub fn set_task(
        &self,
        id: &str,
        apply: impl FnOnce(&mut Task),
        mut input: Value,
        title: &'static str,
    ) {
        if is_temp(id) {
            self.es.tasks.update(id, apply);
            return;
        }
        input["id"] = json!(id);
        input["workspaceId"] = json!(self.workspace_id());
        input["requestId"] = json!(self.request_id());
        self.es.tasks.optimistic_update(
            id,
            apply,
            async move {
                gql::<Value>(q::UPDATE_TASK, json!({ "input": input }))
                    .await
                    .map(|_| ())
            },
            title,
        );
    }

    /// `setTaskName`: skips no-op edits and clears `isNew` once named.
    pub fn set_name(&self, id: &str, name: String) {
        let Some(prev) = self.es.tasks.get_untracked_task(id) else {
            return;
        };
        if prev.is_new && prev.name.is_empty() && name.is_empty() {
            return;
        }
        if !prev.is_new && prev.name == name {
            return;
        }
        let clear_new = prev.is_new && !name.is_empty();
        let mut input = json!({ "name": name });
        if clear_new {
            input["isNew"] = json!(false);
        }
        let n = name.clone();
        self.set_task(
            id,
            move |t| {
                t.name = n;
                if clear_new {
                    t.is_new = false;
                }
            },
            input,
            "Couldn't rename the task",
        );
    }

    pub fn set_completed(&self, id: &str, completed: bool) {
        let now = dates::now_rfc3339();
        let input = if completed {
            json!({ "completed": true, "completedAt": now })
        } else {
            json!({ "completed": false, "clearCompletedAt": true })
        };
        self.set_task(
            id,
            move |t| {
                t.completed = completed;
                t.completed_at = if completed { now } else { String::new() };
            },
            input,
            "Couldn't update the task",
        );
    }

    pub fn set_due_date(&self, id: &str, date: Option<NaiveDate>) {
        match date {
            Some(d) => {
                let v = dates::due_date_to_server(d);
                let local = v.clone();
                self.set_task(
                    id,
                    move |t| t.due_date = local,
                    json!({ "dueDate": v }),
                    "Couldn't set the due date",
                );
            }
            None => self.set_task(
                id,
                |t| t.due_date.clear(),
                json!({ "clearDueDate": true }),
                "Couldn't clear the due date",
            ),
        }
    }

    pub fn set_priority(&self, id: &str, priority_id: Option<String>) {
        match priority_id {
            Some(p) => {
                let v = p.clone();
                self.set_task(
                    id,
                    move |t| t.task_priority_id = v,
                    json!({ "taskPriorityId": p }),
                    "Couldn't set the priority",
                )
            }
            None => self.set_task(
                id,
                |t| t.task_priority_id.clear(),
                json!({ "clearTaskPriority": true }),
                "Couldn't clear the priority",
            ),
        }
    }

    /// `assignTask`: also creates the assignee's teammate task (in their "Recently assigned").
    pub fn assign(&self, id: &str, assignee_id: String) {
        let Some(prev) = self.es.tasks.get_untracked_task(id) else {
            return;
        };
        if prev.assignee_id == assignee_id {
            return;
        }
        let es = self.es;
        let tid = id.to_owned();
        let a = assignee_id.clone();
        es.tasks.update(id, |t| t.assignee_id = a);
        let vars = json!({ "input": { "id": id, "assigneeId": assignee_id, "workspaceId": self.workspace_id(), "requestId": self.request_id() } });
        run::<AssignData>(
            self.toasts,
            "Couldn't assign the task",
            q::ASSIGN_TASK,
            vars,
            move |d| {
                if let Some(tt) = d.assign_task.teammate_task {
                    // Keep the local task row (the payload may lag behind optimistic edits).
                    es.teammate_tasks.upsert(tt.entity());
                }
            },
            move || {
                es.tasks.update(&tid, |t| t.assignee_id = prev.assignee_id);
            },
        );
    }

    pub fn unassign(&self, id: &str) {
        let Some(prev) = self.es.tasks.get_untracked_task(id) else {
            return;
        };
        let es = self.es;
        let tid = id.to_owned();
        es.tasks.update(id, |t| t.assignee_id.clear());
        let vars = json!({ "input": { "id": id, "workspaceId": self.workspace_id(), "requestId": self.request_id() } });
        run::<UnassignData>(
            self.toasts,
            "Couldn't unassign the task",
            q::UNASSIGN_TASK,
            vars,
            move |d| {
                if let Some(tt) = d.unassign_task.teammate_task_id {
                    es.teammate_tasks.remove(&tt);
                }
            },
            move || {
                es.tasks.update(&tid, |t| t.assignee_id = prev.assignee_id);
            },
        );
    }

    /// `deleteTask`: removes the task's teammate/project rows (the task then disappears
    /// from every view); `on_done` runs after the server confirmed.
    pub fn delete_task(&self, id: &str, on_done: impl FnOnce() + 'static) {
        let es = self.es;
        if is_temp(id) {
            es.tasks.remove(id);
            es.teammate_tasks
                .with_all(|v| {
                    v.iter()
                        .filter(|t| t.task_id == id)
                        .map(|t| t.id.clone())
                        .collect::<Vec<_>>()
                })
                .into_iter()
                .for_each(|tt| es.teammate_tasks.remove(&tt));
            return;
        }
        let tts: Vec<TeammateTask> = es
            .teammate_tasks
            .with_all(|v| v.iter().filter(|t| t.task_id == id).cloned().collect());
        let pts: Vec<ProjectTask> = es
            .project_tasks
            .with_all(|v| v.iter().filter(|t| t.task_id == id).cloned().collect());
        for t in &tts {
            es.teammate_tasks.remove(&t.id);
        }
        for p in &pts {
            es.project_tasks.remove(&p.id);
        }
        let vars = json!({ "input": { "taskId": id, "workspaceId": self.workspace_id(), "requestId": self.request_id() } });
        run::<Value>(
            self.toasts,
            "Couldn't delete the task",
            q::DELETE_TASK,
            vars,
            move |_| on_done(),
            move || {
                es.teammate_tasks.upsert_many(tts);
                es.project_tasks.upsert_many(pts);
            },
        );
    }

    pub fn undelete_task(&self, id: &str) {
        let es = self.es;
        let vars = json!({ "input": { "taskId": id, "workspaceId": self.workspace_id(), "requestId": self.request_id() } });
        run::<UndeleteData>(
            self.toasts,
            "Couldn't restore the task",
            q::UNDELETE_TASK,
            vars,
            move |d| {
                if let Some(tt) = d.undelete_task.teammate_task {
                    normalize_teammate_tasks(&es, vec![tt]);
                }
                for p in d.undelete_task.project_tasks {
                    es.project_tasks.upsert(p.into_entity());
                }
            },
            || {},
        );
    }

    /// Insert an optimistic, focused "new task" row and create it on the server
    /// (`addTeammateTask` / `addProjectTask`). `due_date` is applied after creation
    /// (calendar "add task on a day").
    pub fn add_task(&self, scope: AddTaskScope, due_date: Option<NaiveDate>) -> String {
        let es = self.es;
        let me = self.me_id();
        let tmp = temp_id("task");
        let now = dates::now_rfc3339();
        es.tasks.upsert(Task {
            id: tmp.clone(),
            is_new: true,
            created_by: me.clone(),
            assignee_id: if matches!(scope, AddTaskScope::MyTasks { .. }) {
                me.clone()
            } else {
                String::new()
            },
            due_date: due_date.map(dates::due_date_to_server).unwrap_or_default(),
            created_at: now.clone(),
            updated_at: now.clone(),
            ..Default::default()
        });
        let this = *self;
        let tmp_row = temp_id("row");
        let tmp_f = tmp.clone();
        let finish = move |task_id: String| {
            // Carry what the user typed meanwhile, keep the row focused.
            let typed = es
                .tasks
                .get_untracked_task(&tmp_f)
                .map(|t| t.name)
                .unwrap_or_default();
            es.tasks.remove(&tmp_f);
            es.tasks.update(&task_id, |t| {
                t.is_new = true;
                if !typed.is_empty() {
                    t.name = typed.clone();
                }
            });
            if !typed.is_empty() {
                // Persist the name typed before the task existed (the row stays
                // focused/new locally until the user leaves it).
                this.set_task(
                    &task_id,
                    |_| {},
                    json!({ "name": typed }),
                    "Couldn't rename the task",
                );
            }
            if let Some(d) = due_date {
                this.set_due_date(&task_id, Some(d));
            }
        };
        match scope {
            AddTaskScope::MyTasks { section_id } => {
                es.teammate_tasks.upsert(TeammateTask {
                    id: tmp_row.clone(),
                    teammate_id: me.clone(),
                    task_id: tmp.clone(),
                    teammate_task_section_id: section_id.clone(),
                    workspace_id: self.workspace_id(),
                    created_at: now.clone(),
                    updated_at: now,
                    position: None,
                });
                let vars = json!({ "input": {
                    "teammateId": me, "teammateTaskSectionId": section_id, "workspaceId": self.workspace_id(),
                    "taskParentId": Value::Null, "requestId": self.request_id(),
                } });
                let tmp2 = tmp.clone();
                let row2 = tmp_row.clone();
                run::<CreateTeammateTaskData>(
                    self.toasts,
                    "Couldn't add the task",
                    q::CREATE_TEAMMATE_TASK,
                    vars,
                    move |d| {
                        let task_id = d.create_teammate_task.task_id.clone();
                        es.teammate_tasks.remove(&row2);
                        normalize_teammate_tasks(&es, vec![d.create_teammate_task]);
                        finish(task_id);
                    },
                    move || {
                        es.teammate_tasks.remove(&tmp_row);
                        es.tasks.remove(&tmp2);
                    },
                );
            }
            AddTaskScope::Project {
                project_id,
                section_id,
            } => {
                es.project_tasks.upsert(ProjectTask {
                    id: tmp_row.clone(),
                    project_id: project_id.clone(),
                    task_id: tmp.clone(),
                    project_task_section_id: section_id.clone(),
                    created_at: now.clone(),
                    updated_at: now,
                    position: None,
                });
                let vars = json!({ "input": {
                    "projectId": project_id, "projectTaskSectionId": section_id, "createdBy": me,
                    "workspaceId": self.workspace_id(), "taskParentId": Value::Null, "requestId": self.request_id(),
                } });
                let tmp2 = tmp.clone();
                let row2 = tmp_row.clone();
                run::<CreateProjectTaskData>(
                    self.toasts,
                    "Couldn't add the task",
                    q::CREATE_PROJECT_TASK,
                    vars,
                    move |d| {
                        let task_id = d.create_project_task.task_id.clone();
                        es.project_tasks.remove(&row2);
                        normalize_project_tasks(&es, vec![d.create_project_task]);
                        finish(task_id);
                    },
                    move || {
                        es.project_tasks.remove(&tmp_row);
                        es.tasks.remove(&tmp2);
                    },
                );
            }
        }
        tmp
    }

    /// Move a task to another section of My Tasks (`setTeammateTaskByTaskId`).
    pub fn move_teammate_task(&self, task_id: &str, section_id: String) {
        let me = self.me_id();
        let Some(tt) = self.es.teammate_tasks.with_all(|v| {
            v.iter()
                .find(|t| t.task_id == task_id && t.teammate_id == me)
                .cloned()
        }) else {
            return;
        };
        if tt.teammate_task_section_id == section_id || is_temp(&tt.id) {
            return;
        }
        let input = json!({ "input": { "id": tt.id, "teammateTaskSectionId": section_id, "workspaceId": tt.workspace_id, "requestId": self.request_id() } });
        let sid = section_id.clone();
        // The server appends it to the target section.
        let end = super::subscriptions::end_of(
            self.es
                .teammate_tasks
                .with_all(|v| {
                    v.iter()
                        .filter(|t| t.teammate_task_section_id == section_id)
                        .map(|t| t.position)
                        .collect::<Vec<_>>()
                })
                .into_iter(),
        );
        self.es.teammate_tasks.optimistic_update(
            &tt.id,
            move |t| {
                t.teammate_task_section_id = sid;
                t.position = Some(end + 1.0);
            },
            async move {
                gql::<Value>(q::UPDATE_TEAMMATE_TASK, input)
                    .await
                    .map(|_| ())
            },
            "Couldn't move the task",
        );
    }

    /// Move a task to another section of a project (`setProjectTaskByTaskId`).
    pub fn move_project_task(&self, project_id: &str, task_id: &str, section_id: String) {
        let Some(pt) = self.es.project_tasks.with_all(|v| {
            v.iter()
                .find(|t| t.task_id == task_id && t.project_id == project_id)
                .cloned()
        }) else {
            return;
        };
        if pt.project_task_section_id == section_id || is_temp(&pt.id) {
            return;
        }
        let input = json!({ "input": { "id": pt.id, "projectTaskSectionId": section_id, "workspaceId": self.workspace_id(), "requestId": self.request_id() } });
        let sid = section_id.clone();
        let end = super::subscriptions::end_of(
            self.es
                .project_tasks
                .with_all(|v| {
                    v.iter()
                        .filter(|t| t.project_task_section_id == section_id)
                        .map(|t| t.position)
                        .collect::<Vec<_>>()
                })
                .into_iter(),
        );
        self.es.project_tasks.optimistic_update(
            &pt.id,
            move |t| {
                t.project_task_section_id = sid;
                t.position = Some(end + 1.0);
            },
            async move {
                gql::<Value>(q::UPDATE_PROJECT_TASK, input)
                    .await
                    .map(|_| ())
            },
            "Couldn't move the task",
        );
    }

    /// Drag and drop / Alt+Arrow in My Tasks: put the task's row into
    /// `section_id` right after the row of task `after` (or before `before`,
    /// or at the end) — locally first, then `moveTeammateTask`; the server's
    /// positions (including any renumbered rows) replace the local guess.
    pub fn place_teammate_task(
        &self,
        task_id: &str,
        section_id: &str,
        after: Option<String>,
        before: Option<String>,
    ) {
        let me = self.me_id();
        let es = self.es;
        let rows = es.teammate_tasks.with_all(|v| {
            v.iter()
                .filter(|t| t.teammate_id == me)
                .cloned()
                .collect::<Vec<_>>()
        });
        let Some(row) = rows.iter().find(|t| t.task_id == task_id).cloned() else {
            return;
        };
        if is_temp(&row.id) {
            return;
        }
        let mut list: Vec<&TeammateTask> = rows
            .iter()
            .filter(|t| t.teammate_task_section_id == section_id && t.id != row.id)
            .collect();
        list.sort_by(|a, b| {
            OrderKey::new(a.position, &a.created_at)
                .order(&OrderKey::new(b.position, &b.created_at))
        });
        let index_of = |task: &Option<String>| {
            task.as_ref()
                .and_then(|t| list.iter().position(|r| &r.task_id == t))
        };
        let (after_i, before_i) = (index_of(&after), index_of(&before));
        let index = after_i.map(|i| i + 1).or(before_i).unwrap_or(list.len());
        let positions: Vec<Option<f64>> = list.iter().map(|r| r.position).collect();
        let position = local_position(&positions, index);
        let after_id = after_i.map(|i| list[i].id.clone());
        let before_id = if after_id.is_none() {
            before_i.map(|i| list[i].id.clone())
        } else {
            None
        };
        let sid = section_id.to_owned();
        es.teammate_tasks.update(&row.id, |t| {
            t.teammate_task_section_id = sid;
            t.position = Some(position);
        });
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct D {
            move_teammate_task: Vec<TeammateTaskRes>,
        }
        run::<D>(
            self.toasts,
            "Couldn't move the task",
            q::MOVE_TEAMMATE_TASK,
            json!({ "input": {
                "id": row.id, "teammateTaskSectionId": section_id, "afterId": after_id, "beforeId": before_id,
                "workspaceId": row.workspace_id, "requestId": self.request_id(),
            } }),
            move |d| normalize_teammate_tasks(&es, d.move_teammate_task),
            move || es.teammate_tasks.upsert(row),
        );
    }

    /// Like [`Self::place_teammate_task`] for a project's rows (`moveProjectTask`).
    pub fn place_project_task(
        &self,
        project_id: &str,
        task_id: &str,
        section_id: &str,
        after: Option<String>,
        before: Option<String>,
    ) {
        let es = self.es;
        let rows = es.project_tasks.with_all(|v| {
            v.iter()
                .filter(|t| t.project_id == project_id)
                .cloned()
                .collect::<Vec<_>>()
        });
        let Some(row) = rows.iter().find(|t| t.task_id == task_id).cloned() else {
            return;
        };
        if is_temp(&row.id) {
            return;
        }
        let mut list: Vec<&ProjectTask> = rows
            .iter()
            .filter(|t| t.project_task_section_id == section_id && t.id != row.id)
            .collect();
        list.sort_by(|a, b| {
            OrderKey::new(a.position, &a.created_at)
                .order(&OrderKey::new(b.position, &b.created_at))
        });
        let index_of = |task: &Option<String>| {
            task.as_ref()
                .and_then(|t| list.iter().position(|r| &r.task_id == t))
        };
        let (after_i, before_i) = (index_of(&after), index_of(&before));
        let index = after_i.map(|i| i + 1).or(before_i).unwrap_or(list.len());
        let positions: Vec<Option<f64>> = list.iter().map(|r| r.position).collect();
        let position = local_position(&positions, index);
        let after_id = after_i.map(|i| list[i].id.clone());
        let before_id = if after_id.is_none() {
            before_i.map(|i| list[i].id.clone())
        } else {
            None
        };
        let sid = section_id.to_owned();
        es.project_tasks.update(&row.id, |t| {
            t.project_task_section_id = sid;
            t.position = Some(position);
        });
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct D {
            move_project_task: Vec<ProjectTaskRes>,
        }
        run::<D>(
            self.toasts,
            "Couldn't move the task",
            q::MOVE_PROJECT_TASK,
            json!({ "input": {
                "id": row.id, "projectTaskSectionId": section_id, "afterId": after_id, "beforeId": before_id,
                "workspaceId": self.workspace_id(), "requestId": self.request_id(),
            } }),
            move |d| normalize_project_tasks(&es, d.move_project_task),
            move || es.project_tasks.upsert(row),
        );
    }

    /// `addProjectTaskByTaskId` (project cell / chip input).
    pub fn add_project(&self, task_id: &str, project_id: String) {
        let es = self.es;
        let exists = es.project_tasks.with_all(|v| {
            v.iter()
                .any(|p| p.task_id == task_id && p.project_id == project_id)
        });
        if exists {
            return;
        }
        let tmp = temp_id("pt");
        es.project_tasks.upsert(ProjectTask {
            id: tmp.clone(),
            project_id: project_id.clone(),
            task_id: task_id.to_owned(),
            created_at: dates::now_rfc3339(),
            ..Default::default()
        });
        let vars = json!({ "input": { "projectId": project_id, "taskId": task_id, "workspaceId": self.workspace_id(), "requestId": self.request_id() } });
        let tmp2 = tmp.clone();
        run::<CreateProjectTaskByTaskIdData>(
            self.toasts,
            "Couldn't add the task to the project",
            q::CREATE_PROJECT_TASK_BY_TASK_ID,
            vars,
            move |d| {
                es.project_tasks.remove(&tmp2);
                es.project_tasks
                    .upsert(d.create_project_task_by_task_id.entity());
            },
            move || es.project_tasks.remove(&tmp),
        );
    }

    pub fn remove_project_task(&self, project_task_id: &str) {
        let es = self.es;
        let Some(prev) = es.project_tasks.with(project_task_id, |p| p.cloned()) else {
            return;
        };
        es.project_tasks.remove(project_task_id);
        let vars = json!({ "input": { "id": project_task_id, "workspaceId": self.workspace_id(), "requestId": self.request_id() } });
        run::<Value>(
            self.toasts,
            "Couldn't remove the task from the project",
            q::DELETE_PROJECT_TASK,
            vars,
            |_| {},
            move || es.project_tasks.upsert(prev),
        );
    }

    pub fn add_tag(&self, task_id: &str, tag_id: String) {
        let es = self.es;
        if es
            .task_tags
            .with_all(|v| v.iter().any(|t| t.task_id == task_id && t.tag_id == tag_id))
        {
            return;
        }
        let tmp = temp_id("tt");
        es.task_tags.upsert(TaskTag {
            id: tmp.clone(),
            tag_id: tag_id.clone(),
            task_id: task_id.to_owned(),
            ..Default::default()
        });
        let vars = json!({ "input": { "taskId": task_id, "tagId": tag_id, "workspaceId": self.workspace_id(), "requestId": self.request_id() } });
        let tmp2 = tmp.clone();
        run::<CreateTaskTagData>(
            self.toasts,
            "Couldn't add the tag",
            q::CREATE_TASK_TAG,
            vars,
            move |d| {
                es.task_tags.remove(&tmp2);
                normalize_task_tags(&es, vec![d.create_task_tag]);
            },
            move || es.task_tags.remove(&tmp),
        );
    }

    pub fn remove_tag(&self, task_tag_id: &str) {
        let es = self.es;
        let Some(prev) = es.task_tags.with(task_tag_id, |p| p.cloned()) else {
            return;
        };
        es.task_tags.remove(task_tag_id);
        let vars = json!({ "input": { "id": task_tag_id, "workspaceId": self.workspace_id(), "requestId": self.request_id() } });
        run::<Value>(
            self.toasts,
            "Couldn't remove the tag",
            q::DELETE_TASK_TAG,
            vars,
            |_| {},
            move || es.task_tags.upsert(prev),
        );
    }

    /// Like / unlike as the signed-in teammate.
    pub fn toggle_like(&self, task_id: &str) {
        let es = self.es;
        let me = self.me_id();
        let mine = es.task_likes.with_all(|v| {
            v.iter()
                .find(|l| l.task_id == task_id && l.teammate_id == me)
                .cloned()
        });
        match mine {
            Some(like) => {
                es.task_likes.remove(&like.id);
                if is_temp(&like.id) {
                    return;
                }
                let vars = json!({ "input": { "id": like.id, "workspaceId": self.workspace_id(), "requestId": self.request_id() } });
                run::<Value>(
                    self.toasts,
                    "Couldn't unlike the task",
                    q::DELETE_TASK_LIKE,
                    vars,
                    |_| {},
                    move || es.task_likes.upsert(like),
                );
            }
            None => {
                let tmp = temp_id("like");
                es.task_likes.upsert(TaskLike {
                    id: tmp.clone(),
                    teammate_id: me.clone(),
                    workspace_id: self.workspace_id(),
                    task_id: task_id.to_owned(),
                    ..Default::default()
                });
                let vars = json!({ "input": { "taskId": task_id, "teammateId": me, "workspaceId": self.workspace_id(), "requestId": self.request_id() } });
                let tmp2 = tmp.clone();
                run::<CreateTaskLikeData>(
                    self.toasts,
                    "Couldn't like the task",
                    q::CREATE_TASK_LIKE,
                    vars,
                    move |d| {
                        es.task_likes.remove(&tmp2);
                        es.task_likes.upsert(d.create_task_like);
                    },
                    move || es.task_likes.remove(&tmp),
                );
            }
        }
    }

    /// Load full rows of subtasks.
    pub fn load_subtasks(&self, ids: Vec<String>, done: impl FnOnce() + 'static) {
        let es = self.es;
        let ids: Vec<String> = ids.into_iter().filter(|i| !is_temp(i)).collect();
        if ids.is_empty() {
            done();
            return;
        }
        spawn_local(async move {
            match gql::<SubTasksData>(q::SUB_TASKS, json!({ "where": { "idIn": ids } })).await {
                Ok(d) => normalize_tasks(&es, d.tasks.into_nodes()),
                Err(e) => {
                    let _ = handle_error(e);
                }
            }
            done();
        });
    }
}

impl Default for TaskCommands {
    fn default() -> Self {
        Self::new()
    }
}

/// Where a new task goes.
#[derive(Clone, Debug)]
pub enum AddTaskScope {
    MyTasks {
        section_id: String,
    },
    Project {
        project_id: String,
        section_id: String,
    },
}

/// Small store helpers used by the task features.
pub trait StoreExt<T> {
    fn with_all<R>(&self, f: impl FnOnce(&[T]) -> R) -> R;
}

impl<T: crate::state::HasId + Clone + Send + Sync + 'static> StoreExt<T>
    for crate::state::EntityStore<T>
{
    /// Untracked snapshot of all rows (for commands).
    fn with_all<R>(&self, f: impl FnOnce(&[T]) -> R) -> R {
        let all = untrack(|| self.all());
        f(&all)
    }
}

pub trait TaskStoreExt {
    fn get_untracked_task(&self, id: &str) -> Option<Task>;
}

impl TaskStoreExt for crate::state::EntityStore<Task> {
    fn get_untracked_task(&self, id: &str) -> Option<Task> {
        untrack(|| self.get(id))
    }
}
