//! One archived workspace activity.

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
    models::{ActivityType, ArchivedWorkspaceActivity},
};

/// Insert the demo archived workspace activity.
pub(crate) async fn seed(conn: &mut PgConnection, ids: &mut Ids) -> Result<()> {
    let activity_type_id = id_by::<ActivityType>(conn, "name", WORKSPACE).await?;
    let id = insert::<ArchivedWorkspaceActivity>(
        conn,
        vec![
            ("teammate_id", ids.get("teammate", DEMO)?.into()),
            ("activity_type_id", activity_type_id.into()),
            ("project_id", ids.get("project", APP_DEVELOPMENT)?.into()),
            ("workspace_id", ids.get("workspace", MY_WORKSPACE)?.into()),
            ("created_at", add_date(-1).into()),
            ("updated_at", add_date(-1).into()),
        ],
    )
    .await?;
    ids.set("archived_workspace_activity", "0", id);
    Ok(())
}
