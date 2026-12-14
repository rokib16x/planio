//! Media: uploaded bytes and everything around them.
//!
//! - [`config`]: storage backend and limits from the environment.
//! - [`storage`]: one [`Storage`] over local disk or S3-compatible object
//!   storage (AWS S3, Cloudflare R2, MinIO, …) via `object_store`.
//! - [`detect`]: file type detection from the bytes (never the client's name/type).
//! - [`images`]: decode with limits, auto-orient, strip metadata by re-encoding,
//!   square/rect crop, thumbnails.
//! - [`objects`]: the `media_objects` rows (purpose, owning workspace,
//!   thumbnails) and [`Media::store`] which writes an upload and its variants.
//! - [`access`]: who may download a stored object.
//! - [`ssrf`]: an HTTP fetcher for untrusted URLs (blocks private, loopback,
//!   link-local and metadata addresses on every hop).
//! - [`links`]: link attachments (`task_links`) and their previews.
//! - [`branding`]: workspace icons and project covers.
//! - [`messages`]: images in workspace messages and their cleanup.
//! - [`providers`]: which cloud pickers (Dropbox, Google Drive, Box,
//!   OneDrive/SharePoint) are configured.
//!
//! The server installs one [`Media`] at startup ([`install`]); GraphQL
//! resolvers and the upload endpoints use [`global`].

use std::sync::{Arc, OnceLock};

pub mod access;
pub mod branding;
pub mod config;
pub mod detect;
pub mod images;
pub mod links;
pub mod messages;
pub mod objects;
pub mod providers;
pub mod ssrf;
pub mod storage;
#[cfg(test)]
mod tests;

pub use config::{ImageLimits, MediaConfig};
pub use detect::FileKind;
pub use objects::{MediaObject, Purpose, Stored, Thumbnail};
pub use storage::Storage;

use crate::Result;

/// Storage plus configuration: everything needed to store and serve media.
#[derive(Clone, Debug)]
pub struct Media {
    pub cfg: MediaConfig,
    pub storage: Storage,
}

impl Media {
    pub fn new(cfg: MediaConfig) -> Result<Self> {
        let storage = Storage::new(&cfg.backend)?;
        Ok(Self { cfg, storage })
    }

    /// From the environment (see [`MediaConfig::from_env`]).
    pub fn from_env() -> Result<Self> {
        Self::new(MediaConfig::from_env()?)
    }

    /// Local disk under `dir`, default limits (tests and tools).
    pub fn local(dir: impl Into<std::path::PathBuf>) -> Result<Self> {
        Self::new(MediaConfig::local(dir))
    }

    /// Public URL of a stored key: `<url_prefix>/<key>`.
    pub fn url_for(&self, key: &str) -> String {
        format!("{}/{key}", self.cfg.url_prefix.trim_end_matches('/'))
    }

    /// The stored key of a `src` under [`MediaConfig::url_prefix`] (query and
    /// fragment ignored), or `None` for anything else (seed files, external
    /// URLs, malformed keys).
    pub fn key_from_src(&self, src: &str) -> Option<String> {
        let path = src.split(['?', '#']).next().unwrap_or_default();
        let key = path
            .strip_prefix(self.cfg.url_prefix.trim_end_matches('/'))?
            .strip_prefix('/')?;
        storage::valid_original_key(key).then(|| key.to_owned())
    }
}

static GLOBAL: OnceLock<Arc<Media>> = OnceLock::new();

/// Make `media` the process-wide instance (the server calls this at startup;
/// later calls are ignored). Returns the installed instance.
pub fn install(media: Media) -> Arc<Media> {
    GLOBAL.get_or_init(|| Arc::new(media)).clone()
}

/// The process-wide instance; configured from the environment on first use
/// when [`install`] was not called (falls back to local disk if the
/// environment's backend can't be built).
pub fn global() -> Arc<Media> {
    GLOBAL
        .get_or_init(|| {
            Arc::new(Media::from_env().unwrap_or_else(|e| {
                tracing::error!(error = %e, "media storage misconfigured; using local disk");
                Media::local(config::DEFAULT_DIR).expect("local media storage")
            }))
        })
        .clone()
}
