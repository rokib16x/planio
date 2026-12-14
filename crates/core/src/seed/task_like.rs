//! Seed rows for `task_likes`.

use sqlx::PgConnection;

use super::{
    task::{A_TASK1, A_TASK2},
    teammate::{ALEX, DEMO, SAM},
    util::{Ids, insert},
    workspace::MY_WORKSPACE,
};
use crate::{Result, models::TaskLike};

/// Insert the demo task likes.
pub(crate) async fn seed(conn: &mut PgConnection, ids: &Ids) -> Result<()> {
    let workspace_id = ids.get("workspace", MY_WORKSPACE)?;
    let rows = [
        (DEMO, A_TASK1),
        (ALEX, A_TASK1),
        (SAM, A_TASK1),
        (DEMO, A_TASK2),
        (ALEX, A_TASK2),
    ];
    for (teammate, task) in rows {
        insert::<TaskLike>(
            conn,
            vec![
                ("teammate_id", ids.get("teammate", teammate)?.into()),
                ("task_id", ids.get("task", task)?.into()),
                ("workspace_id", (&workspace_id).into()),
            ],
        )
        .await?;
    }
    Ok(())
}
