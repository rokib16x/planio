//! Seed rows for `task_list_sort_statuses`.

use sqlx::PgConnection;

use super::util::{insert, is_empty};
use crate::{Result, models::TaskListSortStatus};

pub const NONE: &str = "None";

/// `(name, status_code)` in insertion order.
pub const STATUSES: &[(&str, &str)] = &[
    (NONE, "NONE"),
    ("DueDate", "DUE_DATE"),
    ("Likes", "LIKES"),
    ("Alphabetical", "ALPHABETICAL"),
    ("Project", "PROJECT"),
    ("Assignee", "ASSIGNEE"),
    ("CreationTime", "CREATION_TIME"),
    ("Priority", "PRIORITY"),
];

/// Insert the statuses if `task_list_sort_status` is empty.
pub(crate) async fn seed(conn: &mut PgConnection) -> Result<()> {
    if !is_empty::<TaskListSortStatus>(conn).await? {
        return Ok(());
    }
    for (name, code) in STATUSES {
        insert::<TaskListSortStatus>(
            conn,
            vec![("name", (*name).into()), ("status_code", (*code).into())],
        )
        .await?;
    }
    Ok(())
}
