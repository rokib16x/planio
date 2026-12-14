//! Four task activities (Inbox) by the demo
//! user. Recorded in [`Ids`] as `("task_activity", "0".."3")`.

use sqlx::PgConnection;

use super::{
    activity_type::TASK,
    teammate::DEMO,
    util::{Ids, id_by, insert},
    workspace::MY_WORKSPACE,
};
use crate::{
    Result,
    models::{ActivityType, TaskActivity},
};

/// Insert the demo task activities.
pub(crate) async fn seed(conn: &mut PgConnection, ids: &mut Ids) -> Result<()> {
    let activity_type_id = id_by::<ActivityType>(conn, "name", TASK).await?;
    let teammate_id = ids.get("teammate", DEMO)?;
    let workspace_id = ids.get("workspace", MY_WORKSPACE)?;
    for i in 0..4 {
        let id = insert::<TaskActivity>(
            conn,
            vec![
                ("teammate_id", (&teammate_id).into()),
                ("activity_type_id", (&activity_type_id).into()),
                ("workspace_id", (&workspace_id).into()),
            ],
        )
        .await?;
        ids.set("task_activity", i.to_string(), id);
    }
    Ok(())
}
