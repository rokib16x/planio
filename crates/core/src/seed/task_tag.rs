//! Seed rows for `task_tags`.

use sqlx::PgConnection;

use super::{
    tag::{BUG, DESIGN, DEVELOPMENT},
    task::{A_TASK1, A_TASK2, A_TASK3, A_TASK4, A_TASK5},
    util::{Ids, insert},
};
use crate::{Result, models::TaskTag};

/// Insert the demo task tags.
pub(crate) async fn seed(conn: &mut PgConnection, ids: &Ids) -> Result<()> {
    let rows = [
        (A_TASK1, DEVELOPMENT),
        (A_TASK2, BUG),
        (A_TASK3, DESIGN),
        (A_TASK4, DEVELOPMENT),
        (A_TASK5, DEVELOPMENT),
    ];
    for (task, tag) in rows {
        insert::<TaskTag>(
            conn,
            vec![
                ("task_id", ids.get("task", task)?.into()),
                ("tag_id", ids.get("tag", tag)?.into()),
            ],
        )
        .await?;
    }
    Ok(())
}
