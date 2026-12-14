//! All demo teammates are members of
//! "My Workspace"; the demo user owns it.

use sqlx::PgConnection;

use super::{
    teammate::{ALEX, DEMO, SAM},
    util::{Ids, insert},
    workspace::MY_WORKSPACE,
};
use crate::{Result, models::WorkspaceTeammate};

/// Insert the workspace members.
pub(crate) async fn seed(conn: &mut PgConnection, ids: &Ids) -> Result<()> {
    let workspace_id = ids.get("workspace", MY_WORKSPACE)?;
    for (teammate, is_owner) in [(DEMO, true), (ALEX, false), (SAM, false)] {
        insert::<WorkspaceTeammate>(
            conn,
            vec![
                ("workspace_id", (&workspace_id).into()),
                ("teammate_id", ids.get("teammate", teammate)?.into()),
                ("role", "".into()),
                ("is_owner", is_owner.into()),
            ],
        )
        .await?;
    }
    Ok(())
}
