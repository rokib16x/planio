//! Seed rows for `file_types`.

use sqlx::PgConnection;

use super::util::{insert, is_empty};
use crate::{Result, models::FileType};

pub const IMAGE: &str = "Image";
pub const PDF: &str = "PDF";
pub const TEXT: &str = "Text";

/// `(name, type_code)` in insertion order.
pub const FILE_TYPES: &[(&str, &str)] = &[(IMAGE, "IMAGE"), (PDF, "PDF"), (TEXT, "TEXT")];

/// Insert the file types if `file_types` is empty.
pub(crate) async fn seed(conn: &mut PgConnection) -> Result<()> {
    if !is_empty::<FileType>(conn).await? {
        return Ok(());
    }
    for (name, code) in FILE_TYPES {
        insert::<FileType>(
            conn,
            vec![("name", (*name).into()), ("type_code", (*code).into())],
        )
        .await?;
    }
    Ok(())
}
