//! Seed rows for `task_collaborators`.

use sqlx::PgConnection;

use super::{
    task::{A_TASK1, A_TASK2},
    teammate::{ALEX, DEMO, SAM},
    util::{Ids, insert},
};
use crate::{Result, models::TaskCollaborator};

/// Insert the demo task collaborators.
pub(crate) async fn seed(conn: &mut PgConnection, ids: &Ids) -> Result<()> {
    let rows = [
        (DEMO, A_TASK1),
        (ALEX, A_TASK1),
        (SAM, A_TASK1),
        (DEMO, A_TASK2),
        (ALEX, A_TASK2),
    ];
    for (teammate, task) in rows {
        insert::<TaskCollaborator>(
            conn,
            vec![
                ("teammate_id", ids.get("teammate", teammate)?.into()),
                ("task_id", ids.get("task", task)?.into()),
            ],
        )
        .await?;
    }
    Ok(())
}
