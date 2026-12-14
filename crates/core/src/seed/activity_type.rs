//! Seed rows for `activity_types`.

use sqlx::PgConnection;

use super::util::{insert, is_empty};
use crate::{Result, models::ActivityType};

pub const TASK: &str = "Task";
pub const WORKSPACE: &str = "Workspace";

/// `(name, type_code)` in insertion order.
pub const ACTIVITY_TYPES: &[(&str, &str)] = &[(TASK, "TASK"), (WORKSPACE, "WORKSPACE")];

/// Insert the activity types if `activity_types` is empty.
pub(crate) async fn seed(conn: &mut PgConnection) -> Result<()> {
    if !is_empty::<ActivityType>(conn).await? {
        return Ok(());
    }
    for (name, code) in ACTIVITY_TYPES {
        insert::<ActivityType>(
            conn,
            vec![("name", (*name).into()), ("type_code", (*code).into())],
        )
        .await?;
    }
    Ok(())
}
