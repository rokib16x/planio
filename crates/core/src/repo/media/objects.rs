//! Stored objects (`media_objects`, migration `0007`): writing an upload and
//! its thumbnails to the storage backend and recording who it belongs to.

use bytes::Bytes;
use serde::{Deserialize, Serialize};
use sqlx::{PgConnection, types::Json};

use super::{
    Media,
    detect::{self, FileKind},
    images::{self, ProcessOptions},
};
use crate::{Error, Result, db::Db};

/// What a stored object is for; decides who may download it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Purpose {
    /// A task attachment (also inline images in descriptions and comments).
    Attachment,
    /// A teammate's avatar: visible to every signed-in teammate.
    Avatar,
    WorkspaceIcon,
    ProjectCover,
    /// A link attachment's preview image or favicon.
    LinkPreview,
    /// An image pasted or dropped into a workspace message (migration
    /// `0010`): members of the workspace may download it.
    MessageImage,
}

impl Purpose {
    pub fn as_str(self) -> &'static str {
        match self {
            Purpose::Attachment => "attachment",
            Purpose::Avatar => "avatar",
            Purpose::WorkspaceIcon => "workspace_icon",
            Purpose::ProjectCover => "project_cover",
            Purpose::LinkPreview => "link_preview",
            Purpose::MessageImage => "message_image",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "attachment" => Purpose::Attachment,
            "avatar" => Purpose::Avatar,
            "workspace_icon" => Purpose::WorkspaceIcon,
            "project_cover" => Purpose::ProjectCover,
            "link_preview" => Purpose::LinkPreview,
            "message_image" => Purpose::MessageImage,
            _ => return None,
        })
    }
}

/// A generated image variant.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Thumbnail {
    /// Bounding box it was generated for (`?w=` on the download URL).
    pub size: u32,
    pub key: String,
    pub content_type: String,
    pub width: u32,
    pub height: u32,
}

/// Row of `media_objects`.
#[derive(Debug, Clone, PartialEq, sqlx::FromRow)]
pub struct MediaObject {
    pub key: String,
    pub purpose: String,
    pub workspace_id: Option<String>,
    pub uploaded_by: Option<String>,
    pub name: String,
    pub content_type: String,
    pub size: i64,
    pub width: Option<i32>,
    pub height: Option<i32>,
    pub animated: bool,
    pub thumbnails: Json<Vec<Thumbnail>>,
    pub created_at: chrono::DateTime<chrono::Utc>,
}

impl MediaObject {
    pub fn purpose(&self) -> Option<Purpose> {
        Purpose::parse(&self.purpose)
    }

    /// The variant to serve for `?w=<want>`: the smallest thumbnail at least
    /// that large, else the original (`None`).
    pub fn variant_for(&self, want: u32) -> Option<&Thumbnail> {
        self.thumbnails
            .0
            .iter()
            .filter(|t| t.size >= want)
            .min_by_key(|t| t.size)
    }
}

/// An upload written to storage (not yet recorded).
#[derive(Debug, Clone)]
pub struct Stored {
    pub key: String,
    /// Public URL (`<url_prefix>/<key>`).
    pub src: String,
    /// Display name (sanitized client file name).
    pub name: String,
    pub kind: FileKind,
    pub content_type: String,
    pub size: usize,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub animated: bool,
    pub thumbnails: Vec<Thumbnail>,
}

/// How to store an upload.
#[derive(Debug, Clone)]
pub struct StoreOptions {
    /// Largest accepted upload.
    pub max_bytes: usize,
    /// Accept PDFs and text too (attachments); otherwise images only.
    pub allow_documents: bool,
    pub image: ProcessOptions,
}

fn new_stem() -> String {
    ulid::Ulid::new().to_string().to_lowercase()
}

impl Media {
    /// Options for a task attachment.
    pub fn attachment_options(&self) -> StoreOptions {
        StoreOptions {
            max_bytes: self.cfg.max_bytes,
            allow_documents: true,
            image: ProcessOptions::default(),
        }
    }

    /// Validate, sanitize and write an upload and its thumbnails. On error
    /// nothing is left behind.
    pub async fn store(
        &self,
        original_name: &str,
        bytes: &[u8],
        opts: &StoreOptions,
    ) -> Result<Stored> {
        if bytes.is_empty() {
            return Err(Error::Invalid("the file is empty".into()));
        }
        if bytes.len() > opts.max_bytes {
            return Err(Error::Invalid(format!(
                "the file is larger than {} bytes",
                opts.max_bytes
            )));
        }
        let detected = detect::detect(original_name, bytes)?;
        if detected.kind != FileKind::Image && !opts.allow_documents {
            return Err(Error::Invalid(
                "upload a PNG, JPEG, GIF or WebP image".into(),
            ));
        }
        let stem = new_stem();
        let mut written: Vec<String> = Vec::new();
        let result = async {
            if detected.kind != FileKind::Image {
                let key = format!("{stem}.{}", detected.ext);
                self.storage
                    .put(&key, Bytes::copy_from_slice(bytes), detected.content_type)
                    .await?;
                written.push(key.clone());
                return Ok(Stored {
                    src: self.url_for(&key),
                    name: detect::display_name(original_name, &detected.ext),
                    key,
                    kind: detected.kind,
                    content_type: detected.content_type.into(),
                    size: bytes.len(),
                    width: None,
                    height: None,
                    animated: false,
                    thumbnails: Vec::new(),
                });
            }
            let limits = self.cfg.image.clone();
            let opts_img = opts.image.clone();
            let owned = bytes.to_vec();
            // Decoding/encoding is CPU-bound: keep it off the async workers.
            let processed =
                tokio::task::spawn_blocking(move || images::process(&owned, &limits, &opts_img))
                    .await
                    .map_err(|e| Error::Internal(format!("image processing: {e}")))??;
            let key = format!("{stem}.{}", processed.original.ext);
            let size = processed.original.bytes.len();
            self.storage
                .put(
                    &key,
                    Bytes::from(processed.original.bytes),
                    processed.original.content_type,
                )
                .await?;
            written.push(key.clone());
            let mut thumbnails = Vec::new();
            for (box_size, t) in processed.thumbnails {
                let tkey = format!("thumbs/{stem}-{box_size}.{}", t.ext);
                self.storage
                    .put(&tkey, Bytes::from(t.bytes), t.content_type)
                    .await?;
                written.push(tkey.clone());
                thumbnails.push(Thumbnail {
                    size: box_size,
                    key: tkey,
                    content_type: t.content_type.into(),
                    width: t.width,
                    height: t.height,
                });
            }
            let mut name = detect::display_name(original_name, processed.original.ext);
            // A re-encoded image keeps the client's base name with the new extension.
            if !name
                .to_ascii_lowercase()
                .ends_with(&format!(".{}", processed.original.ext))
                && !(processed.original.ext == "jpg"
                    && name.to_ascii_lowercase().ends_with(".jpeg"))
            {
                let base = name.rsplit_once('.').map_or(name.as_str(), |(b, _)| b);
                name = format!("{base}.{}", processed.original.ext);
            }
            Ok(Stored {
                src: self.url_for(&key),
                name,
                key,
                kind: FileKind::Image,
                content_type: processed.original.content_type.into(),
                size,
                width: Some(processed.original.width),
                height: Some(processed.original.height),
                animated: processed.animated,
                thumbnails,
            })
        }
        .await;
        if result.is_err() {
            for k in &written {
                let _ = self.storage.delete(k).await;
            }
        }
        result
    }

    /// Delete a stored object, its thumbnails and its row.
    pub async fn remove(&self, db: &Db, key: &str) -> Result<()> {
        let row = find(db, key).await?;
        if let Some(row) = &row {
            for t in &row.thumbnails.0 {
                self.storage.delete(&t.key).await?;
            }
        }
        self.storage.delete(key).await?;
        sqlx::query("DELETE FROM media_objects WHERE key = $1")
            .bind(key)
            .execute(db)
            .await?;
        Ok(())
    }

    /// Delete the bytes of a [`Stored`] that was never recorded.
    pub async fn discard(&self, stored: &Stored) {
        for t in &stored.thumbnails {
            let _ = self.storage.delete(&t.key).await;
        }
        let _ = self.storage.delete(&stored.key).await;
    }
}

/// Record a stored object.
pub async fn record(
    conn: &mut PgConnection,
    stored: &Stored,
    purpose: Purpose,
    workspace_id: Option<&str>,
    uploaded_by: Option<&str>,
) -> Result<MediaObject> {
    Ok(sqlx::query_as(
        r#"INSERT INTO media_objects
             (key, purpose, workspace_id, uploaded_by, name, content_type, size, width, height, animated, thumbnails)
           VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)
           RETURNING *"#,
    )
    .bind(&stored.key)
    .bind(purpose.as_str())
    .bind(workspace_id)
    .bind(uploaded_by)
    .bind(stored.name.chars().take(255).collect::<String>())
    .bind(&stored.content_type)
    .bind(stored.size as i64)
    .bind(stored.width.map(|w| w as i32))
    .bind(stored.height.map(|h| h as i32))
    .bind(stored.animated)
    .bind(Json(&stored.thumbnails))
    .fetch_one(&mut *conn)
    .await?)
}

/// The row of a stored key.
pub async fn find(db: &Db, key: &str) -> Result<Option<MediaObject>> {
    Ok(sqlx::query_as("SELECT * FROM media_objects WHERE key = $1")
        .bind(key)
        .fetch_optional(db)
        .await?)
}

#[allow(clippy::too_many_arguments)]
/// Store and record an upload in one step (bytes removed again if the row
/// can't be written).
pub async fn store_and_record(
    db: &Db,
    media: &Media,
    original_name: &str,
    bytes: &[u8],
    opts: &StoreOptions,
    purpose: Purpose,
    workspace_id: Option<&str>,
    uploaded_by: Option<&str>,
) -> Result<(Stored, MediaObject)> {
    let stored = media.store(original_name, bytes, opts).await?;
    let mut conn = match db.acquire().await {
        Ok(c) => c,
        Err(e) => {
            media.discard(&stored).await;
            return Err(e.into());
        }
    };
    match record(&mut conn, &stored, purpose, workspace_id, uploaded_by).await {
        Ok(row) => Ok((stored, row)),
        Err(e) => {
            media.discard(&stored).await;
            Err(e)
        }
    }
}
