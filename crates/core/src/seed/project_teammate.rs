//! All demo teammates are members of
//! "App Development"; the demo user owns it.

use sqlx::PgConnection;

use super::{
    project::APP_DEVELOPMENT,
    teammate::{ALEX, DEMO, SAM},
    util::{Ids, insert},
};
use crate::{Result, models::ProjectTeammate};

/// Insert the project members.
pub(crate) async fn seed(conn: &mut PgConnection, ids: &Ids) -> Result<()> {
    let project_id = ids.get("project", APP_DEVELOPMENT)?;
    for (teammate, is_owner) in [(DEMO, true), (ALEX, false), (SAM, false)] {
        insert::<ProjectTeammate>(
            conn,
            vec![
                ("project_id", (&project_id).into()),
                ("teammate_id", ids.get("teammate", teammate)?.into()),
                ("role", "".into()),
                ("is_owner", is_owner.into()),
            ],
        )
        .await?;
    }
    Ok(())
}
