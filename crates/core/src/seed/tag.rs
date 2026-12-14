//! Three tags in "My Workspace".

use sqlx::PgConnection;

use super::{
    util::{Ids, id_by, insert},
    workspace::MY_WORKSPACE,
};
use crate::{
    Result,
    models::{Color, Tag},
};

pub const DESIGN: &str = "Design";
pub const DEVELOPMENT: &str = "Development";
pub const BUG: &str = "Bug";

/// Insert the demo tags.
pub(crate) async fn seed(conn: &mut PgConnection, ids: &mut Ids) -> Result<()> {
    let workspace_id = ids.get("workspace", MY_WORKSPACE)?;
    for (name, color) in [
        (DESIGN, "gray.400"),
        (DEVELOPMENT, "orange.400"),
        (BUG, "red.400"),
    ] {
        let color_id = id_by::<Color>(conn, "color", color).await?;
        let id = insert::<Tag>(
            conn,
            vec![
                ("workspace_id", (&workspace_id).into()),
                ("color_id", color_id.into()),
                ("name", name.into()),
            ],
        )
        .await?;
        ids.set("tag", name, id);
    }
    Ok(())
}
