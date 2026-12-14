//! Output types of the planning domain (read models that are not entities of
//! the generated API).

use async_graphql::{Enum, ID, SimpleObject};
use planio_core::repo::planning::{
    export::ExportFile,
    projects::CalendarFeed,
    views::{
        Bucket, BurnupPoint, Dashboard, DependencyTask, PrintComment, PrintSubtask, ProjectBrief,
        ProjectLink as LinkRow, StatusUpdate, TaskDependency as DependencyRow, TaskPrint,
        TimelineSection as SectionRow, TimelineTask as TaskRow, UpcomingTask,
    },
};

use crate::scalars::{fmt_opt_time, fmt_time};

fn opt_time(t: &Option<chrono::DateTime<chrono::Utc>>) -> Option<String> {
    t.as_ref().map(fmt_time)
}

/// A section row of the timeline.
#[derive(SimpleObject, Clone)]
pub struct TimelineSection {
    pub id: ID,
    pub name: String,
    pub position: f64,
}

impl From<SectionRow> for TimelineSection {
    fn from(r: SectionRow) -> Self {
        Self {
            id: ID(r.id),
            name: r.name,
            position: r.position,
        }
    }
}

/// A task bar of the timeline: a top-level task placed in the project.
#[derive(SimpleObject, Clone)]
pub struct TimelineTask {
    /// The task id.
    pub id: ID,
    pub project_task_id: ID,
    pub project_task_section_id: ID,
    pub name: String,
    pub start_date: Option<String>,
    pub due_date: Option<String>,
    pub completed: bool,
    pub assignee_id: Option<ID>,
    pub task_kind: String,
    pub position: f64,
}

impl From<TaskRow> for TimelineTask {
    fn from(r: TaskRow) -> Self {
        Self {
            id: ID(r.id),
            project_task_id: ID(r.project_task_id),
            project_task_section_id: ID(r.section_id),
            name: r.name,
            start_date: opt_time(&r.start_date),
            due_date: opt_time(&r.due_date),
            completed: r.completed,
            assignee_id: r.assignee_id.map(ID),
            task_kind: r.task_kind,
            position: r.position,
        }
    }
}

/// "`taskId` depends on (is blocked by) `dependsOnTaskId`".
#[derive(SimpleObject, Clone)]
pub struct TaskDependency {
    pub id: ID,
    pub task_id: ID,
    pub depends_on_task_id: ID,
    pub created_by: ID,
    pub created_at: String,
}

impl From<DependencyRow> for TaskDependency {
    fn from(r: DependencyRow) -> Self {
        Self {
            id: ID(r.id),
            task_id: ID(r.task_id),
            depends_on_task_id: ID(r.depends_on_task_id),
            created_by: ID(r.created_by),
            created_at: fmt_time(&r.created_at),
        }
    }
}

/// A project status update ("on track", "at risk", …).
#[derive(SimpleObject, Clone)]
pub struct ProjectStatusUpdate {
    pub id: ID,
    pub project_id: ID,
    pub author_id: ID,
    pub status: ProjectStatus,
    pub title: String,
    pub note: String,
    pub created_at: String,
}

#[derive(Enum, Copy, Clone, Eq, PartialEq, Debug)]
pub enum ProjectStatus {
    OnTrack,
    AtRisk,
    OffTrack,
    OnHold,
    Complete,
}

impl ProjectStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::OnTrack => "ON_TRACK",
            Self::AtRisk => "AT_RISK",
            Self::OffTrack => "OFF_TRACK",
            Self::OnHold => "ON_HOLD",
            Self::Complete => "COMPLETE",
        }
    }

    fn from_db(s: &str) -> Self {
        match s {
            "AT_RISK" => Self::AtRisk,
            "OFF_TRACK" => Self::OffTrack,
            "ON_HOLD" => Self::OnHold,
            "COMPLETE" => Self::Complete,
            _ => Self::OnTrack,
        }
    }
}

impl From<StatusUpdate> for ProjectStatusUpdate {
    fn from(r: StatusUpdate) -> Self {
        Self {
            id: ID(r.id),
            project_id: ID(r.project_id),
            author_id: ID(r.author_id),
            status: ProjectStatus::from_db(&r.status),
            title: r.title,
            note: r.note,
            created_at: fmt_time(&r.created_at),
        }
    }
}

/// A key resource link of a project.
#[derive(SimpleObject, Clone)]
pub struct ProjectLink {
    pub id: ID,
    pub project_id: ID,
    pub title: String,
    pub url: String,
    pub created_by: ID,
    pub created_at: String,
}

impl From<LinkRow> for ProjectLink {
    fn from(r: LinkRow) -> Self {
        Self {
            id: ID(r.id),
            project_id: ID(r.project_id),
            title: r.title,
            url: r.url,
            created_by: ID(r.created_by),
            created_at: fmt_time(&r.created_at),
        }
    }
}

/// The project brief and links ("Key resources" of the Overview).
#[derive(SimpleObject, Clone)]
pub struct ProjectKeyResources {
    pub project_id: ID,
    /// Plain text (`""` when there is no brief yet).
    pub brief: String,
    pub brief_updated_by: Option<ID>,
    pub brief_updated_at: Option<String>,
    pub links: Vec<ProjectLink>,
}

impl ProjectKeyResources {
    pub fn new(project_id: String, brief: Option<ProjectBrief>, links: Vec<LinkRow>) -> Self {
        Self {
            project_id: ID(project_id),
            brief: brief.as_ref().map(|b| b.body.clone()).unwrap_or_default(),
            brief_updated_by: brief.as_ref().map(|b| ID(b.updated_by.clone())),
            brief_updated_at: brief.as_ref().map(|b| fmt_time(&b.updated_at)),
            links: links.into_iter().map(Into::into).collect(),
        }
    }
}

/// Everything the Timeline tab shows.
#[derive(SimpleObject, Clone)]
pub struct ProjectTimeline {
    pub project_id: ID,
    pub sections: Vec<TimelineSection>,
    pub tasks: Vec<TimelineTask>,
    pub dependencies: Vec<TaskDependency>,
    /// The latest status update, if any.
    pub status_update: Option<ProjectStatusUpdate>,
}

/// One bar of a dashboard chart.
#[derive(SimpleObject, Clone)]
pub struct DashboardBucket {
    /// Section or teammate id (`""` for unassigned tasks).
    pub key: String,
    pub label: String,
    pub incomplete: i32,
    pub completed: i32,
}

fn n(v: i64) -> i32 {
    i32::try_from(v).unwrap_or(i32::MAX)
}

impl From<Bucket> for DashboardBucket {
    fn from(b: Bucket) -> Self {
        Self {
            key: b.key,
            label: b.label,
            incomplete: n(b.incomplete),
            completed: n(b.completed),
        }
    }
}

/// One day of the burn-up chart.
#[derive(SimpleObject, Clone)]
pub struct DashboardBurnupPoint {
    /// `YYYY-MM-DD`.
    pub date: String,
    pub total: i32,
    pub completed: i32,
}

impl From<BurnupPoint> for DashboardBurnupPoint {
    fn from(p: BurnupPoint) -> Self {
        Self {
            date: p.date.to_string(),
            total: n(p.total),
            completed: n(p.completed),
        }
    }
}

#[derive(SimpleObject, Clone)]
pub struct DashboardUpcomingTask {
    pub id: ID,
    pub name: String,
    pub due_date: String,
    pub assignee_id: Option<ID>,
}

impl From<UpcomingTask> for DashboardUpcomingTask {
    fn from(t: UpcomingTask) -> Self {
        Self {
            id: ID(t.id),
            name: t.name,
            due_date: fmt_time(&t.due_date),
            assignee_id: t.assignee_id.map(ID),
        }
    }
}

/// The Dashboard tab: counts and chart series, computed on the server.
#[derive(SimpleObject, Clone)]
pub struct ProjectDashboard {
    pub project_id: ID,
    /// The date the counts are relative to (`YYYY-MM-DD`).
    pub today: String,
    pub total: i32,
    pub completed: i32,
    pub incomplete: i32,
    pub overdue: i32,
    pub milestones: i32,
    pub by_section: Vec<DashboardBucket>,
    pub by_assignee: Vec<DashboardBucket>,
    pub burnup: Vec<DashboardBurnupPoint>,
    pub upcoming: Vec<DashboardUpcomingTask>,
}

impl ProjectDashboard {
    pub fn new(project_id: String, today: chrono::NaiveDate, d: Dashboard) -> Self {
        Self {
            project_id: ID(project_id),
            today: today.to_string(),
            total: n(d.total),
            completed: n(d.completed),
            incomplete: n(d.incomplete),
            overdue: n(d.overdue),
            milestones: n(d.milestones),
            by_section: d.by_section.into_iter().map(Into::into).collect(),
            by_assignee: d.by_assignee.into_iter().map(Into::into).collect(),
            burnup: d.burnup.into_iter().map(Into::into).collect(),
            upcoming: d.upcoming.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Enum, Copy, Clone, Eq, PartialEq, Debug)]
pub enum ProjectExportFormat {
    Csv,
    Json,
}

/// A file for the browser to download.
#[derive(SimpleObject, Clone)]
pub struct ProjectExportFile {
    pub filename: String,
    pub mime_type: String,
    pub content: String,
}

impl From<ExportFile> for ProjectExportFile {
    fn from(f: ExportFile) -> Self {
        Self {
            filename: f.filename,
            mime_type: f.mime_type,
            content: f.content,
        }
    }
}

/// The viewer's secret iCalendar feed of a project.
#[derive(SimpleObject, Clone)]
pub struct ProjectCalendarFeed {
    pub id: ID,
    pub project_id: ID,
    /// Path of the feed (`/ical/<token>.ics`); prefix it with the site origin.
    pub path: String,
    pub created_at: String,
}

impl From<CalendarFeed> for ProjectCalendarFeed {
    fn from(f: CalendarFeed) -> Self {
        Self {
            id: ID(f.id),
            project_id: ID(f.project_id),
            path: format!("/ical/{}.ics", f.token),
            created_at: fmt_time(&f.created_at),
        }
    }
}

/// A project in the trash.
#[derive(SimpleObject, Clone)]
pub struct TrashedProject {
    pub id: ID,
    pub name: String,
    pub project_base_color_id: ID,
    pub project_icon_id: ID,
    pub is_private: bool,
    pub deleted_at: String,
    /// When it will be deleted for good.
    pub purge_at: String,
}

impl From<planio_core::models::Project> for TrashedProject {
    fn from(p: planio_core::models::Project) -> Self {
        let purge = p
            .deleted_at
            .map(|d| d + chrono::Duration::days(planio_core::repo::planning::TRASH_DAYS));
        Self {
            id: ID(p.id),
            name: p.name,
            project_base_color_id: ID(p.project_base_color_id),
            project_icon_id: ID(p.project_icon_id),
            is_private: p.is_private,
            deleted_at: fmt_opt_time(&p.deleted_at),
            purge_at: fmt_opt_time(&purge),
        }
    }
}

/// A task at the other end of a dependency.
#[derive(SimpleObject, Clone)]
pub struct DependencyTaskRef {
    pub dependency_id: ID,
    pub id: ID,
    pub name: String,
    pub completed: bool,
    pub due_date: Option<String>,
}

impl From<DependencyTask> for DependencyTaskRef {
    fn from(t: DependencyTask) -> Self {
        Self {
            dependency_id: ID(t.dependency_id),
            id: ID(t.id),
            name: t.name,
            completed: t.completed,
            due_date: opt_time(&t.due_date),
        }
    }
}

/// The dependencies of a task, both ways.
#[derive(SimpleObject, Clone)]
pub struct TaskDependencies {
    pub task_id: ID,
    /// Tasks this task waits on.
    pub blocked_by: Vec<DependencyTaskRef>,
    /// Tasks waiting on this task.
    pub blocking: Vec<DependencyTaskRef>,
}

/// What the CSV import created.
#[derive(SimpleObject, Clone)]
pub struct ProjectImportResult {
    pub project_id: ID,
    pub tasks_created: i32,
    pub sections_created: i32,
}

#[derive(SimpleObject, Clone)]
pub struct TaskPrintSubtask {
    pub id: ID,
    pub name: String,
    pub completed: bool,
    pub due_date: Option<String>,
    pub assignee_name: Option<String>,
}

impl From<PrintSubtask> for TaskPrintSubtask {
    fn from(s: PrintSubtask) -> Self {
        Self {
            id: ID(s.id),
            name: s.name,
            completed: s.completed,
            due_date: opt_time(&s.due_date),
            assignee_name: s.assignee_name,
        }
    }
}

#[derive(SimpleObject, Clone)]
pub struct TaskPrintComment {
    pub author_name: String,
    pub created_at: String,
    pub text: String,
}

impl From<PrintComment> for TaskPrintComment {
    fn from(c: PrintComment) -> Self {
        Self {
            author_name: c.author_name,
            created_at: fmt_time(&c.created_at),
            text: c.text,
        }
    }
}

/// The print view of a task (plain text).
#[derive(SimpleObject, Clone)]
pub struct TaskPrintView {
    pub id: ID,
    pub name: String,
    pub completed: bool,
    pub task_kind: String,
    pub description: String,
    pub assignee_name: Option<String>,
    pub start_date: Option<String>,
    pub due_date: Option<String>,
    pub created_at: String,
    pub project_names: Vec<String>,
    pub tag_names: Vec<String>,
    pub subtasks: Vec<TaskPrintSubtask>,
    pub comments: Vec<TaskPrintComment>,
}

impl From<TaskPrint> for TaskPrintView {
    fn from(t: TaskPrint) -> Self {
        Self {
            id: ID(t.id),
            name: t.name,
            completed: t.completed,
            task_kind: t.task_kind,
            description: t.description,
            assignee_name: t.assignee_name,
            start_date: opt_time(&t.start_date),
            due_date: opt_time(&t.due_date),
            created_at: fmt_time(&t.created_at),
            project_names: t.project_names,
            tag_names: t.tag_names,
            subtasks: t.subtasks.into_iter().map(Into::into).collect(),
            comments: t.comments.into_iter().map(Into::into).collect(),
        }
    }
}

/// A project changed in a way that may change who can see it (trashed,
/// restored, made private or public, members removed): clients re-read it.
/// The id field is deliberately not named `id`/`projectId`, so subscribers
/// who can no longer see the project still get the notice
/// (`crate::visibility`).
#[derive(SimpleObject, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectAccessChange {
    pub target_project_id: ID,
    /// `TRASHED`, `RESTORED`, `PRIVACY`, `MEMBERS`, `ARCHIVED`, `UNARCHIVED`.
    pub change: String,
}

/// Something in a project changed (`projectChanged`): refresh views
/// computed on the server (timeline, dashboard, status, key resources).
#[derive(SimpleObject, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectChange {
    pub project_id: ID,
    /// The event that caused it (e.g. `taskUpdated`).
    pub topic: String,
}
