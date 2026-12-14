//! Four attachments on task 1's first feed.
//!
//! The files are placeholders under `public/seed/` (served at `/seed/...`);
//! `name` is the path.

use sqlx::PgConnection;

use super::{
    file_type::{IMAGE, PDF, TEXT},
    project::APP_DEVELOPMENT,
    task::A_TASK1,
    util::{Ids, id_by, insert},
};
use crate::{
    Result,
    models::{FileType, TaskFile},
};

/// `(file type, path)` in insertion order.
pub const FILES: &[(&str, &str)] = &[
    (IMAGE, "/seed/images/sample-image.svg"),
    (PDF, "/seed/files/sample.pdf"),
    (PDF, "/seed/files/sample-2.pdf"),
    (TEXT, "/seed/files/sample.js"),
];

/// Insert the demo task files.
pub(crate) async fn seed(conn: &mut PgConnection, ids: &Ids) -> Result<()> {
    let project_id = ids.get("project", APP_DEVELOPMENT)?;
    let task_id = ids.get("task", A_TASK1)?;
    let feed_id = ids.get("task_feed", A_TASK1)?;
    for (file_type, path) in FILES {
        let file_type_id = id_by::<FileType>(conn, "name", file_type).await?;
        insert::<TaskFile>(
            conn,
            vec![
                ("project_id", (&project_id).into()),
                ("task_id", (&task_id).into()),
                ("task_feed_id", (&feed_id).into()),
                ("file_type_id", file_type_id.into()),
                ("name", (*path).into()),
                ("src", (*path).into()),
            ],
        )
        .await?;
    }
    Ok(())
}
