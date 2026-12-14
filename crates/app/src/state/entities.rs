//! Shared client-side entities for task data (tasks, teammates, projects and
//! their join rows). Generated once from the GraphQL schema's scalar fields;
//! extend by hand (append fields; keep `#[serde(default)]`).
//!
//! Values are kept exactly as the API sends them: dates are RFC 3339 strings
//! (`""` when unset, see `crate::state::entities::parse_time`), nullable ids are
//! `""`, rich text is ProseMirror JSON. Edges are NOT stored here: normalize
//! nested query results into the stores (e.g. a task's `taskTags` go into
//! `task_tags`) and look them up by id.
//!
//! `EntityState` is provided once by the app layout; read it with
//! `expect_context::<EntityState>()`.

use serde::{Deserialize, Serialize};

use super::{EntityStore, HasId};

/// Sort key of a row in a manually ordered list: `position`, then creation
/// time; rows without a position or creation time yet (optimistic ones) last.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OrderKey {
    position: f64,
    created_at: Option<chrono::DateTime<chrono::Utc>>,
}

impl OrderKey {
    pub fn new(position: Option<f64>, created_at: &str) -> Self {
        Self {
            position: position.unwrap_or(f64::MAX),
            created_at: parse_time(created_at),
        }
    }

    /// Display order: position, then creation time (unset last).
    pub fn order(&self, other: &Self) -> std::cmp::Ordering {
        self.position.total_cmp(&other.position).then_with(|| {
            match (self.created_at, other.created_at) {
                (Some(a), Some(b)) => a.cmp(&b),
                (a, b) => a.is_none().cmp(&b.is_none()),
            }
        })
    }
}

/// Parse an API date string (`""` → `None`).
pub fn parse_time(s: &str) -> Option<chrono::DateTime<chrono::Utc>> {
    if s.is_empty() {
        return None;
    }
    chrono::DateTime::parse_from_rfc3339(s)
        .ok()
        .map(|t| t.with_timezone(&chrono::Utc))
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Task {
    pub id: String,
    pub name: String,
    pub description: serde_json::Value,
    pub task_parent_id: String,
    pub task_priority_id: String,
    pub assignee_id: String,
    pub created_by: String,
    pub completed: bool,
    pub completed_at: String,
    pub is_new: bool,
    pub due_date: String,
    pub due_time: String,
    pub created_at: String,
    pub updated_at: String,
    /// Manual order in its list (`None` until a response carries it).
    pub position: Option<f64>,
}

impl HasId for Task {
    fn id(&self) -> &str {
        &self.id
    }

    fn keep_missing(&mut self, prev: &Self) {
        if self.position.is_none() {
            self.position = prev.position;
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TeammateTask {
    pub id: String,
    pub teammate_id: String,
    pub task_id: String,
    pub teammate_task_section_id: String,
    pub workspace_id: String,
    pub created_at: String,
    pub updated_at: String,
    /// Manual order in its list (`None` until a response carries it).
    pub position: Option<f64>,
}

impl HasId for TeammateTask {
    fn id(&self) -> &str {
        &self.id
    }

    fn keep_missing(&mut self, prev: &Self) {
        if self.position.is_none() {
            self.position = prev.position;
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ProjectTask {
    pub id: String,
    pub project_id: String,
    pub task_id: String,
    pub project_task_section_id: String,
    pub created_at: String,
    pub updated_at: String,
    /// Manual order in its list (`None` until a response carries it).
    pub position: Option<f64>,
}

impl HasId for ProjectTask {
    fn id(&self) -> &str {
        &self.id
    }

    fn keep_missing(&mut self, prev: &Self) {
        if self.position.is_none() {
            self.position = prev.position;
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TeammateTaskSection {
    pub id: String,
    pub workspace_id: String,
    pub teammate_id: String,
    pub name: String,
    pub assigned: bool,
    pub created_at: String,
    pub updated_at: String,
    /// Manual order in its list (`None` until a response carries it).
    pub position: Option<f64>,
}

impl HasId for TeammateTaskSection {
    fn id(&self) -> &str {
        &self.id
    }

    fn keep_missing(&mut self, prev: &Self) {
        if self.position.is_none() {
            self.position = prev.position;
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ProjectTaskSection {
    pub id: String,
    pub project_id: String,
    pub name: String,
    pub created_at: String,
    pub updated_at: String,
    /// Manual order in its list (`None` until a response carries it).
    pub position: Option<f64>,
}

impl HasId for ProjectTaskSection {
    fn id(&self) -> &str {
        &self.id
    }

    fn keep_missing(&mut self, prev: &Self) {
        if self.position.is_none() {
            self.position = prev.position;
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Tag {
    pub id: String,
    pub color_id: String,
    pub workspace_id: String,
    pub name: String,
    pub created_at: String,
    pub updated_at: String,
}

impl HasId for Tag {
    fn id(&self) -> &str {
        &self.id
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TaskTag {
    pub id: String,
    pub tag_id: String,
    pub task_id: String,
    pub created_at: String,
    pub updated_at: String,
}

impl HasId for TaskTag {
    fn id(&self) -> &str {
        &self.id
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TaskLike {
    pub id: String,
    pub teammate_id: String,
    pub workspace_id: String,
    pub task_id: String,
    pub created_at: String,
    pub updated_at: String,
}

impl HasId for TaskLike {
    fn id(&self) -> &str {
        &self.id
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TaskCollaborator {
    pub id: String,
    pub teammate_id: String,
    pub task_id: String,
    pub created_at: String,
    pub updated_at: String,
}

impl HasId for TaskCollaborator {
    fn id(&self) -> &str {
        &self.id
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TaskFeed {
    pub id: String,
    pub teammate_id: String,
    pub task_id: String,
    pub description: serde_json::Value,
    pub is_first: bool,
    pub is_pinned: bool,
    pub created_at: String,
    pub updated_at: String,
}

impl HasId for TaskFeed {
    fn id(&self) -> &str {
        &self.id
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TaskFeedLike {
    pub id: String,
    pub teammate_id: String,
    pub task_id: String,
    pub task_feed_id: String,
    pub created_at: String,
    pub updated_at: String,
}

impl HasId for TaskFeedLike {
    fn id(&self) -> &str {
        &self.id
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TaskFile {
    pub id: String,
    pub name: String,
    pub src: String,
    pub task_id: String,
    pub project_id: String,
    pub task_feed_id: String,
    pub file_type_id: String,
    pub attached: bool,
    pub created_at: String,
    pub updated_at: String,
}

impl HasId for TaskFile {
    fn id(&self) -> &str {
        &self.id
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TaskPriority {
    pub id: String,
    pub name: String,
    pub color_id: String,
    pub created_at: String,
    pub updated_at: String,
}

impl HasId for TaskPriority {
    fn id(&self) -> &str {
        &self.id
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Teammate {
    pub id: String,
    pub name: String,
    pub image: String,
    pub email: String,
    pub created_at: String,
    pub updated_at: String,
}

impl HasId for Teammate {
    fn id(&self) -> &str {
        &self.id
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DeletedTask {
    pub id: String,
    pub task_id: String,
    pub workspace_id: String,
    pub created_at: String,
    pub updated_at: String,
}

impl HasId for DeletedTask {
    fn id(&self) -> &str {
        &self.id
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FileType {
    pub id: String,
    pub name: String,
    pub created_at: String,
    pub updated_at: String,
}

impl HasId for FileType {
    fn id(&self) -> &str {
        &self.id
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Color {
    pub id: String,
    pub name: String,
    pub color: String,
    pub hex: String,
    pub created_at: String,
    pub updated_at: String,
}

impl HasId for Color {
    fn id(&self) -> &str {
        &self.id
    }
}

/// Every shared task-data store. `Copy`; provided by the app layout.
#[derive(Clone, Copy, Default)]
pub struct EntityState {
    pub tasks: EntityStore<Task>,
    pub teammate_tasks: EntityStore<TeammateTask>,
    pub project_tasks: EntityStore<ProjectTask>,
    pub teammate_task_sections: EntityStore<TeammateTaskSection>,
    pub project_task_sections: EntityStore<ProjectTaskSection>,
    pub tags: EntityStore<Tag>,
    pub task_tags: EntityStore<TaskTag>,
    pub task_likes: EntityStore<TaskLike>,
    pub task_collaborators: EntityStore<TaskCollaborator>,
    pub task_feeds: EntityStore<TaskFeed>,
    pub task_feed_likes: EntityStore<TaskFeedLike>,
    pub task_files: EntityStore<TaskFile>,
    pub task_priorities: EntityStore<TaskPriority>,
    pub teammates: EntityStore<Teammate>,
    pub deleted_tasks: EntityStore<DeletedTask>,
    pub file_types: EntityStore<FileType>,
    pub colors: EntityStore<Color>,
}

impl EntityState {
    pub fn new() -> Self {
        Self::default()
    }
}
