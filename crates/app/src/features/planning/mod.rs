//! Planning: the project Timeline (Gantt) and Dashboard tabs, project actions
//! (archive, trash with Undo, duplicate, export, print, calendar feed, email,
//! CSV import), privacy and members, status updates, key resources, the
//! archive/trash page, and task actions (duplicate, follow-up, make a subtask,
//! convert to a project, merge, print, milestone/approval, dependencies).
//!
//! API: `crates/api/src/domains/planning`. Server-computed views refresh on
//! `projectChanged` ([`live::use_project_changed`]).

pub mod api;
pub mod archive;
pub mod dashboard;
pub mod graphql;
pub mod key_resources;
pub mod live;
pub mod print;
pub mod privacy;
pub mod project_actions;
pub mod status;
pub mod task_actions;
pub mod timeline;

pub use archive::ArchivedProjectsPage;
pub use dashboard::ProjectDashboard;
pub use print::{MyTasksPrintPage, ProjectPrintPage, TaskPrintPage};
pub use timeline::ProjectTimeline;
