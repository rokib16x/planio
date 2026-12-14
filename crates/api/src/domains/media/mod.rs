//! Media: link attachments, workspace icons / project covers, cloud picker
//! configuration and upload limits. Bytes are uploaded over HTTP, not GraphQL
//! (`POST /api/files` for task attachments, `POST /api/media/images` for
//! avatars, workspace icons and project covers; see `crates/server/src/files.rs`).

pub mod branding;
pub mod links;

use async_graphql::{Context, MergedObject, MergedSubscription, Object, SimpleObject};
use planio_core::repo::media::{self, providers};

use crate::context::CtxExt;

#[derive(MergedObject, Default)]
pub struct MediaQuery(links::LinksQuery, branding::BrandingQuery, SettingsQuery);

#[derive(MergedObject, Default)]
pub struct MediaMutation(links::LinksMutation, branding::BrandingMutation);

#[derive(MergedSubscription, Default)]
pub struct MediaSubscription(links::LinksSubscription, branding::BrandingSubscription);

/// A cloud file picker for "Attach a file" (Planio). Only public identifiers
/// are exposed; a provider is usable when `configured`.
#[derive(SimpleObject)]
pub struct AttachmentProvider {
    /// `dropbox` | `google_drive` | `box` | `onedrive`.
    pub id: String,
    pub name: String,
    pub configured: bool,
    pub client_id: Option<String>,
    /// Google Picker browser API key.
    pub api_key: Option<String>,
    /// Google Cloud project number.
    pub app_id: Option<String>,
    /// OneDrive/SharePoint: the SharePoint/OneDrive URL to open (`ONEDRIVE_ENDPOINT_HINT`), if set.
    pub endpoint_hint: Option<String>,
    /// Why it can't be used yet (shown as a tooltip when not configured).
    pub hint: String,
}

/// Server upload limits (Planio), so clients can check before sending.
#[derive(SimpleObject)]
pub struct MediaLimits {
    /// Largest task attachment (`UPLOAD_MAX_BYTES`).
    pub upload_max_bytes: u64,
    /// Largest avatar / workspace icon / project cover (`IMAGE_UPLOAD_MAX_BYTES`).
    pub image_upload_max_bytes: u64,
    /// Largest image in pixels (`IMAGE_MAX_PIXELS`).
    pub image_max_pixels: u64,
    /// Longest image side (`IMAGE_MAX_DIMENSION`).
    pub image_max_dimension: u32,
    /// Generated thumbnail bounding boxes (`IMAGE_THUMBNAIL_SIZES`); request
    /// one with `?w=<size>` on a stored file's URL.
    pub thumbnail_sizes: Vec<u32>,
}

#[derive(Default)]
pub struct SettingsQuery;

#[Object]
impl SettingsQuery {
    /// Which cloud pickers this server has keys for.
    async fn attachment_providers(
        &self,
        ctx: &Context<'_>,
    ) -> async_graphql::Result<Vec<AttachmentProvider>> {
        ctx.viewer_id()?;
        Ok(providers::from_env()
            .into_iter()
            .map(|p| AttachmentProvider {
                id: p.id.into(),
                name: p.name.into(),
                configured: p.configured,
                client_id: p.client_id,
                api_key: p.api_key,
                app_id: p.app_id,
                endpoint_hint: p.endpoint_hint,
                hint: p.hint,
            })
            .collect())
    }

    async fn media_limits(&self, ctx: &Context<'_>) -> async_graphql::Result<MediaLimits> {
        ctx.viewer_id()?;
        let cfg = &media::global().cfg;
        Ok(MediaLimits {
            upload_max_bytes: cfg.max_bytes as u64,
            image_upload_max_bytes: cfg.image_max_bytes as u64,
            image_max_pixels: cfg.image.max_pixels,
            image_max_dimension: cfg.image.max_dimension,
            thumbnail_sizes: cfg.image.thumbnail_sizes.clone(),
        })
    }
}
