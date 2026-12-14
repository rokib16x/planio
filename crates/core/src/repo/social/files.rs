//! Task file uploads on top of [`crate::repo::media`].
//!
//! The server's upload endpoint (`POST /api/files`, multipart) authenticates
//! the request, reads the `file` part (limit [`MediaConfig::max_bytes`] plus
//! multipart overhead) and the `taskId`, `projectId`, `taskFeedId` fields and
//! calls [`upload_task_file`]: it checks the viewer may attach to the task,
//! stores the bytes through the configured backend (images are verified,
//! auto-oriented, stripped of metadata and thumbnailed; see
//! [`crate::repo::media::images`]), records the `media_objects` row (owned by
//! the task's workspace, which authorizes downloads) and inserts the attached
//! `task_files` row. If anything fails the stored bytes are removed again.
//!
//! Safety: the stored key is generated (`<ulid>.<ext>`), never taken from the
//! client; the type is detected from the bytes ([`crate::repo::media::detect`]).
//! SVG/HTML/XML are refused.

pub use crate::repo::media::{
    FileKind, MediaConfig,
    config::{DEFAULT_DIR, DEFAULT_MAX_BYTES, DEFAULT_URL_PREFIX},
    detect::{content_type_for_key, display_name},
};
use crate::{
    Error, Result,
    db::Db,
    models::TaskFile,
    repo::media::{
        Media,
        objects::{self, Purpose},
    },
};

/// How long the bytes of a deleted task file are kept so Undo can restore it.
pub const DELETED_RETENTION: std::time::Duration = std::time::Duration::from_secs(24 * 60 * 60);

/// The stored file of a `src` on local disk (local backend only), e.g. for tests.
pub fn resolve(media: &Media, src: &str) -> Option<std::path::PathBuf> {
    media
        .key_from_src(src)
        .and_then(|k| media.storage.local_path(&k))
}

/// Delete the stored bytes of a `src` (and its thumbnails and row); no error
/// if it is already gone or not an uploaded file.
pub async fn remove(db: &Db, media: &Media, src: &str) -> Result<()> {
    match media.key_from_src(src) {
        Some(key) => media.remove(db, &key).await,
        None => Ok(()),
    }
}

/// Remove the stored bytes of task files whose row has been deleted for longer
/// than `older_than` (recorded in `deleted_task_files` by a trigger, see
/// migration `0004`), and forget those records so they can no longer be
/// restored. Bytes still referenced by another `task_files` row are kept.
/// Returns how many records were swept. The server runs this periodically.
pub async fn sweep_deleted(
    db: &Db,
    media: &Media,
    older_than: std::time::Duration,
) -> Result<usize> {
    let due: Vec<(String, String)> = sqlx::query_as(
        r#"SELECT task_file_id, src FROM deleted_task_files
           WHERE deleted_at < now() - make_interval(secs => $1)
           ORDER BY deleted_at LIMIT 1000"#,
    )
    .bind(older_than.as_secs_f64())
    .fetch_all(db)
    .await?;
    for (id, src) in &due {
        let mut tx = db.begin().await?;
        // Gone already (restored meanwhile) or locked by an Undo in progress: skip.
        let still: Option<String> = sqlx::query_scalar(
            r#"DELETE FROM deleted_task_files
               WHERE task_file_id = $1 AND deleted_at < now() - make_interval(secs => $2)
               RETURNING src"#,
        )
        .bind(id)
        .bind(older_than.as_secs_f64())
        .fetch_optional(&mut *tx)
        .await?;
        if still.is_none() {
            continue;
        }
        let in_use: bool = sqlx::query_scalar(
            r#"SELECT EXISTS (SELECT 1 FROM task_files WHERE src = $1)
                   OR EXISTS (SELECT 1 FROM deleted_task_files WHERE src = $1)"#,
        )
        .bind(src)
        .fetch_one(&mut *tx)
        .await?;
        tx.commit().await?;
        if !in_use {
            remove(db, media, src).await?;
        }
    }
    Ok(due.len())
}

/// `file_types.id` for a kind.
pub async fn file_type_id(db: &Db, kind: FileKind) -> Result<String> {
    sqlx::query_scalar(
        "SELECT id FROM file_types WHERE type_code = $1 ORDER BY created_at, id LIMIT 1",
    )
    .bind(kind.type_code())
    .fetch_optional(db)
    .await?
    .ok_or_else(|| Error::NotFound(format!("file type {}", kind.type_code())))
}

pub struct UploadTaskFile<'a> {
    pub task_id: String,
    pub project_id: String,
    pub task_feed_id: String,
    pub original_name: &'a str,
    pub bytes: &'a [u8],
}

/// Store an upload and attach it to a task feed (`task_files` row with
/// `attached = true`), with the same checks as `createTaskFile`. If the row
/// cannot be inserted, the stored bytes are removed again. Returns the row and
/// its workspace (for events).
pub async fn upload_task_file(
    db: &Db,
    media: &Media,
    viewer: &str,
    input: UploadTaskFile<'_>,
) -> Result<(TaskFile, String)> {
    // Refuse outsiders before spending time on the bytes.
    let ws = super::viewer_task_workspace(db, viewer, &input.task_id).await?;
    // Guests are read-mostly: attaching files needs a member.
    crate::repo::collab::roles::require_role(
        db,
        viewer,
        &ws,
        crate::repo::collab::roles::Role::Member,
    )
    .await?;
    let opts = media.attachment_options();
    let (stored, _) = objects::store_and_record(
        db,
        media,
        input.original_name,
        input.bytes,
        &opts,
        Purpose::Attachment,
        Some(&ws),
        Some(viewer),
    )
    .await?;
    let result = async {
        let file_type_id = file_type_id(db, stored.kind).await?;
        super::task_files::create(
            db,
            viewer,
            super::task_files::CreateTaskFile {
                name: stored.name.clone(),
                src: stored.src.clone(),
                task_id: input.task_id,
                project_id: input.project_id,
                task_feed_id: input.task_feed_id,
                file_type_id,
                attached: true,
            },
        )
        .await
    }
    .await;
    if result.is_err() {
        let _ = media.remove(db, &stored.key).await;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repo::media::objects::StoreOptions;

    #[tokio::test]
    async fn stores_with_generated_name_and_enforces_limits() {
        let dir = std::env::temp_dir().join(format!("planio_media_upload_{}", ulid::Ulid::new()));
        let mut media = Media::local(&dir).unwrap();
        media.cfg.max_bytes = 64 * 1024;
        let opts = media.attachment_options();
        let png = crate::repo::media::images::tests::png_bytes(30, 20);
        let f = media
            .store("../../etc/passwd/My Photo.png", &png, &opts)
            .await
            .unwrap();
        assert_eq!(f.kind, FileKind::Image);
        assert_eq!(f.name, "My Photo.png");
        assert!(f.src.starts_with("/uploads/") && f.src.ends_with(".png"));
        assert_eq!((f.width, f.height), (Some(30), Some(20)));
        let path = resolve(&media, &f.src).unwrap();
        assert!(path.exists());
        assert_eq!(content_type_for_key(&f.key), "image/png");

        let t = media.store("notes.md", b"# hi", &opts).await.unwrap();
        assert_eq!(t.kind, FileKind::Text);
        assert!(t.src.ends_with(".md"));
        let p = media.store("a.pdf", b"%PDF-1.7 x", &opts).await.unwrap();
        assert_eq!(p.kind, FileKind::Pdf);

        let too_big = StoreOptions {
            max_bytes: 64,
            ..opts.clone()
        };
        for (name, bytes, o) in [
            ("big.txt", &[b'a'; 65][..], &too_big),
            ("empty.txt", b"", &opts),
            ("x.svg", b"<svg onload=alert(1)>", &opts),
            ("x.html", b"<script></script>", &opts),
            ("x.txt", b"a\0b", &opts),
            ("x.exe", b"MZ....", &opts),
            ("fake.png", b"\x89PNG\r\n\x1a\nnot really", &opts),
        ] {
            assert!(
                matches!(media.store(name, bytes, o).await, Err(Error::Invalid(_))),
                "{name}"
            );
        }
        // Nothing but the three good files (and no thumbnails for a tiny image).
        let count = std::fs::read_dir(media.storage.local_path("x.png").unwrap().parent().unwrap())
            .unwrap()
            .filter(|e| e.as_ref().unwrap().path().is_file())
            .count();
        assert_eq!(count, 3);

        assert!(resolve(&media, "/uploads/../secret").is_none());
        assert!(resolve(&media, "/uploads/.hidden.png").is_none());
        assert!(resolve(&media, "/seed/x.png").is_none());
        let _ = std::fs::remove_dir_all(dir);
    }
}
