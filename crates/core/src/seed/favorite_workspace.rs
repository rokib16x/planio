//! The workspace owner favorites it.

use sqlx::PgConnection;

use super::{
    teammate::DEMO,
    util::{Ids, insert},
    workspace::MY_WORKSPACE,
};
use crate::{Result, models::FavoriteWorkspace};

/// Mark a workspace as a favorite of a teammate.
pub(crate) async fn create_for(
    conn: &mut PgConnection,
    teammate_id: &str,
    workspace_id: &str,
) -> Result<()> {
    insert::<FavoriteWorkspace>(
        conn,
        vec![
            ("workspace_id", workspace_id.into()),
            ("teammate_id", teammate_id.into()),
        ],
    )
    .await?;
    Ok(())
}

/// Insert the demo favorite workspace.
pub(crate) async fn seed(conn: &mut PgConnection, ids: &Ids) -> Result<()> {
    create_for(
        conn,
        &ids.get("teammate", DEMO)?,
        &ids.get("workspace", MY_WORKSPACE)?,
    )
    .await
}
