//! The tasks of each workspace activity.

use sqlx::PgConnection;

use super::{
    task::{A_TASK1, A_TASK2, A_TASK3, A_TASK4},
    util::{Ids, insert},
};
use crate::{Result, models::WorkspaceActivityTask};

/// Insert the demo workspace activity tasks.
pub(crate) async fn seed(conn: &mut PgConnection, ids: &Ids) -> Result<()> {
    let rows = [
        ("0", A_TASK1),
        ("0", A_TASK2),
        ("1", A_TASK3),
        ("2", A_TASK4),
    ];
    for (activity, task) in rows {
        insert::<WorkspaceActivityTask>(
            conn,
            vec![
                (
                    "workspace_activity_id",
                    ids.get("workspace_activity", activity)?.into(),
                ),
                ("task_id", ids.get("task", task)?.into()),
            ],
        )
        .await?;
    }
    Ok(())
}
