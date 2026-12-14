//! Three workspace activities on
//! "App Development". Recorded in [`Ids`] as `("workspace_activity", "0".."2")`.

use sqlx::PgConnection;

use super::{
    activity_type::WORKSPACE,
    project::APP_DEVELOPMENT,
    teammate::DEMO,
    util::{Ids, add_date, id_by, insert},
    workspace::MY_WORKSPACE,
};
use crate::{
    Result,
    models::{ActivityType, WorkspaceActivity},
};

/// Insert the demo workspace activities.
pub(crate) async fn seed(conn: &mut PgConnection, ids: &mut Ids) -> Result<()> {
    let activity_type_id = id_by::<ActivityType>(conn, "name", WORKSPACE).await?;
    let teammate_id = ids.get("teammate", DEMO)?;
    let workspace_id = ids.get("workspace", MY_WORKSPACE)?;
    let project_id = ids.get("project", APP_DEVELOPMENT)?;
    // (created_at, updated_at) in days from now.
    for (i, (created, updated)) in [(-1, -1), (-1, -3), (-1, -7)].into_iter().enumerate() {
        let id = insert::<WorkspaceActivity>(
            conn,
            vec![
                ("teammate_id", (&teammate_id).into()),
                ("activity_type_id", (&activity_type_id).into()),
                ("project_id", (&project_id).into()),
                ("workspace_id", (&workspace_id).into()),
                ("created_at", add_date(created).into()),
                ("updated_at", add_date(updated).into()),
            ],
        )
        .await?;
        ids.set("workspace_activity", i.to_string(), id);
    }
    Ok(())
}
