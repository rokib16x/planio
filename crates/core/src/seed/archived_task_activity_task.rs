//! Seed rows for `archived_task_activity_tasks`.

use sqlx::PgConnection;

use super::{
    task::A_TASK10,
    util::{Ids, insert},
};
use crate::{Result, models::ArchivedTaskActivityTask};

/// Insert the demo archived task activity task.
pub(crate) async fn seed(conn: &mut PgConnection, ids: &Ids) -> Result<()> {
    insert::<ArchivedTaskActivityTask>(
        conn,
        vec![
            (
                "archived_task_activity_id",
                ids.get("archived_task_activity", "0")?.into(),
            ),
            ("task_id", ids.get("task", A_TASK10)?.into()),
        ],
    )
    .await?;
    Ok(())
}
