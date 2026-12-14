//! Media configuration from the environment (documented in `.env.example` and
//! `docs/ARCHITECTURE.md`, "Files").

use std::path::PathBuf;

use crate::{Error, Result};

/// Default upload directory (`UPLOAD_DIR`).
pub const DEFAULT_DIR: &str = "./uploads";
/// Default public URL prefix (`UPLOAD_URL_PREFIX`).
pub const DEFAULT_URL_PREFIX: &str = "/uploads";
/// Default size limit of a task attachment (`UPLOAD_MAX_BYTES`): 10 MiB.
pub const DEFAULT_MAX_BYTES: usize = 10 * 1024 * 1024;
/// Default size limit of an avatar / workspace icon / project cover
/// (`IMAGE_UPLOAD_MAX_BYTES`): 5 MiB.
pub const DEFAULT_IMAGE_MAX_BYTES: usize = 5 * 1024 * 1024;
/// Default largest decoded image (`IMAGE_MAX_PIXELS`): 40 megapixels.
pub const DEFAULT_MAX_PIXELS: u64 = 40_000_000;
/// Default longest side of a decoded image (`IMAGE_MAX_DIMENSION`).
pub const DEFAULT_MAX_DIMENSION: u32 = 12_000;
/// Default thumbnail sizes (`IMAGE_THUMBNAIL_SIZES`): bounding boxes in px.
pub const DEFAULT_THUMBNAIL_SIZES: [u32; 3] = [64, 256, 1024];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BackendConfig {
    /// `STORAGE_BACKEND=local` (default): files under `UPLOAD_DIR`.
    Local { dir: PathBuf },
    /// `STORAGE_BACKEND=s3`: an S3-compatible bucket.
    S3(S3Config),
}

/// S3-compatible object storage. Unset values fall back to the standard
/// `AWS_*` variables (`AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY`,
/// `AWS_SESSION_TOKEN`, `AWS_REGION`, `AWS_ENDPOINT`, …) and, on AWS, to
/// instance/task credentials.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct S3Config {
    /// `S3_BUCKET` (required).
    pub bucket: String,
    /// `S3_REGION` (`auto` for Cloudflare R2; default `us-east-1`).
    pub region: Option<String>,
    /// `S3_ENDPOINT`, e.g. `https://<account>.r2.cloudflarestorage.com` or
    /// `http://localhost:9000` (MinIO). Unset: AWS.
    pub endpoint: Option<String>,
    /// `S3_ACCESS_KEY_ID`.
    pub access_key_id: Option<String>,
    /// `S3_SECRET_ACCESS_KEY`.
    pub secret_access_key: Option<String>,
    /// `S3_SESSION_TOKEN`.
    pub session_token: Option<String>,
    /// `S3_FORCE_PATH_STYLE=true`: `endpoint/bucket/key` instead of
    /// `bucket.endpoint/key` (MinIO and most self-hosted stores need this).
    pub path_style: bool,
    /// `S3_ALLOW_HTTP=true`: allow a plain-http endpoint (local MinIO).
    pub allow_http: bool,
    /// `S3_PREFIX`: key prefix inside the bucket (e.g. `planio/`).
    pub prefix: String,
}

impl std::fmt::Debug for S3Config {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("S3Config")
            .field("bucket", &self.bucket)
            .field("region", &self.region)
            .field("endpoint", &self.endpoint)
            .field("path_style", &self.path_style)
            .field("allow_http", &self.allow_http)
            .field("prefix", &self.prefix)
            .finish_non_exhaustive()
    }
}

/// Image decoding and thumbnail limits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageLimits {
    /// `IMAGE_MAX_PIXELS`: width × height of the largest accepted image.
    pub max_pixels: u64,
    /// `IMAGE_MAX_DIMENSION`: longest accepted side.
    pub max_dimension: u32,
    /// `IMAGE_THUMBNAIL_SIZES`: comma-separated bounding boxes (px).
    pub thumbnail_sizes: Vec<u32>,
}

impl Default for ImageLimits {
    fn default() -> Self {
        Self {
            max_pixels: DEFAULT_MAX_PIXELS,
            max_dimension: DEFAULT_MAX_DIMENSION,
            thumbnail_sizes: DEFAULT_THUMBNAIL_SIZES.to_vec(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaConfig {
    pub backend: BackendConfig,
    /// `UPLOAD_URL_PREFIX`: where stored objects are served (`/uploads`).
    pub url_prefix: String,
    /// `UPLOAD_MAX_BYTES`: largest task attachment.
    pub max_bytes: usize,
    /// `IMAGE_UPLOAD_MAX_BYTES`: largest avatar / workspace icon / project cover.
    pub image_max_bytes: usize,
    pub image: ImageLimits,
    /// `S3_PRESIGNED_DOWNLOAD_SECS`: with S3, answer an authorized download
    /// with a redirect to a presigned URL valid this long instead of streaming
    /// the bytes through the server. Unset or 0: stream.
    pub presign_secs: u64,
}

impl MediaConfig {
    /// Local disk under `dir` with default limits.
    pub fn local(dir: impl Into<PathBuf>) -> Self {
        Self {
            backend: BackendConfig::Local { dir: dir.into() },
            url_prefix: DEFAULT_URL_PREFIX.into(),
            max_bytes: DEFAULT_MAX_BYTES,
            image_max_bytes: DEFAULT_IMAGE_MAX_BYTES,
            image: ImageLimits::default(),
            presign_secs: 0,
        }
    }

    /// Read the configuration (see the field docs for the variables).
    pub fn from_env() -> Result<Self> {
        Self::from_lookup(|k| std::env::var(k).ok())
    }

    /// [`MediaConfig::from_env`] over any variable lookup (testable).
    pub fn from_lookup(var: impl Fn(&str) -> Option<String>) -> Result<Self> {
        let get = |k: &str| {
            var(k)
                .map(|v| v.trim().to_owned())
                .filter(|v| !v.is_empty())
        };
        let flag = |k: &str| {
            get(k).is_some_and(|v| matches!(v.to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
        };
        let num = |k: &str| {
            get(k)
                .and_then(|v| v.parse::<u64>().ok())
                .filter(|n| *n > 0)
        };
        let backend = match get("STORAGE_BACKEND")
            .map(|b| b.to_ascii_lowercase())
            .as_deref()
        {
            None | Some("local") | Some("disk") | Some("fs") => BackendConfig::Local {
                dir: PathBuf::from(get("UPLOAD_DIR").unwrap_or_else(|| DEFAULT_DIR.into())),
            },
            Some("s3") => BackendConfig::S3(S3Config {
                bucket: get("S3_BUCKET")
                    .ok_or_else(|| Error::Invalid("STORAGE_BACKEND=s3 needs S3_BUCKET".into()))?,
                region: get("S3_REGION"),
                endpoint: get("S3_ENDPOINT"),
                access_key_id: get("S3_ACCESS_KEY_ID"),
                secret_access_key: get("S3_SECRET_ACCESS_KEY"),
                session_token: get("S3_SESSION_TOKEN"),
                path_style: flag("S3_FORCE_PATH_STYLE"),
                allow_http: flag("S3_ALLOW_HTTP"),
                prefix: get("S3_PREFIX")
                    .map(|p| p.trim_matches('/').to_owned())
                    .unwrap_or_default(),
            }),
            Some(other) => {
                return Err(Error::Invalid(format!(
                    "unknown STORAGE_BACKEND {other:?} (use local or s3)"
                )));
            }
        };
        let mut image = ImageLimits::default();
        if let Some(n) = num("IMAGE_MAX_PIXELS") {
            image.max_pixels = n;
        }
        if let Some(n) = num("IMAGE_MAX_DIMENSION") {
            image.max_dimension = n.min(u64::from(u32::MAX)) as u32;
        }
        if let Some(list) = get("IMAGE_THUMBNAIL_SIZES") {
            let mut sizes: Vec<u32> = list
                .split(',')
                .filter_map(|s| s.trim().parse().ok())
                .filter(|n| (16..=4096).contains(n))
                .collect();
            sizes.sort_unstable();
            sizes.dedup();
            image.thumbnail_sizes = sizes;
        }
        Ok(Self {
            backend,
            url_prefix: get("UPLOAD_URL_PREFIX")
                .map(|p| p.trim_end_matches('/').to_owned())
                .filter(|p| p.starts_with('/') && p.len() > 1 && !p.starts_with("//"))
                .unwrap_or_else(|| DEFAULT_URL_PREFIX.into()),
            max_bytes: num("UPLOAD_MAX_BYTES").map_or(DEFAULT_MAX_BYTES, |n| n as usize),
            image_max_bytes: num("IMAGE_UPLOAD_MAX_BYTES")
                .map_or(DEFAULT_IMAGE_MAX_BYTES, |n| n as usize),
            image,
            presign_secs: num("S3_PRESIGNED_DOWNLOAD_SECS")
                .unwrap_or(0)
                .min(7 * 24 * 3600),
        })
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    fn cfg(vars: &[(&str, &str)]) -> Result<MediaConfig> {
        let m: HashMap<String, String> = vars
            .iter()
            .map(|(k, v)| ((*k).into(), (*v).into()))
            .collect();
        MediaConfig::from_lookup(|k| m.get(k).cloned())
    }

    #[test]
    fn reads_env() {
        let d = cfg(&[]).unwrap();
        assert_eq!(
            d.backend,
            BackendConfig::Local {
                dir: DEFAULT_DIR.into()
            }
        );
        assert_eq!(d.url_prefix, "/uploads");
        assert_eq!(d.image.thumbnail_sizes, vec![64, 256, 1024]);

        let s = cfg(&[
            ("STORAGE_BACKEND", "S3"),
            ("S3_BUCKET", "media"),
            ("S3_ENDPOINT", "http://localhost:9000"),
            ("S3_FORCE_PATH_STYLE", "true"),
            ("S3_PREFIX", "/planio/"),
            ("UPLOAD_MAX_BYTES", "2048"),
            ("IMAGE_THUMBNAIL_SIZES", "512, 64,9999,64"),
            ("UPLOAD_URL_PREFIX", "//evil"),
        ])
        .unwrap();
        let BackendConfig::S3(s3) = &s.backend else {
            panic!("s3 expected")
        };
        assert_eq!(s3.bucket, "media");
        assert!(s3.path_style && !s3.allow_http);
        assert_eq!(s3.prefix, "planio");
        assert_eq!(s.max_bytes, 2048);
        assert_eq!(s.image.thumbnail_sizes, vec![64, 512]);
        assert_eq!(s.url_prefix, "/uploads");

        assert!(cfg(&[("STORAGE_BACKEND", "s3")]).is_err());
        assert!(cfg(&[("STORAGE_BACKEND", "ftp")]).is_err());
    }
}
