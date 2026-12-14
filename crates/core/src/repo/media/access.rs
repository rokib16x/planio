//! Who may download a stored object (`GET <url_prefix>/<key>`).
//!
//! - Nobody signed out (`Unauthorized`).
//! - Avatars: any signed-in teammate.
//! - Everything else recorded in `media_objects` (attachments, workspace icons,
//!   project covers, link previews, message images): members of the owning
//!   workspace.
//! - Files uploaded before `media_objects` existed: members of a workspace the
//!   task of a `task_files` row (or a recently deleted one, for Undo) with that
//!   `src` belongs to.
//!
//! Anything else is `NotFound`.

use super::{Media, objects::MediaObject, objects::Purpose};
use crate::{Error, Result, db::Db, repo::social};

/// What a download may serve, after authorization.
#[derive(Debug, Clone)]
pub struct Authorized {
    /// The row, when the object is recorded (thumbnails, content type).
    pub object: Option<MediaObject>,
}

/// Check that `viewer` may read `key` (an original key).
pub async fn authorize(
    db: &Db,
    media: &Media,
    viewer: Option<&str>,
    key: &str,
) -> Result<Authorized> {
    let viewer = viewer.ok_or(Error::Unauthorized)?;
    if let Some(row) = super::objects::find(db, key).await? {
        match row.purpose() {
            Some(Purpose::Avatar) => {}
            _ => {
                let ws = row.workspace_id.as_deref().ok_or(Error::Forbidden)?;
                crate::repo::util::ensure_member(db, viewer, ws).await?;
                if !visible_object(db, viewer, key, &media.url_for(key)).await? {
                    return Err(Error::NotFound(format!("file {key}")));
                }
            }
        }
        return Ok(Authorized { object: Some(row) });
    }
    // Legacy task files (stored before `media_objects`).
    let src = media.url_for(key);
    let task_ids: Vec<String> = sqlx::query_scalar(
        r#"SELECT task_id FROM task_files WHERE src = $1
           UNION
           SELECT task_id FROM deleted_task_files WHERE src = $1
           LIMIT 20"#,
    )
    .bind(&src)
    .fetch_all(db)
    .await?;
    if task_ids.is_empty() {
        return Err(Error::NotFound(format!("file {key}")));
    }
    let mut conn = db.acquire().await?;
    for task_id in &task_ids {
        if social::task_workspace(&mut conn, viewer, task_id, None)
            .await
            .is_ok()
            && crate::repo::planning::task_visible(db, viewer, task_id).await?
        {
            return Ok(Authorized { object: None });
        }
    }
    Err(Error::Forbidden)
}

/// Private projects (see `planning::privacy`): an object used only by tasks
/// or projects the viewer may not see (attachments, task and project covers,
/// link previews) is not served to them. Objects nothing refers to (e.g. a
/// fresh upload, a workspace icon) are left to the workspace check.
async fn visible_object(db: &Db, viewer: &str, key: &str, src: &str) -> Result<bool> {
    let refs: Vec<bool> = sqlx::query_scalar(
        r#"SELECT planio_task_visible(task_id, $3) FROM task_files WHERE src = $2
           UNION ALL SELECT planio_task_visible(task_id, $3) FROM task_covers WHERE media_key = $1
           UNION ALL SELECT planio_task_visible(task_id, $3) FROM task_links
                     WHERE image_key = $1 OR favicon_key = $1
           UNION ALL SELECT planio_project_visible(project_id, $3) FROM project_media WHERE cover_key = $1
           LIMIT 50"#,
    )
    .bind(key)
    .bind(src)
    .bind(viewer)
    .fetch_all(db)
    .await?;
    Ok(refs.is_empty() || refs.into_iter().any(|v| v))
}
