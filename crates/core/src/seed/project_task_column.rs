//! The list columns of each demo project.

use sqlx::PgConnection;

use super::{
    project::PROJECTS,
    task_column::{ASSIGNEE, DUE_DATE, PRIORITY, TAGS, TASK_NAME},
    util::{Ids, id_by, insert},
};
use crate::{
    Result,
    models::{ProjectTaskColumn, TaskColumn},
};

/// `(task column, width, customizable, order)`, all enabled.
pub const DEFAULTS: &[(&str, &str, bool, i32)] = &[
    (TASK_NAME, "500px", false, 1),
    (ASSIGNEE, "120px", true, 2),
    (DUE_DATE, "120px", true, 3),
    (TAGS, "120px", true, 4),
    (PRIORITY, "120px", true, 5),
];

/// Insert the demo project columns.
pub(crate) async fn seed(conn: &mut PgConnection, ids: &Ids) -> Result<()> {
    for project in PROJECTS {
        let project_id = ids.get("project", project)?;
        for (column, width, customizable, order) in DEFAULTS {
            let task_column_id = id_by::<TaskColumn>(conn, "name", column).await?;
            insert::<ProjectTaskColumn>(
                conn,
                vec![
                    ("task_column_id", task_column_id.into()),
                    ("project_id", (&project_id).into()),
                    ("width", (*width).into()),
                    ("disabled", false.into()),
                    ("customizable", (*customizable).into()),
                    ("order", (*order).into()),
                ],
            )
            .await?;
        }
    }
    Ok(())
}
