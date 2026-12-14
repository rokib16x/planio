//! Seed rows for `archived_workspace_activity_tasks`.

use sqlx::PgConnection;

use super::{
    task::A_TASK10,
    util::{Ids, insert},
};
use crate::{Result, models::ArchivedWorkspaceActivityTask};

/// Insert the demo archived workspace activity task.
pub(crate) async fn seed(conn: &mut PgConnection, ids: &Ids) -> Result<()> {
    insert::<ArchivedWorkspaceActivityTask>(
        conn,
        vec![
            (
                "archived_workspace_activity_id",
                ids.get("archived_workspace_activity", "0")?.into(),
            ),
            ("task_id", ids.get("task", A_TASK10)?.into()),
        ],
    )
    .await?;
    Ok(())
}
