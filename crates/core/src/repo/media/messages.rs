//! Images in workspace messages (`message_image` objects, migration `0010`).
//!
//! The composer uploads a pasted or dropped image through
//! `POST /api/media/images` (`purpose=message_image`, `workspaceId`) before the
//! message is posted, and the message body refers to it as an inline `image`
//! node (`/uploads/<key>`). Downloads are for members of the workspace (see
//! [`super::access`]). Images no message refers to any more (never posted,
//! edited out, or their message deleted) are removed by [`sweep_unused`] after
//! a grace period, and right away for a deleted account ([`take_unused_of`]).

use sqlx::{PgConnection, types::Json};

use super::{Media, Thumbnail};
use crate::{Result, db::Db};

/// The condition "no message of its workspace refers to `mo.key`" (nor a doc
/// or doc version: docs use message images for inline images too, see
/// `repo::integrations::docs`).
const UNUSED: &str = r#"NOT EXISTS (
    SELECT 1 FROM workspace_messages m
    WHERE m.workspace_id = mo.workspace_id AND strpos(m.body::text, mo.key) > 0)
  AND NOT EXISTS (
    SELECT 1 FROM docs d
    WHERE d.workspace_id = mo.workspace_id AND strpos(d.body::text, mo.key) > 0)
  AND NOT EXISTS (
    SELECT 1 FROM doc_versions v JOIN docs d ON d.id = v.doc_id
    WHERE d.workspace_id = mo.workspace_id AND strpos(v.body::text, mo.key) > 0)"#;

/// Remove `message_image` objects older than `older_than` that no message
/// refers to (bytes, thumbnails and row). Returns how many were removed. The
/// server runs this with the hourly media sweep.
pub async fn sweep_unused(
    db: &Db,
    media: &Media,
    older_than: std::time::Duration,
) -> Result<usize> {
    let keys: Vec<String> = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        r#"SELECT mo.key FROM media_objects mo
           WHERE mo.purpose = 'message_image'
             AND mo.created_at < now() - make_interval(secs => $1)
             AND {UNUSED}
           ORDER BY mo.created_at LIMIT 1000"#
    )))
    .bind(older_than.as_secs_f64())
    .fetch_all(db)
    .await?;
    for key in &keys {
        media.remove(db, key).await?;
    }
    Ok(keys.len())
}

/// For account deletion: delete the rows of the teammate's message images
/// that no message refers to and return their storage keys (original and
/// thumbnails) to delete after commit. Images in messages that stay (they
/// are shared with the workspace) are kept; their `uploaded_by` is cleared
/// with the teammate's other media rows.
pub async fn take_unused_of(conn: &mut PgConnection, teammate_id: &str) -> Result<Vec<String>> {
    let rows: Vec<(String, Json<Vec<Thumbnail>>)> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        r#"DELETE FROM media_objects mo
           WHERE mo.purpose = 'message_image' AND mo.uploaded_by = $1 AND {UNUSED}
           RETURNING mo.key, mo.thumbnails"#
    )))
    .bind(teammate_id)
    .fetch_all(conn)
    .await?;
    Ok(rows
        .into_iter()
        .flat_map(|(key, thumbs)| std::iter::once(key).chain(thumbs.0.into_iter().map(|t| t.key)))
        .collect())
}
