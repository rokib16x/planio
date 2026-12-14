//! The selected My Tasks tab
//! (`status_code` defaults to `LIST`).

use sqlx::PgConnection;

use super::{
    teammate::{ALEX, DEMO, SAM},
    util::{Ids, insert},
    workspace::MY_WORKSPACE,
};
use crate::{Result, models::TeammateTaskTabStatus};

/// Create the tab status for one teammate in one workspace.
pub(crate) async fn create_for(
    conn: &mut PgConnection,
    teammate_id: &str,
    workspace_id: &str,
) -> Result<()> {
    insert::<TeammateTaskTabStatus>(
        conn,
        vec![
            ("workspace_id", workspace_id.into()),
            ("teammate_id", teammate_id.into()),
        ],
    )
    .await?;
    Ok(())
}

/// Insert the demo teammates' tab statuses: every demo teammate gets one so
/// they can all log in.
pub(crate) async fn seed(conn: &mut PgConnection, ids: &Ids) -> Result<()> {
    let workspace_id = ids.get("workspace", MY_WORKSPACE)?;
    for teammate in [DEMO, ALEX, SAM] {
        create_for(conn, &ids.get("teammate", teammate)?, &workspace_id).await?;
    }
    Ok(())
}
