//! Media over HTTP:
//! - `POST /api/files`: task attachment upload (multipart `file`, `taskId`,
//!   `taskFeedId`, optional `projectId`, `requestId`) → the `TaskFile` row;
//! - `POST /api/media/images`: avatar / workspace icon / project cover /
//!   message image upload (multipart `file`, `purpose`, `workspaceId` or
//!   `projectId`, optional crop
//!   `cropX`, `cropY`, `cropWidth`, `cropHeight`) → `{ src, key, width, height }`;
//! - `GET <UPLOAD_URL_PREFIX>/{key}[?w=<size>][&download=1]`: authorized
//!   download (signed-in members of the owning workspace; avatars: any
//!   signed-in teammate), streamed from the storage backend or, with
//!   `S3_PRESIGNED_DOWNLOAD_SECS`, redirected to a short-lived presigned URL.
//!   `w` picks the smallest generated thumbnail at least that large;
//! - `GET /api/media/oauth/box`: Box OAuth callback for the Box Content Picker;
//! - `GET /api/media/pickers/onedrive`: redirect page of the OneDrive/SharePoint
//!   picker.

use std::time::Duration;

use axum::{
    Json, Router,
    body::Body,
    extract::{DefaultBodyLimit, Multipart, Path, Query, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{Html, IntoResponse, Response},
    routing::{get, post},
};
use planio_api::domains::social::task_files::TASK_FILE_CREATED;
use planio_core::{
    Error, auth,
    repo::{
        media::{
            Media, access, branding,
            detect::content_type_for_key,
            images::CropRect,
            objects::Purpose,
            providers,
            storage::{BackendKind, valid_original_key},
        },
        social::files::{self, UploadTaskFile},
    },
};
use serde::Deserialize;

use crate::{AppState, auth_routes::ApiError};

pub fn router(media: &Media) -> Router<AppState> {
    let prefix = media.cfg.url_prefix.trim_end_matches('/').to_owned();
    Router::new()
        .route(
            "/api/files",
            // A little headroom over the file limit for the multipart framing.
            post(upload).layer(DefaultBodyLimit::max(media.cfg.max_bytes + 64 * 1024)),
        )
        .route(
            "/api/media/images",
            post(upload_image).layer(DefaultBodyLimit::max(media.cfg.image_max_bytes + 64 * 1024)),
        )
        .route("/api/media/oauth/box", get(box_callback))
        .route("/api/media/pickers/onedrive", get(onedrive_redirect))
        .route(&format!("{prefix}/{{name}}"), get(download))
}

fn bad(m: &str) -> Error {
    Error::Invalid(m.to_owned())
}

async fn text_field(field: axum::extract::multipart::Field<'_>) -> Result<String, Error> {
    field
        .text()
        .await
        .map(|v| v.chars().take(256).collect())
        .map_err(|e| bad(&e.body_text()))
}

async fn upload(
    State(state): State<AppState>,
    headers: HeaderMap,
    mut form: Multipart,
) -> Result<Response, ApiError> {
    let auth = crate::access::authenticate(&state, &headers).await;
    let viewer = auth.viewer.teammate_id.clone().ok_or(Error::Unauthorized)?;
    if !auth.can_write() {
        return Err(Error::Forbidden.into());
    }
    let (mut task_id, mut project_id, mut task_feed_id) = (None, None, None);
    let mut request_id = String::new();
    let mut file: Option<(String, Vec<u8>)> = None;
    while let Some(field) = form.next_field().await.map_err(|e| bad(&e.body_text()))? {
        let key = field.name().unwrap_or_default().to_owned();
        match key.as_str() {
            "file" => {
                let name = field.file_name().unwrap_or("file").to_owned();
                let bytes = field.bytes().await.map_err(|e| bad(&e.body_text()))?;
                file = Some((name, bytes.to_vec()));
            }
            "taskId" => task_id = Some(text_field(field).await?),
            "projectId" => project_id = Some(text_field(field).await?),
            "taskFeedId" => task_feed_id = Some(text_field(field).await?),
            "requestId" => request_id = text_field(field).await?.chars().take(128).collect(),
            _ => {}
        }
    }
    let (original_name, bytes) = file.ok_or_else(|| bad("missing file"))?;
    let (row, workspace_id) = files::upload_task_file(
        &state.db,
        &state.media,
        &viewer,
        UploadTaskFile {
            task_id: task_id.ok_or_else(|| bad("missing taskId"))?,
            project_id: project_id.unwrap_or_default(),
            task_feed_id: task_feed_id.ok_or_else(|| bad("missing taskFeedId"))?,
            original_name: &original_name,
            bytes: &bytes,
        },
    )
    .await?;
    // Like `createTaskFile`: other clients (not the uploader's `requestId`) add it.
    state
        .bus
        .emit(TASK_FILE_CREATED, &workspace_id, &request_id, &row.id, &row);
    Ok((StatusCode::CREATED, Json(row)).into_response())
}

async fn upload_image(
    State(state): State<AppState>,
    headers: HeaderMap,
    mut form: Multipart,
) -> Result<Response, ApiError> {
    let auth = crate::access::authenticate(&state, &headers).await;
    let viewer = auth.viewer.teammate_id.clone().ok_or(Error::Unauthorized)?;
    if !auth.can_write() {
        return Err(Error::Forbidden.into());
    }
    let (mut purpose, mut workspace_id, mut project_id) = (None, None, None);
    let mut crop = [None::<u32>; 4];
    let mut file: Option<(String, Vec<u8>)> = None;
    while let Some(field) = form.next_field().await.map_err(|e| bad(&e.body_text()))? {
        let key = field.name().unwrap_or_default().to_owned();
        let crop_index = ["cropX", "cropY", "cropWidth", "cropHeight"]
            .iter()
            .position(|k| *k == key);
        match key.as_str() {
            "file" => {
                let name = field.file_name().unwrap_or("image").to_owned();
                let bytes = field.bytes().await.map_err(|e| bad(&e.body_text()))?;
                file = Some((name, bytes.to_vec()));
            }
            "purpose" => purpose = Some(text_field(field).await?),
            "workspaceId" => workspace_id = Some(text_field(field).await?),
            "projectId" => project_id = Some(text_field(field).await?),
            _ if crop_index.is_some() => {
                let v = text_field(field).await?;
                crop[crop_index.unwrap_or_default()] = Some(
                    v.trim()
                        .parse::<f64>()
                        .map_err(|_| bad("invalid crop"))?
                        .max(0.0) as u32,
                );
            }
            _ => {}
        }
    }
    let purpose = purpose
        .as_deref()
        .and_then(Purpose::parse)
        .filter(|p| {
            matches!(
                p,
                Purpose::Avatar
                    | Purpose::WorkspaceIcon
                    | Purpose::ProjectCover
                    | Purpose::MessageImage
            )
        })
        .ok_or_else(|| {
            bad("purpose must be avatar, workspace_icon, project_cover or message_image")
        })?;
    let crop = match crop {
        [Some(x), Some(y), Some(width), Some(height)] if width > 0 && height > 0 => {
            Some(CropRect {
                x,
                y,
                width,
                height,
            })
        }
        _ => None,
    };
    let (name, bytes) = file.ok_or_else(|| bad("missing file"))?;
    let out = branding::upload_image(
        &state.db,
        &state.media,
        &viewer,
        branding::UploadImage {
            purpose,
            workspace_id: workspace_id.as_deref(),
            project_id: project_id.as_deref(),
            original_name: &name,
            bytes: &bytes,
            crop,
        },
    )
    .await?;
    Ok((StatusCode::CREATED, Json(out)).into_response())
}

#[derive(Deserialize, Default)]
pub struct DownloadQuery {
    w: Option<u32>,
    download: Option<String>,
}

/// The viewer, refreshing an expired access token from the refresh cookie
/// (images keep loading in a long-open tab); the new cookies are returned to
/// be set on the response.
async fn viewer_or_refresh(state: &AppState, headers: &HeaderMap) -> (Option<String>, Vec<String>) {
    if let Some(id) = crate::viewer_from_headers(state, headers).teammate_id {
        return (Some(id), Vec::new());
    }
    use crate::auth_routes::{REFRESH_COOKIE, cookie};
    let Some(refresh) = cookie(headers, REFRESH_COOKIE) else {
        return (None, Vec::new());
    };
    match auth::refresh_session(&state.db, &state.keys, refresh).await {
        Ok(tokens) => {
            let id = state
                .keys
                .verify_access_token(&tokens.access_token)
                .ok()
                .map(|c| c.sub);
            (
                id,
                crate::auth_routes::cookie_values(state, &tokens).to_vec(),
            )
        }
        Err(_) => (None, Vec::new()),
    }
}

fn status_of(e: &Error) -> StatusCode {
    match e {
        Error::Unauthorized => StatusCode::UNAUTHORIZED,
        Error::Forbidden => StatusCode::FORBIDDEN,
        Error::NotFound(_) | Error::Invalid(_) => StatusCode::NOT_FOUND,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    }
}

/// `attachment; filename*=UTF-8''…` (RFC 6266 / 5987).
fn disposition(kind: &str, name: &str) -> HeaderValue {
    let mut enc = String::new();
    for b in name.bytes() {
        if b.is_ascii_alphanumeric() || b"!#$&+-.^_`|~".contains(&b) {
            enc.push(b as char);
        } else {
            enc.push_str(&format!("%{b:02X}"));
        }
    }
    HeaderValue::from_str(&if enc.is_empty() {
        kind.to_owned()
    } else {
        format!("{kind}; filename*=UTF-8''{enc}")
    })
    .unwrap_or_else(|_| HeaderValue::from_static("attachment"))
}

async fn download(
    State(state): State<AppState>,
    Path(name): Path<String>,
    Query(q): Query<DownloadQuery>,
    headers: HeaderMap,
) -> Response {
    let media = &state.media;
    if !valid_original_key(&name) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let (viewer, set_cookies) = viewer_or_refresh(&state, &headers).await;
    let with_cookies = |mut res: Response| {
        for c in &set_cookies {
            if let Ok(v) = HeaderValue::from_str(c) {
                res.headers_mut().append(header::SET_COOKIE, v);
            }
        }
        res.headers_mut().insert(
            header::VARY,
            HeaderValue::from_static("Cookie, Authorization"),
        );
        res
    };
    let authorized = match access::authorize(&state.db, media, viewer.as_deref(), &name).await {
        Ok(a) => a,
        Err(e) => {
            let status = status_of(&e);
            if status == StatusCode::INTERNAL_SERVER_ERROR {
                tracing::warn!(error = %e, "authorizing a download failed");
            }
            let mut res = status.into_response();
            res.headers_mut()
                .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            return with_cookies(res);
        }
    };
    let obj = authorized.object.as_ref();
    let (key, content_type) = match (q.w, obj) {
        (Some(w), Some(o)) => match o.variant_for(w) {
            Some(t) => (t.key.clone(), t.content_type.clone()),
            None => (name.clone(), o.content_type.clone()),
        },
        (_, Some(o)) => (name.clone(), o.content_type.clone()),
        _ => (name.clone(), content_type_for_key(&name).to_owned()),
    };
    let is_image = content_type.starts_with("image/");
    let etag = format!("\"{key}\"");
    let cache = HeaderValue::from_static("private, max-age=3600");
    if headers
        .get(header::IF_NONE_MATCH)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.split(',').any(|t| t.trim() == etag))
    {
        let mut res = StatusCode::NOT_MODIFIED.into_response();
        res.headers_mut().insert(header::CACHE_CONTROL, cache);
        if let Ok(v) = HeaderValue::from_str(&etag) {
            res.headers_mut().insert(header::ETAG, v);
        }
        return with_cookies(res);
    }

    if media.cfg.presign_secs > 0 && media.storage.kind() == BackendKind::S3 {
        match media
            .storage
            .presigned_get(&key, Duration::from_secs(media.cfg.presign_secs))
            .await
        {
            Ok(Some(url)) => {
                let mut res = StatusCode::FOUND.into_response();
                if let Ok(v) = HeaderValue::from_str(&url) {
                    res.headers_mut().insert(header::LOCATION, v);
                }
                res.headers_mut().insert(
                    header::CACHE_CONTROL,
                    HeaderValue::from_static("private, no-store"),
                );
                return with_cookies(res);
            }
            Ok(None) => {}
            Err(e) => tracing::warn!(error = %e, "presigning a download failed; streaming"),
        }
    }

    let object = match media.storage.get(&key).await {
        Ok(Some(o)) => o,
        Ok(None) => return with_cookies(StatusCode::NOT_FOUND.into_response()),
        Err(e) => {
            tracing::warn!(error = %e, "reading a stored file failed");
            return with_cookies(StatusCode::INTERNAL_SERVER_ERROR.into_response());
        }
    };
    let mut res = Response::new(Body::from_stream(object.stream));
    let h = res.headers_mut();
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_str(&content_type)
            .unwrap_or_else(|_| HeaderValue::from_static("application/octet-stream")),
    );
    h.insert(header::CONTENT_LENGTH, HeaderValue::from(object.size));
    h.insert(
        "x-content-type-options",
        HeaderValue::from_static("nosniff"),
    );
    h.insert(header::CACHE_CONTROL, cache);
    if let Ok(v) = HeaderValue::from_str(&etag) {
        h.insert(header::ETAG, v);
    }
    // Never run anything a stored file might contain if opened directly.
    h.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(
            "default-src 'none'; img-src 'self'; style-src 'unsafe-inline'; sandbox",
        ),
    );
    h.insert(
        "cross-origin-resource-policy",
        HeaderValue::from_static("same-origin"),
    );
    let display = obj.map(|o| o.name.as_str()).unwrap_or_default();
    let forced = q.download.as_deref().is_some_and(|d| d != "0");
    if !is_image || forced {
        h.insert(
            header::CONTENT_DISPOSITION,
            disposition("attachment", display),
        );
    } else {
        h.insert(header::CONTENT_DISPOSITION, disposition("inline", display));
    }
    with_cookies(res)
}

#[derive(Deserialize)]
pub struct OAuthCallback {
    code: Option<String>,
    state: Option<String>,
    error: Option<String>,
}

/// A page that hands `payload` to the opener (same origin only) and closes.
fn post_to_opener(payload: serde_json::Value) -> Response {
    let json = payload.to_string().replace("</", "<\\/");
    let html = format!(
        "<!doctype html><meta charset=utf-8><title>Planio</title><script>\
         (function(){{var d={json};try{{if(window.opener)window.opener.postMessage(d,location.origin);}}catch(e){{}}window.close();}})();\
         </script><p>You can close this window.</p>"
    );
    let mut res = Html(html).into_response();
    res.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    res.headers_mut().insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    res
}

/// Box OAuth redirect: exchange the code (with the server's client secret) for
/// a short-lived access token and pass it to the picker window that opened us.
async fn box_callback(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<OAuthCallback>,
) -> Response {
    let st = q.state.clone().unwrap_or_default();
    let fail = |m: &str| {
        post_to_opener(serde_json::json!({ "type": "planio-box-token", "state": st, "error": m }))
    };
    if crate::viewer_from_headers(&state, &headers)
        .teammate_id
        .is_none()
    {
        return fail("Sign in to Planio first.");
    }
    if let Some(e) = q.error {
        return fail(&e);
    }
    let Some(code) = q.code else {
        return fail("Box did not return an authorization code.");
    };
    match providers::box_exchange_code(&code).await {
        Ok(token) => post_to_opener(serde_json::json!({
            "type": "planio-box-token",
            "state": q.state.unwrap_or_default(),
            "token": token,
        })),
        Err(e) => fail(&e.to_string()),
    }
}

/// The OneDrive/SharePoint picker (v7.2) needs a same-origin redirect page
/// that loads its SDK.
async fn onedrive_redirect() -> Response {
    let mut res = Html(
        "<!doctype html><meta charset=utf-8><title>OneDrive</title>\
         <script type=\"text/javascript\" src=\"https://js.live.net/v7.2/OneDrive.js\"></script>",
    )
    .into_response();
    res.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    res
}
