//! One archived task activity.

use sqlx::PgConnection;

use super::{
    activity_type::TASK,
    teammate::DEMO,
    util::{Ids, id_by, insert},
    workspace::MY_WORKSPACE,
};
use crate::{
    Result,
    models::{ActivityType, ArchivedTaskActivity},
};

/// Insert the demo archived task activity.
pub(crate) async fn seed(conn: &mut PgConnection, ids: &mut Ids) -> Result<()> {
    let activity_type_id = id_by::<ActivityType>(conn, "name", TASK).await?;
    let id = insert::<ArchivedTaskActivity>(
        conn,
        vec![
            ("teammate_id", ids.get("teammate", DEMO)?.into()),
            ("activity_type_id", activity_type_id.into()),
            ("workspace_id", ids.get("workspace", MY_WORKSPACE)?.into()),
        ],
    )
    .await?;
    ids.set("archived_task_activity", "0", id);
    Ok(())
}
