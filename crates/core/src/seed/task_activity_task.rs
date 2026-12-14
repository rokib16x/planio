//! The tasks of each task activity.

use sqlx::PgConnection;

use super::{
    task::*,
    util::{Ids, insert},
};
use crate::{Result, models::TaskActivityTask};

/// Insert the demo task activity tasks.
pub(crate) async fn seed(conn: &mut PgConnection, ids: &Ids) -> Result<()> {
    let rows = [
        ("0", A_TASK1),
        ("0", A_TASK2),
        ("1", A_TASK3),
        ("1", A_TASK4),
        ("2", A_TASK5),
        ("3", A_TASK6),
        ("3", A_TASK7),
        ("3", A_TASK8),
        ("3", A_TASK9),
    ];
    for (activity, task) in rows {
        insert::<TaskActivityTask>(
            conn,
            vec![
                (
                    "task_activity_id",
                    ids.get("task_activity", activity)?.into(),
                ),
                ("task_id", ids.get("task", task)?.into()),
            ],
        )
        .await?;
    }
    Ok(())
}
