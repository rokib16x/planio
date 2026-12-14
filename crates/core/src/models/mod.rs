//! Row types for every table. `generated.rs` mirrors `migrations/0001_init.sql` plus
//! the columns later migrations add (`python3 -I scripts/gen_models.py migrations/*.sql`).

pub mod automation;
pub mod features;
pub mod fields;
mod generated;
pub mod notification;
mod preferences;
pub use generated::*;
pub use preferences::*;

/// `(id prefix, table)` for every entity, used to resolve global IDs.
pub const TABLE_PREFIXES: &[(&str, &str)] = &[
    ("0AC", "teammates"),
    ("0AD", "workspaces"),
    ("0AE", "colors"),
    ("0AF", "icons"),
    ("0AG", "projects"),
    ("0AH", "project_teammates"),
    ("0AI", "project_base_colors"),
    ("0AJ", "project_light_colors"),
    ("0AK", "project_icons"),
    ("0AL", "workspace_teammates"),
    ("0AM", "favorite_projects"),
    ("0AN", "favorite_workspaces"),
    ("0AO", "teammate_task_tab_status"),
    ("0AP", "task_columns"),
    ("0AQ", "teammate_task_columns"),
    ("0AR", "project_task_columns"),
    ("0AS", "task_sections"),
    ("0AT", "task_list_completed_status"),
    ("0AU", "task_list_sort_status"),
    ("0AV", "teammate_task_list_status"),
    ("0AW", "project_task_list_status"),
    ("0AX", "teammate_task_sections"),
    ("0AY", "project_task_sections"),
    ("0AZ", "task_priorities"),
    ("0BA", "tasks"),
    ("0BB", "teammate_tasks"),
    ("0BC", "project_tasks"),
    ("0BD", "task_likes"),
    ("0BE", "tags"),
    ("0BF", "task_tags"),
    ("0BG", "task_collaborators"),
    ("0BH", "task_feeds"),
    ("0BI", "task_feed_likes"),
    ("0BJ", "file_types"),
    ("0BK", "task_files"),
    ("0BL", "deleted_tasks"),
    ("0BM", "activity_types"),
    ("0BN", "task_activities"),
    ("0BO", "task_activity_tasks"),
    ("0BP", "workspace_activities"),
    ("0BQ", "workspace_activity_tasks"),
    ("0BR", "archived_task_activities"),
    ("0BS", "archived_task_activity_tasks"),
    ("0BT", "archived_workspace_activities"),
    ("0BU", "archived_workspace_activity_tasks"),
    ("0BV", "deleted_teammate_tasks"),
    ("0BW", "deleted_project_tasks"),
    ("0BX", "deleted_task_activity_tasks"),
    ("0BY", "deleted_workspace_activity_tasks"),
];
