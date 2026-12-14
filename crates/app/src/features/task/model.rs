//! Response shapes of the task documents and their normalization into the shared
//! stores (`state::entities::EntityState`).

use serde::Deserialize;
use serde_json::Value;

use crate::state::entities::{
    Color, EntityState, FileType, ProjectTask, ProjectTaskSection, Tag, Task, TaskFeed, TaskFile,
    TaskLike, TaskPriority, TaskTag, TeammateTask, TeammateTaskSection,
};

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ColorRes {
    pub id: String,
    pub name: String,
    pub color: String,
}

impl ColorRes {
    fn into_entity(self) -> Color {
        Color {
            id: self.id,
            name: self.name,
            color: self.color,
            ..Default::default()
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TagRes {
    pub id: String,
    pub name: String,
    pub color: ColorRes,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TaskTagRes {
    pub id: String,
    pub tag_id: String,
    pub task_id: String,
    pub tag: TagRes,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FileTypeRes {
    pub id: String,
    pub name: String,
    pub type_code: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TaskFileRes {
    pub id: String,
    pub project_id: Option<String>,
    pub task_id: String,
    pub task_feed_id: Option<String>,
    pub name: String,
    pub src: String,
    pub file_type_id: String,
    pub file_type: FileTypeRes,
    pub attached: bool,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SubTaskRef {
    pub id: String,
    pub name: String,
    pub task_parent_id: Option<String>,
    pub is_new: bool,
    pub position: Option<f64>,
}

/// `TaskForListFragment` (+ `projectTasks` where requested). Nullable scalars are
/// `Option` and become `""` in the store.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TaskRes {
    pub id: String,
    pub name: String,
    pub description: Value,
    pub assignee_id: Option<String>,
    pub task_feeds: Vec<TaskFeed>,
    pub task_likes: Vec<TaskLike>,
    pub task_files: Vec<TaskFileRes>,
    pub task_tags: Vec<TaskTagRes>,
    pub sub_tasks: Vec<SubTaskRef>,
    pub project_tasks: Option<Vec<ProjectTaskRow>>,
    pub is_new: bool,
    pub task_parent_id: Option<String>,
    pub completed_at: Option<String>,
    pub completed: bool,
    pub task_priority_id: Option<String>,
    pub due_date: Option<String>,
    pub due_time: Option<String>,
    pub created_by: String,
    pub created_at: String,
    pub updated_at: String,
    pub position: Option<f64>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ProjectTaskRow {
    pub id: String,
    pub task_id: String,
    pub project_id: String,
    pub project_task_section_id: String,
    pub created_at: String,
    pub updated_at: String,
    pub position: Option<f64>,
}

impl ProjectTaskRow {
    pub fn into_entity(self) -> ProjectTask {
        ProjectTask {
            id: self.id,
            task_id: self.task_id,
            project_id: self.project_id,
            project_task_section_id: self.project_task_section_id,
            created_at: self.created_at,
            updated_at: self.updated_at,
            position: self.position,
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TeammateTaskRes {
    pub id: String,
    pub task_id: String,
    pub teammate_id: String,
    pub teammate_task_section_id: String,
    pub workspace_id: String,
    pub task: Option<TaskRes>,
    pub created_at: String,
    pub updated_at: String,
    pub position: Option<f64>,
}

impl TeammateTaskRes {
    pub fn entity(&self) -> TeammateTask {
        TeammateTask {
            id: self.id.clone(),
            teammate_id: self.teammate_id.clone(),
            task_id: self.task_id.clone(),
            teammate_task_section_id: self.teammate_task_section_id.clone(),
            workspace_id: self.workspace_id.clone(),
            created_at: self.created_at.clone(),
            updated_at: self.updated_at.clone(),
            position: self.position,
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ProjectTaskRes {
    pub id: String,
    pub task_id: String,
    pub project_id: String,
    pub project_task_section_id: String,
    pub task: Option<TaskRes>,
    pub created_at: String,
    pub updated_at: String,
    pub position: Option<f64>,
}

impl ProjectTaskRes {
    pub fn entity(&self) -> ProjectTask {
        ProjectTask {
            id: self.id.clone(),
            task_id: self.task_id.clone(),
            project_id: self.project_id.clone(),
            project_task_section_id: self.project_task_section_id.clone(),
            created_at: self.created_at.clone(),
            updated_at: self.updated_at.clone(),
            position: self.position,
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TeammateTaskSectionRes {
    pub id: String,
    pub name: String,
    pub assigned: bool,
    pub teammate_id: String,
    pub workspace_id: Option<String>,
    pub teammate_tasks: Option<Vec<TeammateTaskRes>>,
    pub created_at: String,
    pub updated_at: String,
    pub position: Option<f64>,
}

impl TeammateTaskSectionRes {
    pub fn entity(&self) -> TeammateTaskSection {
        TeammateTaskSection {
            id: self.id.clone(),
            workspace_id: self.workspace_id.clone().unwrap_or_default(),
            teammate_id: self.teammate_id.clone(),
            name: self.name.clone(),
            assigned: self.assigned,
            created_at: self.created_at.clone(),
            updated_at: self.updated_at.clone(),
            position: self.position,
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ProjectTaskSectionRes {
    pub id: String,
    pub name: String,
    pub project_id: String,
    pub project_tasks: Option<Vec<ProjectTaskRes>>,
    pub created_at: String,
    pub updated_at: String,
    pub position: Option<f64>,
}

impl ProjectTaskSectionRes {
    pub fn entity(&self) -> ProjectTaskSection {
        ProjectTaskSection {
            id: self.id.clone(),
            project_id: self.project_id.clone(),
            name: self.name.clone(),
            created_at: self.created_at.clone(),
            updated_at: self.updated_at.clone(),
            position: self.position,
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TaskColumnRes {
    pub id: String,
    pub name: String,
    #[serde(rename = "type")]
    pub kind: String,
}

/// `TeammateTaskColumnFragment` / `ProjectTaskColumnFragment`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ColumnRes {
    pub id: String,
    pub width: String,
    pub disabled: bool,
    pub customizable: bool,
    pub order: i64,
    pub task_column_id: String,
    pub task_column: TaskColumnInfo,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TaskColumnInfo {
    pub id: String,
    pub name: String,
    #[serde(rename = "type")]
    pub kind: String,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct StatusCode {
    pub id: String,
    pub status_code: String,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ListStatusRes {
    pub id: String,
    pub task_list_completed_status: StatusCode,
    pub task_list_sort_status: StatusCode,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TabStatusRes {
    pub id: String,
    pub teammate_id: String,
    pub workspace_id: String,
    pub status_code: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TaskPriorityRes {
    pub id: String,
    pub name: String,
    pub priority_type: String,
    pub color: ColorRes,
}

fn opt(s: Option<String>) -> String {
    s.unwrap_or_default()
}

/// Write task-shaped responses (and everything nested) into the shared stores.
pub fn normalize_tasks(es: &EntityState, tasks: Vec<TaskRes>) {
    for t in tasks {
        normalize_task(es, t);
    }
}

pub fn normalize_task(es: &EntityState, t: TaskRes) {
    leptos::prelude::untrack(|| normalize_task_inner(es, t))
}

fn normalize_task_inner(es: &EntityState, t: TaskRes) {
    // Children known only by id/name: keep full rows that are already loaded.
    for s in &t.sub_tasks {
        if !es.tasks.contains(&s.id) {
            es.tasks.upsert(Task {
                id: s.id.clone(),
                name: s.name.clone(),
                task_parent_id: s.task_parent_id.clone().unwrap_or_else(|| t.id.clone()),
                is_new: s.is_new,
                position: s.position,
                ..Default::default()
            });
        } else {
            es.tasks.update(&s.id, |x| {
                x.name = s.name.clone();
                x.task_parent_id = s.task_parent_id.clone().unwrap_or_else(|| t.id.clone());
                if s.position.is_some() {
                    x.position = s.position;
                }
            });
        }
    }
    for f in t.task_feeds {
        es.task_feeds.upsert(f);
    }
    for l in t.task_likes {
        es.task_likes.upsert(l);
    }
    // Likes of this task that disappeared (deleted elsewhere) are dropped.
    for f in t.task_files {
        normalize_task_file(es, f);
    }
    normalize_task_tags(es, t.task_tags);
    if let Some(pts) = t.project_tasks {
        for p in pts {
            es.project_tasks.upsert(p.into_entity());
        }
    }
    let prev_new = es
        .tasks
        .with(&t.id, |x| x.map(|x| x.is_new))
        .unwrap_or(false);
    es.tasks.upsert(Task {
        id: t.id,
        name: t.name,
        description: t.description,
        task_parent_id: opt(t.task_parent_id),
        task_priority_id: opt(t.task_priority_id),
        assignee_id: opt(t.assignee_id),
        created_by: t.created_by,
        completed: t.completed,
        completed_at: opt(t.completed_at),
        is_new: t.is_new && prev_new,
        due_date: opt(t.due_date),
        due_time: opt(t.due_time),
        created_at: t.created_at,
        updated_at: t.updated_at,
        position: t.position,
    });
}

pub fn normalize_task_file(es: &EntityState, f: TaskFileRes) {
    if !f.file_type.id.is_empty() {
        es.file_types.upsert(FileType {
            id: f.file_type.id.clone(),
            // `name` keeps the type code (IMAGE/PDF/TEXT); the store has no code field.
            name: if f.file_type.type_code.is_empty() {
                f.file_type.name.clone()
            } else {
                f.file_type.type_code.clone()
            },
            ..Default::default()
        });
    }
    es.task_files.upsert(TaskFile {
        id: f.id,
        name: f.name,
        src: f.src,
        task_id: f.task_id,
        project_id: opt(f.project_id),
        task_feed_id: opt(f.task_feed_id),
        file_type_id: f.file_type_id,
        attached: f.attached,
        created_at: f.created_at,
        updated_at: f.updated_at,
    });
}

pub fn normalize_tag(es: &EntityState, t: TagRes) {
    let color_id = t.color.id.clone();
    if !color_id.is_empty() {
        es.colors.upsert(t.color.into_entity());
    }
    es.tags.upsert(Tag {
        id: t.id,
        color_id,
        name: t.name,
        created_at: t.created_at,
        updated_at: t.updated_at,
        ..Default::default()
    });
}

pub fn normalize_task_tags(es: &EntityState, tags: Vec<TaskTagRes>) {
    for tt in tags {
        let tag = tt.tag;
        let tag_id = if tt.tag_id.is_empty() {
            tag.id.clone()
        } else {
            tt.tag_id.clone()
        };
        if !tag.id.is_empty() {
            normalize_tag(es, tag);
        }
        es.task_tags.upsert(TaskTag {
            id: tt.id,
            tag_id,
            task_id: tt.task_id,
            created_at: tt.created_at,
            updated_at: tt.updated_at,
        });
    }
}

pub fn normalize_teammate_tasks(es: &EntityState, rows: Vec<TeammateTaskRes>) {
    for mut r in rows {
        let task = r.task.take();
        es.teammate_tasks.upsert(r.entity());
        if let Some(t) = task {
            normalize_task(es, t);
        }
    }
}

pub fn normalize_project_tasks(es: &EntityState, rows: Vec<ProjectTaskRes>) {
    for mut r in rows {
        let task = r.task.take();
        es.project_tasks.upsert(r.entity());
        if let Some(t) = task {
            normalize_task(es, t);
        }
    }
}

pub fn normalize_teammate_sections(es: &EntityState, rows: Vec<TeammateTaskSectionRes>) {
    for mut r in rows {
        let tasks = r.teammate_tasks.take();
        es.teammate_task_sections.upsert(r.entity());
        if let Some(t) = tasks {
            normalize_teammate_tasks(es, t);
        }
    }
}

pub fn normalize_project_sections(es: &EntityState, rows: Vec<ProjectTaskSectionRes>) {
    for mut r in rows {
        let tasks = r.project_tasks.take();
        es.project_task_sections.upsert(r.entity());
        if let Some(t) = tasks {
            normalize_project_tasks(es, t);
        }
    }
}

pub fn normalize_priorities(es: &EntityState, rows: Vec<TaskPriorityRes>) {
    for p in rows {
        let color_id = p.color.id.clone();
        if !color_id.is_empty() {
            es.colors.upsert(p.color.into_entity());
        }
        es.task_priorities.upsert(TaskPriority {
            id: p.id,
            name: p.name,
            color_id,
            ..Default::default()
        });
    }
}
