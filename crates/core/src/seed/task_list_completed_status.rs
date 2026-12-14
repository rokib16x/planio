//! Seed rows for `task_list_completed_statuses`.

use sqlx::PgConnection;

use super::util::{insert, is_empty};
use crate::{Result, models::TaskListCompletedStatus};

pub const INCOMPLETE: &str = "Incomplete";

/// `(name, status_code)` in insertion order.
pub const STATUSES: &[(&str, &str)] = &[
    (INCOMPLETE, "INCOMPLETE"),
    ("Completed", "COMPLETED"),
    ("Completed Today", "COMPLETED_TODAY"),
    ("Completed Yesterday", "COMPLETED_YESTERDAY"),
    ("Completed 1 Week", "COMPLETED_1_WEEK"),
    ("Completed 2 Weeks", "COMPLETED_2_WEEKS"),
    ("Completed 3 Weeks", "COMPLETED_3_WEEKS"),
    ("All", "ALL"),
];

/// Insert the statuses if `task_list_completed_status` is empty.
pub(crate) async fn seed(conn: &mut PgConnection) -> Result<()> {
    if !is_empty::<TaskListCompletedStatus>(conn).await? {
        return Ok(());
    }
    for (name, code) in STATUSES {
        insert::<TaskListCompletedStatus>(
            conn,
            vec![("name", (*name).into()), ("status_code", (*code).into())],
        )
        .await?;
    }
    Ok(())
}
