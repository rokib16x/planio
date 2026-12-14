//! Task detail data: query results, normalization into the shared stores
//! (`state::entities`), and the commands behind every interaction. Most mutations
//! are optimistic; a failure restores the previous state and shows an error toast.

use std::future::Future;

use leptos::{prelude::*, task::spawn_local};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

use super::graphql as gq;
use crate::{
    api::{Connection, gql, handle_error},
    components::ui::Toasts,
    features::{file_viewer::register_file_type, task::commands::local_position},
    realtime::request_id_value,
    state::{
        entities::{
            Color, DeletedTask, EntityState, OrderKey, ProjectTask, ProjectTaskSection, Tag, Task,
            TaskCollaborator, TaskFeed, TaskFeedLike, TaskFile, TaskLike, TaskPriority, TaskTag,
            Teammate, TeammateTask,
        },
        global::{GlobalState, Project},
    },
};

// ------------------------------------------------------------------ response shapes

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ColorResp {
    pub id: String,
    pub name: String,
    pub color: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TagResp {
    pub id: String,
    pub name: String,
    pub color: Option<ColorResp>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TaskTagResp {
    #[serde(flatten)]
    pub task_tag: TaskTag,
    pub tag: Option<TagResp>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FileTypeResp {
    pub id: String,
    pub type_code: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TaskFileResp {
    #[serde(flatten)]
    pub file: TaskFile,
    pub file_type: Option<FileTypeResp>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TaskCollaboratorResp {
    #[serde(flatten)]
    pub collaborator: TaskCollaborator,
    pub teammate: Option<Teammate>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ProjectTaskResp {
    #[serde(flatten)]
    pub project_task: ProjectTask,
    pub project: Option<Project>,
    pub task: Option<Box<TaskResp>>,
}

/// `TaskFragment`
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TaskResp {
    #[serde(flatten)]
    pub task: Task,
    pub task_feeds: Vec<TaskFeed>,
    pub task_likes: Vec<TaskLike>,
    pub task_feed_likes: Vec<TaskFeedLike>,
    pub task_files: Vec<TaskFileResp>,
    pub task_tags: Vec<TaskTagResp>,
    pub task_collaborators: Vec<TaskCollaboratorResp>,
    pub sub_tasks: Vec<Task>,
    pub parent_task: Option<Task>,
    pub project_tasks: Vec<ProjectTaskResp>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TeammateTaskResp {
    #[serde(flatten)]
    pub teammate_task: TeammateTask,
    pub task: Option<TaskResp>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DeletedTaskResp {
    #[serde(flatten)]
    pub deleted_task: DeletedTask,
    pub task: Option<TaskResp>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct IdOnly {
    pub id: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DeleteTaskPayload {
    pub teammate_task: Option<IdOnly>,
    pub project_tasks: Vec<IdOnly>,
    pub deleted_task: Option<DeletedTaskResp>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct UndeleteTaskPayload {
    pub teammate_task: Option<TeammateTaskResp>,
    pub project_tasks: Vec<ProjectTaskResp>,
    pub deleted_task: Option<IdOnly>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DeletedFeedPayload {
    pub task_feed: TaskFeed,
    pub task_feed_likes: Vec<TaskFeedLike>,
    pub task_files: Vec<TaskFileResp>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PriorityResp {
    pub id: String,
    pub name: String,
    pub priority_type: String,
    pub color: Option<ColorResp>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SectionResp {
    pub id: String,
    pub name: String,
    pub project_id: String,
    pub created_at: String,
    pub updated_at: String,
    pub position: Option<f64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TaskQueryData {
    pub task: Option<TaskResp>,
}

// ------------------------------------------------------------------ normalization

/// Load a task (the `Task` query).
pub async fn fetch_task(id: String) -> Result<Option<TaskResp>, String> {
    if id.is_empty() {
        return Ok(None);
    }
    gql::<TaskQueryData>(gq::TASK, json!({ "where": { "id": id } }))
        .await
        .map(|d| d.task)
        .map_err(|e| handle_error(e).to_string())
}

fn put_color(e: &EntityState, c: &ColorResp) {
    if c.id.is_empty() {
        return;
    }
    e.colors.upsert(Color {
        id: c.id.clone(),
        name: c.name.clone(),
        color: c.color.clone(),
        ..Default::default()
    });
}

pub fn put_tag(e: &EntityState, t: &TagResp, workspace_id: &str) {
    if let Some(c) = &t.color {
        put_color(e, c);
    }
    let prev_ws = e
        .tags
        .with(&t.id, |x| x.map(|x| x.workspace_id.clone()))
        .unwrap_or_default();
    e.tags.upsert(Tag {
        id: t.id.clone(),
        name: t.name.clone(),
        color_id: t.color.as_ref().map(|c| c.id.clone()).unwrap_or_default(),
        workspace_id: if prev_ws.is_empty() {
            workspace_id.to_owned()
        } else {
            prev_ws
        },
        created_at: t.created_at.clone(),
        updated_at: t.updated_at.clone(),
    });
}

pub fn put_task_tag(e: &EntityState, t: &TaskTagResp, workspace_id: &str) {
    if let Some(tag) = &t.tag {
        put_tag(e, tag, workspace_id);
    }
    e.task_tags.upsert(t.task_tag.clone());
}

pub fn put_file(e: &EntityState, f: &TaskFileResp) {
    if let Some(ft) = &f.file_type {
        register_file_type(&ft.id, &ft.type_code);
    }
    e.task_files.upsert(f.file.clone());
}

pub fn put_collaborator(e: &EntityState, c: &TaskCollaboratorResp) {
    if let Some(t) = &c.teammate {
        e.teammates.upsert(t.clone());
    }
    e.task_collaborators.upsert(c.collaborator.clone());
}

pub fn put_project_task(e: &EntityState, g: &GlobalState, pt: &ProjectTaskResp) {
    if let Some(p) = &pt.project
        && !g.projects.contains(&p.id)
    {
        g.projects.upsert(p.clone());
    }
    if let Some(t) = &pt.task {
        put_task(e, g, t, false);
    }
    e.project_tasks.upsert(pt.project_task.clone());
}

/// Upsert only the task row, keeping `isNew` from the store when asked.
fn put_task_row(e: &EntityState, t: &Task) {
    e.tasks.upsert(t.clone());
}

/// Normalize a `TaskFragment` into the stores. `replace` drops this task's children
/// that the response no longer has (a full reload of the open task).
pub fn put_task(e: &EntityState, g: &GlobalState, t: &TaskResp, replace: bool) {
    let id = t.task.id.clone();
    let ws = g.workspace_id().unwrap_or_default();
    put_task_row(e, &t.task);
    for s in &t.sub_tasks {
        // Keep the local `isNew` so a just-added subtask keeps its focus.
        let mut s = s.clone();
        if let Some(local_new) = e.tasks.with(&s.id, |x| x.map(|x| x.is_new)) {
            s.is_new = s.is_new && local_new;
        }
        put_task_row(e, &s);
    }
    if let Some(p) = &t.parent_task
        && !p.id.is_empty()
    {
        if e.tasks.contains(&p.id) {
            let name = p.name.clone();
            e.tasks.update(&p.id, |x| x.name = name);
        } else {
            put_task_row(e, p);
        }
    }
    if replace {
        prune(
            e.task_feeds,
            &id,
            |x: &TaskFeed| &x.task_id,
            t.task_feeds.iter().map(|x| x.id.as_str()),
        );
        prune(
            e.task_likes,
            &id,
            |x: &TaskLike| &x.task_id,
            t.task_likes.iter().map(|x| x.id.as_str()),
        );
        prune(
            e.task_feed_likes,
            &id,
            |x: &TaskFeedLike| &x.task_id,
            t.task_feed_likes.iter().map(|x| x.id.as_str()),
        );
        prune(
            e.task_files,
            &id,
            |x: &TaskFile| &x.task_id,
            t.task_files.iter().map(|x| x.file.id.as_str()),
        );
        prune(
            e.task_tags,
            &id,
            |x: &TaskTag| &x.task_id,
            t.task_tags.iter().map(|x| x.task_tag.id.as_str()),
        );
        prune(
            e.task_collaborators,
            &id,
            |x: &TaskCollaborator| &x.task_id,
            t.task_collaborators
                .iter()
                .map(|x| x.collaborator.id.as_str()),
        );
        prune(
            e.project_tasks,
            &id,
            |x: &ProjectTask| &x.task_id,
            t.project_tasks.iter().map(|x| x.project_task.id.as_str()),
        );
    }
    e.task_feeds.upsert_many(t.task_feeds.iter().cloned());
    e.task_likes.upsert_many(t.task_likes.iter().cloned());
    e.task_feed_likes
        .upsert_many(t.task_feed_likes.iter().cloned());
    for f in &t.task_files {
        put_file(e, f);
    }
    for tt in &t.task_tags {
        put_task_tag(e, tt, &ws);
    }
    for c in &t.task_collaborators {
        put_collaborator(e, c);
    }
    for pt in &t.project_tasks {
        put_project_task(e, g, pt);
    }
}

/// Remove entities of `task_id` whose ids are not in `keep`.
fn prune<'a, T: crate::state::HasId + Clone + Send + Sync + 'static>(
    store: crate::state::EntityStore<T>,
    task_id: &str,
    task_of: impl Fn(&T) -> &String,
    keep: impl Iterator<Item = &'a str>,
) {
    let keep: std::collections::HashSet<&str> = keep.collect();
    let stale: Vec<String> = store
        .all()
        .into_iter()
        .filter(|x| task_of(x) == task_id && !keep.contains(x.id()))
        .map(|x| x.id().to_owned())
        .collect();
    for id in stale {
        store.remove(&id);
    }
}

pub fn put_teammate_task(e: &EntityState, g: &GlobalState, tt: &TeammateTaskResp) {
    if let Some(t) = &tt.task {
        put_task(e, g, t, false);
    }
    e.teammate_tasks.upsert(tt.teammate_task.clone());
}

// ------------------------------------------------------------------ commands

fn temp_id() -> String {
    #[cfg(all(feature = "hydrate", target_arch = "wasm32"))]
    {
        format!(
            "tmp-{:x}{:x}",
            (js_sys::Math::random() * 1e12) as u64,
            js_sys::Date::now() as u64
        )
    }
    #[cfg(not(all(feature = "hydrate", target_arch = "wasm32")))]
    {
        use std::sync::atomic::{AtomicU64, Ordering};
        static N: AtomicU64 = AtomicU64::new(1);
        format!("tmp-{}", N.fetch_add(1, Ordering::Relaxed))
    }
}

pub fn is_temp(id: &str) -> bool {
    id.starts_with("tmp-")
}

/// The task detail's commands. `Copy`; provided by the task detail root.
///
/// Everything an Undo callback touches (`e`, `g`, `toasts`, `rid`) lives as long
/// as the app shell, so Undo still works after the drawer has closed.
#[derive(Clone, Copy)]
pub struct Cmd {
    pub e: EntityState,
    pub g: GlobalState,
    pub toasts: Toasts,
    rid: StoredValue<String>,
    /// Priorities, loaded once.
    pub priorities: RwSignal<Vec<PriorityResp>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PrioritiesData {
    task_priorities: Connection<PriorityResp>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TagsData {
    tags: Connection<TagResp>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SectionsData {
    project_task_sections: Connection<SectionResp>,
}

impl Default for Cmd {
    fn default() -> Self {
        Self::new()
    }
}

impl Cmd {
    pub fn new() -> Self {
        Self {
            e: expect_context::<EntityState>(),
            g: expect_context::<GlobalState>(),
            toasts: crate::components::ui::use_toasts(),
            rid: request_id_value(),
            priorities: RwSignal::new(Vec::new()),
        }
    }

    pub fn rid(&self) -> String {
        self.rid.get_value()
    }

    pub fn workspace_id(&self) -> String {
        self.g.workspace_id().unwrap_or_default()
    }

    pub fn me_id(&self) -> String {
        untrack(|| self.g.me_id()).unwrap_or_default()
    }

    /// Show a success toast with an Undo button for 10 seconds (the app's toaster).
    pub fn undo_toast(&self, text: impl Into<String>, undo: impl Fn() + Send + Sync + 'static) {
        self.toasts.undo(text, undo);
    }

    /// Run a mutation; on error call `rollback` and toast `title`.
    fn mutate<T: DeserializeOwned + 'static>(
        &self,
        doc: &'static str,
        input: Value,
        title: &'static str,
        rollback: impl FnOnce() + 'static,
        on_ok: impl FnOnce(T) + 'static,
    ) {
        let toasts = self.toasts;
        spawn_local(async move {
            // The callbacks run outside any view; reading stores there must not subscribe.
            match gql::<T>(doc, json!({ "input": input })).await {
                Ok(v) => untrack(|| on_ok(v)),
                Err(err) => {
                    untrack(rollback);
                    let err = handle_error(err);
                    toasts.error(title, err.to_string());
                }
            }
        });
    }

    fn spawn<F: Future<Output = ()> + 'static>(&self, f: F) {
        #[cfg(feature = "hydrate")]
        spawn_local(f);
        #[cfg(not(feature = "hydrate"))]
        drop(f);
    }

    // ---- task fields

    /// Patch the task locally, then `updateTask`.
    pub fn update_task(&self, task_id: &str, apply: impl FnOnce(&mut Task), fields: Value) {
        if is_temp(task_id) {
            return;
        }
        let e = self.e;
        let prev = e.tasks.get(task_id);
        e.tasks.update(task_id, apply);
        let mut input =
            json!({ "id": task_id, "workspaceId": self.workspace_id(), "requestId": self.rid() });
        if let (Some(obj), Value::Object(f)) = (input.as_object_mut(), fields) {
            obj.extend(f);
        }
        let id = task_id.to_owned();
        self.mutate::<Value>(
            gq::UPDATE_TASK,
            input,
            "Couldn't update the task",
            move || {
                if let Some(p) = prev {
                    e.tasks.upsert(p);
                } else {
                    e.tasks.remove(&id);
                }
            },
            |_| {},
        );
    }

    /// Rename a task.
    pub fn set_name(&self, task_id: &str, name: String) {
        let Some(prev) = self.e.tasks.get(task_id) else {
            return;
        };
        if prev.is_new && prev.name.is_empty() && name.is_empty() {
            return;
        }
        if !prev.is_new && prev.name == name {
            return;
        }
        let clear_new = prev.is_new && !name.is_empty();
        let mut fields = json!({ "name": name });
        if clear_new {
            fields["isNew"] = json!(false);
        }
        let n = name.clone();
        self.update_task(
            task_id,
            move |t| {
                t.name = n;
                if clear_new {
                    t.is_new = false;
                }
            },
            fields,
        );
    }

    pub fn set_completed(&self, task_id: &str, completed: bool) {
        self.update_task(
            task_id,
            move |t| {
                t.completed = completed;
                t.completed_at = if completed {
                    super::time::now().to_rfc3339()
                } else {
                    String::new()
                };
            },
            json!({ "completed": completed }),
        );
    }

    pub fn set_description(&self, task_id: &str, description: Value) {
        let same = self
            .e
            .tasks
            .with(task_id, |t| t.is_some_and(|t| t.description == description));
        if same {
            return;
        }
        let d = description.clone();
        self.update_task(
            task_id,
            move |t| t.description = d,
            json!({ "description": description }),
        );
    }

    /// Due date (end of the local day) or clear it.
    pub fn set_due_date(&self, task_id: &str, date: Option<chrono::NaiveDate>) {
        match date {
            Some(d) => {
                let iso = super::time::due_date_iso(d);
                let v = iso.clone();
                // Keep a chosen time on the new day.
                let time = self
                    .e
                    .tasks
                    .with(task_id, |t| t.map(|t| t.due_time.clone()))
                    .and_then(|s| crate::state::entities::parse_time(&s).map(super::time::to_local))
                    .map(|l| l.time());
                match time {
                    Some(tm) => {
                        let due_time = super::time::local_to_iso(d.and_time(tm));
                        let dt = due_time.clone();
                        self.update_task(
                            task_id,
                            move |t| {
                                t.due_date = v;
                                t.due_time = dt;
                            },
                            json!({ "dueDate": iso, "dueTime": due_time }),
                        );
                    }
                    None => self.update_task(
                        task_id,
                        move |t| t.due_date = v,
                        json!({ "dueDate": iso }),
                    ),
                }
            }
            None => self.update_task(
                task_id,
                |t| {
                    t.due_date = String::new();
                    t.due_time = String::new();
                },
                json!({ "clearDueDate": true, "clearDueTime": true }),
            ),
        }
    }

    /// Due time on the due date (today when there is none) or clear it.
    pub fn set_due_time(&self, task_id: &str, time: Option<chrono::NaiveTime>) {
        match time {
            Some(tm) => {
                let day = self
                    .e
                    .tasks
                    .with(task_id, |t| t.map(|t| t.due_date.clone()))
                    .and_then(|s| super::time::local_date(&s))
                    .unwrap_or_else(super::time::today);
                let due_date = super::time::due_date_iso(day);
                let due_time = super::time::local_to_iso(day.and_time(tm));
                let (a, b) = (due_date.clone(), due_time.clone());
                self.update_task(
                    task_id,
                    move |t| {
                        t.due_date = a;
                        t.due_time = b;
                    },
                    json!({ "dueDate": due_date, "dueTime": due_time }),
                );
            }
            None => self.update_task(
                task_id,
                |t| t.due_time = String::new(),
                json!({ "clearDueTime": true }),
            ),
        }
    }

    pub fn set_priority(&self, task_id: &str, priority_id: Option<String>) {
        match priority_id {
            Some(p) => {
                let v = p.clone();
                self.update_task(
                    task_id,
                    move |t| t.task_priority_id = v,
                    json!({ "taskPriorityId": p }),
                );
            }
            None => self.update_task(
                task_id,
                |t| t.task_priority_id = String::new(),
                json!({ "clearTaskPriority": true }),
            ),
        }
    }

    pub fn load_priorities(&self) {
        if !self.priorities.with_untracked(Vec::is_empty) {
            return;
        }
        let this = *self;
        self.spawn(async move {
            if let Ok(d) = gql::<PrioritiesData>(gq::TASK_PRIORITIES, json!({})).await {
                let list = d.task_priorities.into_nodes();
                for p in &list {
                    if let Some(c) = &p.color {
                        put_color(&this.e, c);
                    }
                    this.e.task_priorities.upsert(TaskPriority {
                        id: p.id.clone(),
                        name: p.name.clone(),
                        color_id: p.color.as_ref().map(|c| c.id.clone()).unwrap_or_default(),
                        ..Default::default()
                    });
                }
                this.priorities.set(list);
            }
        });
    }

    // ---- assignee

    pub fn assign(&self, task_id: &str, teammate_id: &str) {
        let e = self.e;
        let g = self.g;
        let Some(prev) = e.tasks.get(task_id) else {
            return;
        };
        if prev.assignee_id == teammate_id {
            return;
        }
        let tm = teammate_id.to_owned();
        e.tasks.update(task_id, |t| t.assignee_id = tm);
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct D {
            assign_task: AssignPayload,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct AssignPayload {
            teammate_task: Option<TeammateTaskResp>,
        }
        self.mutate::<D>(
            gq::ASSIGN_TASK,
            json!({ "id": task_id, "assigneeId": teammate_id, "workspaceId": self.workspace_id(), "requestId": self.rid() }),
            "Couldn't assign the task",
            move || e.tasks.upsert(prev),
            move |d| {
                if let Some(tt) = d.assign_task.teammate_task {
                    put_teammate_task(&e, &g, &tt);
                }
            },
        );
    }

    pub fn unassign(&self, task_id: &str) {
        let e = self.e;
        let Some(prev) = e.tasks.get(task_id) else {
            return;
        };
        if prev.assignee_id.is_empty() {
            return;
        }
        e.tasks.update(task_id, |t| t.assignee_id = String::new());
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct D {
            unassign_task: Unassigned,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Unassigned {
            #[serde(default)]
            teammate_task_id: String,
        }
        self.mutate::<D>(
            gq::UNASSIGN_TASK,
            json!({ "id": task_id, "workspaceId": self.workspace_id(), "requestId": self.rid() }),
            "Couldn't unassign the task",
            move || e.tasks.upsert(prev),
            move |d| {
                if !d.unassign_task.teammate_task_id.is_empty() {
                    e.teammate_tasks.remove(&d.unassign_task.teammate_task_id);
                }
            },
        );
    }

    // ---- subtasks / delete

    /// Create an empty subtask (focused for naming).
    pub fn add_subtask(&self, parent_id: &str) {
        let e = self.e;
        let g = self.g;
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct D {
            create_task: TaskResp,
        }
        self.mutate::<D>(
            gq::CREATE_TASK,
            json!({
                "createdBy": self.me_id(),
                "taskParentId": parent_id,
                "isNew": true,
                "workspaceId": self.workspace_id(),
                "requestId": self.rid(),
            }),
            "Couldn't add a subtask",
            || {},
            move |d| {
                let mut t = d.create_task;
                t.task.is_new = true;
                put_task(&e, &g, &t, false);
            },
        );
    }

    /// Subtask ids of `parent_id` in their manual order, without trashed ones. Tracked.
    pub fn subtask_ids(&self, parent_id: &str) -> Vec<String> {
        let deleted: Vec<String> = self
            .e
            .deleted_tasks
            .all()
            .into_iter()
            .map(|d| d.task_id)
            .collect();
        let mut subs: Vec<Task> = self
            .e
            .tasks
            .all()
            .into_iter()
            .filter(|t| t.task_parent_id == parent_id && !deleted.contains(&t.id))
            .collect();
        subs.sort_by(|a, b| {
            OrderKey::new(a.position, &a.created_at)
                .order(&OrderKey::new(b.position, &b.created_at))
        });
        subs.into_iter().map(|t| t.id).collect()
    }

    /// Put subtask `id` at `index` of its parent's subtasks (drag and drop,
    /// Alt+Arrow): locally first, then `moveSubtask`; the server's positions
    /// (including any renumbered siblings) replace the local guess.
    pub fn move_subtask(&self, parent_id: &str, id: &str, index: usize) {
        let e = self.e;
        if is_temp(id) {
            return;
        }
        let ids = untrack(|| self.subtask_ids(parent_id));
        let Some(cur) = ids.iter().position(|x| x == id) else {
            return;
        };
        let others: Vec<String> = ids.iter().filter(|x| *x != id).cloned().collect();
        let index = index.min(others.len());
        if cur == index {
            return;
        }
        let positions: Vec<Option<f64>> = untrack(|| {
            others
                .iter()
                .map(|o| e.tasks.with(o, |t| t.and_then(|t| t.position)))
                .collect()
        });
        let position = local_position(&positions, index);
        let (after, before) = if index > 0 {
            (others.get(index - 1).cloned(), None)
        } else {
            (None, others.first().cloned())
        };
        let prev = untrack(|| e.tasks.with(id, |t| t.and_then(|t| t.position)));
        e.tasks.update(id, |t| t.position = Some(position));
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct D {
            move_subtask: Vec<Moved>,
        }
        #[derive(Deserialize)]
        struct Moved {
            id: String,
            position: f64,
        }
        let tid = id.to_owned();
        self.mutate::<D>(
            gq::MOVE_SUBTASK,
            json!({ "id": id, "afterId": after, "beforeId": before, "workspaceId": self.workspace_id(), "requestId": self.rid() }),
            "Couldn't move the subtask",
            move || {
                e.tasks.update(&tid, |t| t.position = prev);
            },
            move |d| {
                for m in d.move_subtask {
                    e.tasks.update(&m.id, |t| t.position = Some(m.position));
                }
            },
        );
    }

    /// `deleteTask` (+ Undo toast when `toast`).
    pub fn delete_task(&self, task_id: &str, toast: bool) {
        let e = self.e;
        let g = self.g;
        let tts: Vec<TeammateTask> = e
            .teammate_tasks
            .all()
            .into_iter()
            .filter(|t| t.task_id == task_id)
            .collect();
        let pts: Vec<ProjectTask> = e
            .project_tasks
            .all()
            .into_iter()
            .filter(|t| t.task_id == task_id)
            .collect();
        for t in &tts {
            e.teammate_tasks.remove(&t.id);
        }
        for t in &pts {
            e.project_tasks.remove(&t.id);
        }
        let name = e
            .tasks
            .with(task_id, |t| t.map(|t| t.name.clone()))
            .unwrap_or_default();
        let (tts2, pts2) = (tts.clone(), pts.clone());
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct D {
            delete_task: DeleteTaskPayload,
        }
        let this = *self;
        let id = task_id.to_owned();
        self.mutate::<D>(
            gq::DELETE_TASK,
            json!({ "taskId": task_id, "workspaceId": self.workspace_id(), "requestId": self.rid() }),
            "Couldn't delete the task",
            move || {
                e.teammate_tasks.upsert_many(tts2);
                e.project_tasks.upsert_many(pts2);
            },
            move |d| {
                if let Some(dt) = d.delete_task.deleted_task {
                    if let Some(t) = &dt.task {
                        put_task(&e, &g, t, false);
                    }
                    e.deleted_tasks.upsert(dt.deleted_task);
                }
                // Subtasks are just removed from their parent.
                if toast {
                    let label = if name.is_empty() { "The task".to_owned() } else { name };
                    let undo_id = id.clone();
                    this.undo_toast(format!("{label} was deleted"), move || this.undelete_task(&undo_id));
                }
            },
        );
    }

    /// `undeleteTask`
    pub fn undelete_task(&self, task_id: &str) {
        let e = self.e;
        let g = self.g;
        let deleted: Vec<DeletedTask> = e
            .deleted_tasks
            .all()
            .into_iter()
            .filter(|d| d.task_id == task_id)
            .collect();
        for d in &deleted {
            e.deleted_tasks.remove(&d.id);
        }
        let restore = deleted.clone();
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct D {
            undelete_task: UndeleteTaskPayload,
        }
        self.mutate::<D>(
            gq::UNDELETE_TASK,
            json!({ "taskId": task_id, "workspaceId": self.workspace_id(), "requestId": self.rid() }),
            "Couldn't restore the task",
            move || e.deleted_tasks.upsert_many(restore),
            move |d| {
                if let Some(tt) = d.undelete_task.teammate_task {
                    put_teammate_task(&e, &g, &tt);
                }
                for pt in &d.undelete_task.project_tasks {
                    put_project_task(&e, &g, pt);
                }
                if let Some(dt) = d.undelete_task.deleted_task {
                    e.deleted_tasks.remove(&dt.id);
                }
            },
        );
    }

    // ---- likes

    pub fn toggle_task_like(&self, task_id: &str) {
        let e = self.e;
        let me = self.me_id();
        let mine = e
            .task_likes
            .all()
            .into_iter()
            .find(|l| l.task_id == task_id && l.teammate_id == me);
        match mine {
            Some(like) => {
                e.task_likes.remove(&like.id);
                let restore = like.clone();
                self.mutate::<Value>(
                    gq::DELETE_TASK_LIKE,
                    json!({ "id": like.id, "workspaceId": self.workspace_id(), "requestId": self.rid() }),
                    "Couldn't unlike the task",
                    move || e.task_likes.upsert(restore),
                    |_| {},
                );
            }
            None => {
                let tmp = temp_id();
                e.task_likes.upsert(TaskLike {
                    id: tmp.clone(),
                    task_id: task_id.to_owned(),
                    teammate_id: me.clone(),
                    workspace_id: self.workspace_id(),
                    ..Default::default()
                });
                #[derive(Deserialize)]
                #[serde(rename_all = "camelCase")]
                struct D {
                    create_task_like: TaskLike,
                }
                let t2 = tmp.clone();
                self.mutate::<D>(
                    gq::CREATE_TASK_LIKE,
                    json!({ "taskId": task_id, "teammateId": me, "workspaceId": self.workspace_id(), "requestId": self.rid() }),
                    "Couldn't like the task",
                    move || e.task_likes.remove(&t2),
                    move |d| {
                        e.task_likes.remove(&tmp);
                        e.task_likes.upsert(d.create_task_like);
                    },
                );
            }
        }
    }

    pub fn toggle_feed_like(&self, feed: &TaskFeed) {
        let e = self.e;
        let me = self.me_id();
        let mine = e
            .task_feed_likes
            .all()
            .into_iter()
            .find(|l| l.task_feed_id == feed.id && l.teammate_id == me);
        match mine {
            Some(like) => {
                e.task_feed_likes.remove(&like.id);
                let restore = like.clone();
                self.mutate::<Value>(
                    gq::DELETE_TASK_FEED_LIKE,
                    json!({ "id": like.id, "workspaceId": self.workspace_id(), "requestId": self.rid() }),
                    "Couldn't unlike the comment",
                    move || e.task_feed_likes.upsert(restore),
                    |_| {},
                );
            }
            None => {
                let tmp = temp_id();
                e.task_feed_likes.upsert(TaskFeedLike {
                    id: tmp.clone(),
                    task_id: feed.task_id.clone(),
                    task_feed_id: feed.id.clone(),
                    teammate_id: me.clone(),
                    ..Default::default()
                });
                #[derive(Deserialize)]
                #[serde(rename_all = "camelCase")]
                struct D {
                    create_task_feed_like: TaskFeedLike,
                }
                let t2 = tmp.clone();
                self.mutate::<D>(
                    gq::CREATE_TASK_FEED_LIKE,
                    json!({
                        "taskId": feed.task_id, "teammateId": me, "taskFeedId": feed.id,
                        "workspaceId": self.workspace_id(), "requestId": self.rid(),
                    }),
                    "Couldn't like the comment",
                    move || e.task_feed_likes.remove(&t2),
                    move |d| {
                        e.task_feed_likes.remove(&tmp);
                        e.task_feed_likes.upsert(d.create_task_feed_like);
                    },
                );
            }
        }
    }

    // ---- collaborators

    pub fn add_collaborator(&self, task_id: &str, teammate_id: &str) {
        let e = self.e;
        if e.task_collaborators
            .all()
            .iter()
            .any(|c| c.task_id == task_id && c.teammate_id == teammate_id)
        {
            return;
        }
        let tmp = temp_id();
        e.task_collaborators.upsert(TaskCollaborator {
            id: tmp.clone(),
            task_id: task_id.to_owned(),
            teammate_id: teammate_id.to_owned(),
            ..Default::default()
        });
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct D {
            create_task_collaborator: TaskCollaboratorResp,
        }
        let t2 = tmp.clone();
        self.mutate::<D>(
            gq::CREATE_TASK_COLLABORATOR,
            json!({ "taskId": task_id, "teammateId": teammate_id, "workspaceId": self.workspace_id(), "requestId": self.rid() }),
            "Couldn't add the collaborator",
            move || e.task_collaborators.remove(&t2),
            move |d| {
                e.task_collaborators.remove(&tmp);
                put_collaborator(&e, &d.create_task_collaborator);
            },
        );
    }

    pub fn remove_collaborator(&self, task_id: &str, teammate_id: &str) {
        let e = self.e;
        let Some(c) = e
            .task_collaborators
            .all()
            .into_iter()
            .find(|c| c.task_id == task_id && c.teammate_id == teammate_id)
        else {
            return;
        };
        e.task_collaborators.remove(&c.id);
        if is_temp(&c.id) {
            return;
        }
        let restore = c.clone();
        self.mutate::<Value>(
            gq::DELETE_TASK_COLLABORATOR,
            json!({ "id": c.id, "workspaceId": self.workspace_id(), "requestId": self.rid() }),
            "Couldn't remove the collaborator",
            move || e.task_collaborators.upsert(restore),
            |_| {},
        );
    }

    // ---- tags

    pub async fn search_tags(&self, query: String) -> Vec<Tag> {
        let ws = self.workspace_id();
        let res = gql::<TagsData>(
            gq::TAGS,
            json!({ "first": 10, "where": { "nameContainsFold": query, "workspaceID": ws } }),
        )
        .await;
        let list = res.map(|d| d.tags.into_nodes()).unwrap_or_default();
        for t in &list {
            put_tag(&self.e, t, &ws);
        }
        list.iter().filter_map(|t| self.e.tags.get(&t.id)).collect()
    }

    pub fn add_tag(&self, task_id: &str, tag_id: &str) {
        let e = self.e;
        if e.task_tags
            .all()
            .iter()
            .any(|t| t.task_id == task_id && t.tag_id == tag_id)
        {
            return;
        }
        let tmp = temp_id();
        e.task_tags.upsert(TaskTag {
            id: tmp.clone(),
            task_id: task_id.to_owned(),
            tag_id: tag_id.to_owned(),
            ..Default::default()
        });
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct D {
            create_task_tag: TaskTagResp,
        }
        let ws = self.workspace_id();
        let t2 = tmp.clone();
        self.mutate::<D>(
            gq::CREATE_TASK_TAG,
            json!({ "taskId": task_id, "tagId": tag_id, "workspaceId": ws, "requestId": self.rid() }),
            "Couldn't add the tag",
            move || e.task_tags.remove(&t2),
            move |d| {
                e.task_tags.remove(&tmp);
                put_task_tag(&e, &d.create_task_tag, &ws);
            },
        );
    }

    /// Create a tag named `name`, then add it to the task.
    pub fn create_tag_and_add(&self, task_id: &str, name: String) {
        let name = name.trim().to_owned();
        if name.is_empty() {
            return;
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct D {
            create_tag: TagResp,
        }
        let this = *self;
        let ws = self.workspace_id();
        let tid = task_id.to_owned();
        self.mutate::<D>(
            gq::CREATE_TAG,
            json!({ "name": name, "workspaceId": ws, "requestId": self.rid() }),
            "Couldn't create the tag",
            || {},
            move |d| {
                put_tag(&this.e, &d.create_tag, &ws);
                this.add_tag(&tid, &d.create_tag.id);
            },
        );
    }

    pub fn remove_task_tag(&self, task_tag_id: &str) {
        let e = self.e;
        let Some(tt) = e.task_tags.get(task_tag_id) else {
            return;
        };
        e.task_tags.remove(task_tag_id);
        if is_temp(task_tag_id) {
            return;
        }
        self.mutate::<Value>(
            gq::DELETE_TASK_TAG,
            json!({ "id": task_tag_id, "workspaceId": self.workspace_id(), "requestId": self.rid() }),
            "Couldn't remove the tag",
            move || e.task_tags.upsert(tt),
            |_| {},
        );
    }

    // ---- projects

    pub fn load_sections(&self, project_id: &str) {
        let e = self.e;
        let pid = project_id.to_owned();
        if e.project_task_sections
            .all()
            .iter()
            .any(|s| s.project_id == pid)
        {
            return;
        }
        self.spawn(async move {
            if let Ok(d) = gql::<SectionsData>(
                gq::PROJECT_TASK_SECTIONS,
                json!({ "where": { "projectID": pid } }),
            )
            .await
            {
                for s in d.project_task_sections.into_nodes() {
                    e.project_task_sections.upsert(ProjectTaskSection {
                        id: s.id,
                        project_id: s.project_id,
                        name: s.name,
                        created_at: s.created_at,
                        updated_at: s.updated_at,
                        position: s.position,
                    });
                }
            }
        });
    }

    /// Add the task to a project (`createProjectTaskByTaskId`).
    pub fn add_to_project(&self, task_id: &str, project_id: &str) {
        let e = self.e;
        let g = self.g;
        if e.project_tasks
            .all()
            .iter()
            .any(|p| p.task_id == task_id && p.project_id == project_id)
        {
            return;
        }
        let tmp = temp_id();
        e.project_tasks.upsert(ProjectTask {
            id: tmp.clone(),
            task_id: task_id.to_owned(),
            project_id: project_id.to_owned(),
            ..Default::default()
        });
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct D {
            create_project_task_by_task_id: ProjectTaskResp,
        }
        let t2 = tmp.clone();
        self.load_sections(project_id);
        self.mutate::<D>(
            gq::CREATE_PROJECT_TASK_BY_TASK_ID,
            json!({ "projectId": project_id, "taskId": task_id, "workspaceId": self.workspace_id(), "requestId": self.rid() }),
            "Couldn't add the task to the project",
            move || e.project_tasks.remove(&t2),
            move |d| {
                e.project_tasks.remove(&tmp);
                put_project_task(&e, &g, &d.create_project_task_by_task_id);
            },
        );
    }

    pub fn set_project_section(&self, project_task_id: &str, section_id: &str) {
        let e = self.e;
        let Some(prev) = e.project_tasks.get(project_task_id) else {
            return;
        };
        let s = section_id.to_owned();
        e.project_tasks
            .update(project_task_id, |p| p.project_task_section_id = s);
        self.mutate::<Value>(
            gq::UPDATE_PROJECT_TASK,
            json!({
                "id": project_task_id, "projectTaskSectionId": section_id,
                "workspaceId": self.workspace_id(), "requestId": self.rid(),
            }),
            "Couldn't move the task",
            move || e.project_tasks.upsert(prev),
            |_| {},
        );
    }

    pub fn remove_from_project(&self, project_task_id: &str) {
        let e = self.e;
        let Some(prev) = e.project_tasks.get(project_task_id) else {
            return;
        };
        e.project_tasks.remove(project_task_id);
        if is_temp(project_task_id) {
            return;
        }
        self.mutate::<Value>(
            gq::DELETE_PROJECT_TASK,
            json!({ "id": project_task_id, "workspaceId": self.workspace_id(), "requestId": self.rid() }),
            "Couldn't remove the task from the project",
            move || e.project_tasks.upsert(prev),
            |_| {},
        );
    }

    // ---- feeds

    /// Post a comment (`createTaskFeed`). `on_created` gets the saved feed.
    pub fn add_feed(
        &self,
        task_id: &str,
        description: Value,
        on_created: impl FnOnce(TaskFeed) + 'static,
    ) {
        let e = self.e;
        let me = self.me_id();
        let tmp = temp_id();
        let now = super::time::now().to_rfc3339();
        e.task_feeds.upsert(TaskFeed {
            id: tmp.clone(),
            task_id: task_id.to_owned(),
            teammate_id: me.clone(),
            description: description.clone(),
            created_at: now.clone(),
            updated_at: now,
            ..Default::default()
        });
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct D {
            create_task_feed: TaskFeed,
        }
        let t2 = tmp.clone();
        self.mutate::<D>(
            gq::CREATE_TASK_FEED,
            json!({
                "taskId": task_id, "teammateId": me, "description": description,
                "workspaceId": self.workspace_id(), "requestId": self.rid(),
            }),
            "Couldn't post the comment",
            move || e.task_feeds.remove(&t2),
            move |d| {
                e.task_feeds.remove(&tmp);
                e.task_feeds.upsert(d.create_task_feed.clone());
                on_created(d.create_task_feed);
            },
        );
    }

    /// Create an empty feed to attach files to (the "attached" story).
    pub fn add_attachment_feed(&self, task_id: &str, on_created: impl FnOnce(TaskFeed) + 'static) {
        let e = self.e;
        let me = self.me_id();
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct D {
            create_task_feed: TaskFeed,
        }
        self.mutate::<D>(
            gq::CREATE_TASK_FEED,
            json!({
                "taskId": task_id, "teammateId": me, "description": { "type": "doc", "content": [] },
                "workspaceId": self.workspace_id(), "requestId": self.rid(),
            }),
            "Couldn't attach the file",
            || {},
            move |d| {
                e.task_feeds.upsert(d.create_task_feed.clone());
                on_created(d.create_task_feed);
            },
        );
    }

    /// `setTaskFeed({ description })` / `({ isPinned })`.
    pub fn update_feed(&self, feed_id: &str, apply: impl FnOnce(&mut TaskFeed), fields: Value) {
        let e = self.e;
        let Some(prev) = e.task_feeds.get(feed_id) else {
            return;
        };
        e.task_feeds.update(feed_id, |f| {
            apply(f);
            f.updated_at = super::time::now().to_rfc3339();
        });
        let mut input =
            json!({ "id": feed_id, "workspaceId": self.workspace_id(), "requestId": self.rid() });
        if let (Some(obj), Value::Object(f)) = (input.as_object_mut(), fields) {
            obj.extend(f);
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct D {
            update_task_feed: TaskFeed,
        }
        self.mutate::<D>(
            gq::UPDATE_TASK_FEED,
            input,
            "Couldn't update the comment",
            move || e.task_feeds.upsert(prev),
            move |d| e.task_feeds.upsert(d.update_task_feed),
        );
    }

    /// `deleteTaskFeed` + "The comment was deleted" with Undo.
    pub fn delete_feed(&self, feed_id: &str) {
        self.delete_feed_with(feed_id, "The comment was deleted".to_owned());
    }

    /// `deleteTaskFeed` with an Undo toast saying `toast`.
    pub fn delete_feed_with(&self, feed_id: &str, toast: String) {
        let e = self.e;
        let Some(prev) = e.task_feeds.get(feed_id) else {
            return;
        };
        let likes: Vec<TaskFeedLike> = e
            .task_feed_likes
            .all()
            .into_iter()
            .filter(|l| l.task_feed_id == feed_id)
            .collect();
        let files: Vec<TaskFile> = e
            .task_files
            .all()
            .into_iter()
            .filter(|f| f.task_feed_id == feed_id)
            .collect();
        e.task_feeds.remove(feed_id);
        for l in &likes {
            e.task_feed_likes.remove(&l.id);
        }
        for f in &files {
            e.task_files.remove(&f.id);
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct D {
            delete_task_feed: DeletedFeedPayload,
        }
        let this = *self;
        self.mutate::<D>(
            gq::DELETE_TASK_FEED,
            json!({ "id": feed_id, "workspaceId": self.workspace_id(), "requestId": self.rid() }),
            "Couldn't delete the comment",
            move || {
                e.task_feeds.upsert(prev);
                e.task_feed_likes.upsert_many(likes);
                e.task_files.upsert_many(files);
            },
            move |d| {
                let payload = d.delete_task_feed;
                this.undo_toast(toast, move || this.undelete_feed(payload.clone()));
            },
        );
    }

    pub fn undelete_feed(&self, p: DeletedFeedPayload) {
        let e = self.e;
        let f = p.task_feed.clone();
        e.task_feeds.upsert(f.clone());
        e.task_feed_likes
            .upsert_many(p.task_feed_likes.iter().cloned());
        for file in &p.task_files {
            put_file(&e, file);
        }
        let input = json!({
            "taskFeed": {
                "id": f.id, "taskId": f.task_id, "teammateId": f.teammate_id, "description": f.description,
                "isFirst": f.is_first, "isPinned": f.is_pinned, "createdAt": f.created_at, "updatedAt": f.updated_at,
            },
            "taskFeedLikes": p.task_feed_likes.iter().map(|l| json!({
                "id": l.id, "taskId": l.task_id, "teammateId": l.teammate_id, "taskFeedId": l.task_feed_id,
                "createdAt": l.created_at, "updatedAt": l.updated_at,
            })).collect::<Vec<_>>(),
            "taskFiles": p.task_files.iter().map(|x| { let t = &x.file; json!({
                "id": t.id, "name": t.name, "src": t.src, "taskId": t.task_id, "projectId": t.project_id,
                "taskFeedId": t.task_feed_id, "fileTypeId": t.file_type_id, "attached": t.attached,
                "createdAt": t.created_at, "updatedAt": t.updated_at,
            })}).collect::<Vec<_>>(),
            "workspaceId": self.workspace_id(),
            "requestId": self.rid(),
        });
        let fid = f.id.clone();
        self.mutate::<Value>(
            gq::UNDELETE_TASK_FEED,
            input,
            "Couldn't restore the comment",
            move || e.task_feeds.remove(&fid),
            |_| {},
        );
    }

    /// Delete a story without the Undo toast (an attachment story whose uploads failed).
    pub fn delete_feed_silently(&self, feed_id: &str) {
        let e = self.e;
        e.task_feeds.remove(feed_id);
        self.mutate::<Value>(
            gq::DELETE_TASK_FEED,
            json!({ "id": feed_id, "workspaceId": self.workspace_id(), "requestId": self.rid() }),
            "Couldn't remove the story",
            || {},
            |_| {},
        );
    }

    /// Whether the viewer may delete a file (`deleteTaskFile`'s rule): they posted
    /// the story it is attached to, or they are the task's assignee or creator. Tracked.
    pub fn can_delete_file(&self, file_id: &str) -> bool {
        let e = self.e;
        let Some((feed_id, task_id)) = e.task_files.with(file_id, |f| {
            f.map(|f| (f.task_feed_id.clone(), f.task_id.clone()))
        }) else {
            return false;
        };
        if is_temp(file_id) || is_temp(&feed_id) {
            return false;
        }
        let me = self.g.me_id().unwrap_or_default();
        if me.is_empty() {
            return false;
        }
        let uploader = e
            .task_feeds
            .with(&feed_id, |f| f.is_some_and(|f| f.teammate_id == me));
        let owner = e.tasks.with(&task_id, |t| {
            t.is_some_and(|t| t.assignee_id == me || t.created_by == me)
        });
        uploader || owner
    }

    /// `deleteTaskFile`, with "… is deleted from this task" + Undo (`undeleteTaskFile`).
    pub fn delete_file(&self, file_id: &str) {
        if !untrack(|| self.can_delete_file(file_id)) {
            return;
        }
        let e = self.e;
        let Some(prev) = e.task_files.get(file_id) else {
            return;
        };
        e.task_files.remove(file_id);
        let name = super::super::file_viewer::display_name(&prev.name);
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct D {
            delete_task_file: TaskFileResp,
        }
        let this = *self;
        let restore = prev.clone();
        self.mutate::<D>(
            gq::DELETE_TASK_FILE,
            json!({ "id": file_id, "workspaceId": self.workspace_id(), "requestId": self.rid() }),
            "Couldn't delete the file",
            move || e.task_files.upsert(restore),
            move |d| {
                let file = d.delete_task_file;
                this.undo_toast(format!("{name} is deleted from this task"), move || {
                    this.undelete_file(file.clone())
                });
            },
        );
    }

    /// `undeleteTaskFile`: restore a deleted file with its id and timestamps.
    pub fn undelete_file(&self, f: TaskFileResp) {
        let e = self.e;
        put_file(&e, &f);
        let t = &f.file;
        let input = json!({
            "id": t.id, "name": t.name, "src": t.src, "taskId": t.task_id, "projectId": t.project_id,
            "taskFeedId": t.task_feed_id, "fileTypeId": t.file_type_id, "attached": t.attached,
            "createdAt": t.created_at, "updatedAt": t.updated_at,
            "workspaceId": self.workspace_id(), "requestId": self.rid(),
        });
        let id = t.id.clone();
        self.mutate::<Value>(
            gq::UNDELETE_TASK_FILE,
            input,
            "Couldn't restore the file",
            move || e.task_files.remove(&id),
            |_| {},
        );
    }
}

/// Whether a story has text (`description.content` is not empty).
pub fn feed_has_text(description: &Value) -> bool {
    description
        .get("content")
        .and_then(Value::as_array)
        .is_some_and(|c| !c.is_empty())
}
