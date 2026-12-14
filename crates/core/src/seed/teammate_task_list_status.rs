//! My Tasks filter/sort
//! (Incomplete, no sort).

use sqlx::PgConnection;

use super::{
    task_list_completed_status::INCOMPLETE,
    task_list_sort_status::NONE,
    teammate::{ALEX, DEMO, SAM},
    util::{Ids, id_by, insert},
    workspace::MY_WORKSPACE,
};
use crate::{
    Result,
    models::{TaskListCompletedStatus, TaskListSortStatus, TeammateTaskListStatus},
};

/// Create the list status for one teammate in one workspace.
pub(crate) async fn create_for(
    conn: &mut PgConnection,
    teammate_id: &str,
    workspace_id: &str,
) -> Result<()> {
    let completed_id = id_by::<TaskListCompletedStatus>(conn, "name", INCOMPLETE).await?;
    let sort_id = id_by::<TaskListSortStatus>(conn, "name", NONE).await?;
    insert::<TeammateTaskListStatus>(
        conn,
        vec![
            ("workspace_id", workspace_id.into()),
            ("teammate_id", teammate_id.into()),
            ("task_list_completed_status_id", completed_id.into()),
            ("task_list_sort_status_id", sort_id.into()),
        ],
    )
    .await?;
    Ok(())
}

/// Insert every demo teammate's list status (see `teammate_task_tab_status`).
pub(crate) async fn seed(conn: &mut PgConnection, ids: &Ids) -> Result<()> {
    let workspace_id = ids.get("workspace", MY_WORKSPACE)?;
    for teammate in [DEMO, ALEX, SAM] {
        create_for(conn, &ids.get("teammate", teammate)?, &workspace_id).await?;
    }
    Ok(())
}
