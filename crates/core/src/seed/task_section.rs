//! Seed rows for `task_sections`.

use sqlx::PgConnection;

use super::util::{insert, is_empty};
use crate::{Result, models::TaskSection};

/// Section names in insertion order.
pub const TASK_SECTIONS: &[&str] = &["Backlog", "Ready", "In Progress", "Done"];

/// Insert the sections if `task_sections` is empty.
pub(crate) async fn seed(conn: &mut PgConnection) -> Result<()> {
    if !is_empty::<TaskSection>(conn).await? {
        return Ok(());
    }
    for name in TASK_SECTIONS {
        insert::<TaskSection>(conn, vec![("name", (*name).into())]).await?;
    }
    Ok(())
}
