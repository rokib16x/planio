//! The My Tasks list columns.

use sqlx::PgConnection;

use super::{
    task_column::{DUE_DATE, PROJECT, TAGS, TASK_NAME},
    teammate::{ALEX, DEMO, SAM},
    util::{Ids, id_by, insert},
    workspace::MY_WORKSPACE,
};
use crate::{
    Result,
    models::{TaskColumn, TeammateTaskColumn},
};

/// `(task column, width, customizable, order)`, all enabled. Exactly these
/// four (not one per task column).
pub const DEFAULTS: &[(&str, &str, bool, i32)] = &[
    (TASK_NAME, "600px", false, 1),
    (DUE_DATE, "120px", true, 2),
    (PROJECT, "120px", true, 3),
    (TAGS, "120px", true, 4),
];

/// Create the default columns for one teammate in one workspace.
pub(crate) async fn create_for(
    conn: &mut PgConnection,
    teammate_id: &str,
    workspace_id: &str,
) -> Result<()> {
    for (column, width, customizable, order) in DEFAULTS {
        let task_column_id = id_by::<TaskColumn>(conn, "name", column).await?;
        insert::<TeammateTaskColumn>(
            conn,
            vec![
                ("task_column_id", task_column_id.into()),
                ("teammate_id", teammate_id.into()),
                ("workspace_id", workspace_id.into()),
                ("width", (*width).into()),
                ("disabled", false.into()),
                ("customizable", (*customizable).into()),
                ("order", (*order).into()),
            ],
        )
        .await?;
    }
    Ok(())
}

/// Insert every demo teammate's columns (see `teammate_task_tab_status`).
pub(crate) async fn seed(conn: &mut PgConnection, ids: &Ids) -> Result<()> {
    let workspace_id = ids.get("workspace", MY_WORKSPACE)?;
    for teammate in [DEMO, ALEX, SAM] {
        create_for(conn, &ids.get("teammate", teammate)?, &workspace_id).await?;
    }
    Ok(())
}
