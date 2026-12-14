//! Each demo project's list
//! filter/sort (Incomplete, no sort).

use sqlx::PgConnection;

use super::{
    project::PROJECTS,
    task_list_completed_status::INCOMPLETE,
    task_list_sort_status::NONE,
    util::{Ids, id_by, insert},
};
use crate::{
    Result,
    models::{ProjectTaskListStatus, TaskListCompletedStatus, TaskListSortStatus},
};

/// Insert the demo project list statuses.
pub(crate) async fn seed(conn: &mut PgConnection, ids: &Ids) -> Result<()> {
    let completed_id = id_by::<TaskListCompletedStatus>(conn, "name", INCOMPLETE).await?;
    let sort_id = id_by::<TaskListSortStatus>(conn, "name", NONE).await?;
    for project in PROJECTS {
        insert::<ProjectTaskListStatus>(
            conn,
            vec![
                ("project_id", ids.get("project", project)?.into()),
                ("task_list_completed_status_id", (&completed_id).into()),
                ("task_list_sort_status_id", (&sort_id).into()),
            ],
        )
        .await?;
    }
    Ok(())
}
