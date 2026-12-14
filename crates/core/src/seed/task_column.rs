//! The columns a task list can show.

use sqlx::PgConnection;

use super::util::{insert, is_empty};
use crate::{Result, models::TaskColumn};

pub const TASK_NAME: &str = "Task Name";
pub const ASSIGNEE: &str = "Assignee";
pub const DUE_DATE: &str = "Due Date";
pub const PROJECT: &str = "Project";
pub const PROJECTS: &str = "Projects";
pub const PRIORITY: &str = "Priority";
pub const TAGS: &str = "Tags";
pub const CUSTOM: &str = "Custom";

/// `(name, type)` in insertion order.
pub const TASK_COLUMNS: &[(&str, &str)] = &[
    (TASK_NAME, "TASK_NAME"),
    (ASSIGNEE, "ASSIGNEE"),
    (DUE_DATE, "DUE_DATE"),
    (PROJECT, "PROJECT"),
    (PROJECTS, "PROJECTS"),
    (PRIORITY, "PRIORITY"),
    (TAGS, "TAGS"),
    (CUSTOM, "CUSTOM"),
];

/// Insert the task columns if `task_columns` is empty.
pub(crate) async fn seed(conn: &mut PgConnection) -> Result<()> {
    if !is_empty::<TaskColumn>(conn).await? {
        return Ok(());
    }
    for (name, ty) in TASK_COLUMNS {
        insert::<TaskColumn>(conn, vec![("name", (*name).into()), ("type", (*ty).into())]).await?;
    }
    Ok(())
}
