//! Every icon is offered as a project icon.

use sqlx::PgConnection;

use super::util::{id_by, insert, is_empty};
use crate::{
    Result,
    models::{Icon, ProjectIcon},
};

/// Insert the project icons if `project_icons` is empty.
pub(crate) async fn seed(conn: &mut PgConnection) -> Result<()> {
    if !is_empty::<ProjectIcon>(conn).await? {
        return Ok(());
    }
    for icon in super::icon::ICONS {
        let icon_id = id_by::<Icon>(conn, "icon", icon).await?;
        insert::<ProjectIcon>(conn, vec![("icon_id", icon_id.into())]).await?;
    }
    Ok(())
}
