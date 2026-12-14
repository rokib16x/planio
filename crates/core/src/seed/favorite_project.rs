//! The demo user's favorite projects.

use sqlx::PgConnection;

use super::{
    project::{APP_DEVELOPMENT, MARKETING},
    teammate::DEMO,
    util::{Ids, insert},
};
use crate::{Result, models::FavoriteProject};

/// Insert the demo favorite projects.
pub(crate) async fn seed(conn: &mut PgConnection, ids: &Ids) -> Result<()> {
    let teammate_id = ids.get("teammate", DEMO)?;
    for project in [APP_DEVELOPMENT, MARKETING] {
        insert::<FavoriteProject>(
            conn,
            vec![
                ("project_id", ids.get("project", project)?.into()),
                ("teammate_id", (&teammate_id).into()),
            ],
        )
        .await?;
    }
    Ok(())
}
