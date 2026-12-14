//! Link attachments (`task_links`, migration `0007`).
//!
//! "Attach a link" stores any http(s) URL with a preview fetched server-side
//! through [`super::ssrf`]: title, description and site name from the page's
//! `<title>` / OpenGraph tags, and its OpenGraph image and favicon downloaded,
//! re-encoded and stored as `link_preview` objects of the workspace (so viewers
//! never load third-party images). Files picked in Dropbox, Google Drive, Box
//! or OneDrive/SharePoint are stored the same way with the picker's name and
//! thumbnail (their pages need a login, so they are not fetched).
//!
//! Members of the task's workspace (not guests) may attach links; the creator, the task's
//! assignee or its creator may delete them (soft delete for Undo; swept after
//! a day with their preview images).

use std::time::Duration;

use bytes::Bytes;
use serde::{Deserialize, Serialize};
use url::Url;

use super::{
    Media,
    images::{self, ProcessOptions},
    objects::{self, Purpose, StoreOptions, Stored},
    ssrf::{self, FetchLimits, Policy},
};
use crate::{Error, Result, db::Db, repo::social::task_workspace};

/// ID prefix of `task_links`.
pub const PREFIX: &str = "0ML";

/// Where a link came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Provider {
    Link,
    Dropbox,
    GoogleDrive,
    Box,
    Onedrive,
}

impl Provider {
    pub fn as_str(self) -> &'static str {
        match self {
            Provider::Link => "link",
            Provider::Dropbox => "dropbox",
            Provider::GoogleDrive => "google_drive",
            Provider::Box => "box",
            Provider::Onedrive => "onedrive",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "link" => Provider::Link,
            "dropbox" => Provider::Dropbox,
            "google_drive" => Provider::GoogleDrive,
            "box" => Provider::Box,
            "onedrive" => Provider::Onedrive,
            _ => return None,
        })
    }

    pub fn label(self) -> &'static str {
        match self {
            Provider::Link => "",
            Provider::Dropbox => "Dropbox",
            Provider::GoogleDrive => "Google Drive",
            Provider::Box => "Box",
            Provider::Onedrive => "OneDrive",
        }
    }
}

/// What a page says about itself.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkPreview {
    /// The URL that answered (after redirects).
    pub url: String,
    pub title: String,
    pub description: String,
    pub site_name: String,
    pub image_url: Option<String>,
    pub favicon_url: Option<String>,
}

/// Row of `task_links`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct TaskLink {
    pub id: String,
    pub task_id: String,
    pub workspace_id: String,
    pub url: String,
    pub title: String,
    pub description: String,
    pub site_name: String,
    pub provider: String,
    pub image_key: Option<String>,
    pub favicon_key: Option<String>,
    pub created_by: String,
    pub created_at: chrono::DateTime<chrono::Utc>,
    pub updated_at: chrono::DateTime<chrono::Utc>,
    pub deleted_at: Option<chrono::DateTime<chrono::Utc>>,
}

// ---------------------------------------------------------------- HTML

fn decode_entities(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let Some(end) = rest[..rest.len().min(12)].find(';') else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let ent = &rest[1..end];
        let ch = match ent {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" | "#39" => Some('\''),
            "nbsp" => Some(' '),
            e if e.starts_with("#x") || e.starts_with("#X") => u32::from_str_radix(&e[2..], 16)
                .ok()
                .and_then(char::from_u32),
            e if e.starts_with('#') => e[1..].parse().ok().and_then(char::from_u32),
            _ => None,
        };
        match ch {
            Some(c) => {
                out.push(c);
                rest = &rest[end + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn clean(s: &str, max: usize) -> String {
    let decoded = decode_entities(s);
    let collapsed: String = decoded
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .filter(|c| !c.is_control())
        .take(max)
        .collect();
    collapsed
}

/// Attributes of one tag starting right after `<name`.
fn attributes(tag: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let b = tag.as_bytes();
    let mut i = 0;
    while i < b.len() {
        while i < b.len() && (b[i].is_ascii_whitespace() || b[i] == b'/') {
            i += 1;
        }
        let start = i;
        while i < b.len() && !b[i].is_ascii_whitespace() && b[i] != b'=' && b[i] != b'/' {
            i += 1;
        }
        if start == i {
            i += 1;
            continue;
        }
        let name = tag[start..i].to_ascii_lowercase();
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        let mut value = String::new();
        if i < b.len() && b[i] == b'=' {
            i += 1;
            while i < b.len() && b[i].is_ascii_whitespace() {
                i += 1;
            }
            if i < b.len() && (b[i] == b'"' || b[i] == b'\'') {
                let q = b[i];
                i += 1;
                let vs = i;
                while i < b.len() && b[i] != q {
                    i += 1;
                }
                value = tag[vs..i].to_owned();
                i += 1;
            } else {
                let vs = i;
                while i < b.len() && !b[i].is_ascii_whitespace() {
                    i += 1;
                }
                value = tag[vs..i].to_owned();
            }
        }
        out.push((name, value));
    }
    out
}

/// Extract a preview from a page's HTML (only the `<head>` matters).
pub fn parse_html(base: &Url, html: &str) -> LinkPreview {
    let lower = html.to_ascii_lowercase();
    let head_end = lower
        .find("</head")
        .or_else(|| lower.find("<body"))
        .unwrap_or(html.len())
        .min(html.len());
    let head = &html[..head_end];
    let lower_head = &lower[..head_end];
    let mut p = LinkPreview {
        url: base.to_string(),
        ..Default::default()
    };
    let (mut og_title, mut og_desc, mut desc, mut og_image, mut tw_image) =
        (None, None, None, None, None);
    let mut icons: Vec<(i32, String)> = Vec::new();
    let mut pos = 0;
    while let Some(off) = lower_head[pos..].find('<') {
        let start = pos + off + 1;
        let Some(end_off) = lower_head[start..].find('>') else {
            break;
        };
        let end = start + end_off;
        let inner = &head[start..end];
        let lname: String = inner
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric())
            .collect::<String>()
            .to_ascii_lowercase();
        match lname.as_str() {
            "title" if p.title.is_empty() => {
                if let Some(close) = lower_head[end..].find("</title") {
                    p.title = clean(&head[end + 1..end + close], 300);
                }
            }
            "meta" => {
                let attrs = attributes(&inner[4..]);
                let get = |k: &str| attrs.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
                let key = get("property")
                    .or_else(|| get("name"))
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                let content = get("content").unwrap_or_default().to_owned();
                match key.as_str() {
                    "og:title" | "twitter:title" if og_title.is_none() => og_title = Some(content),
                    "og:description" | "twitter:description" if og_desc.is_none() => {
                        og_desc = Some(content)
                    }
                    "description" if desc.is_none() => desc = Some(content),
                    "og:site_name" => p.site_name = clean(&content, 120),
                    "og:image" | "og:image:url" | "og:image:secure_url" if og_image.is_none() => {
                        og_image = Some(content)
                    }
                    "twitter:image" | "twitter:image:src" if tw_image.is_none() => {
                        tw_image = Some(content)
                    }
                    _ => {}
                }
            }
            "link" => {
                let attrs = attributes(&inner[4..]);
                let get = |k: &str| attrs.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
                let rel = get("rel").unwrap_or_default().to_ascii_lowercase();
                if let Some(href) = get("href") {
                    let rank = if rel.split_whitespace().any(|r| r == "icon") {
                        if href.ends_with(".svg") { 0 } else { 3 }
                    } else if rel.contains("apple-touch-icon") {
                        2
                    } else {
                        -1
                    };
                    if rank > 0 {
                        icons.push((rank, href.to_owned()));
                    }
                }
            }
            _ => {}
        }
        pos = end + 1;
    }
    if let Some(t) = og_title.filter(|t| !t.trim().is_empty()) {
        p.title = clean(&t, 300);
    }
    p.description = clean(&og_desc.or(desc).unwrap_or_default(), 500);
    let abs = |u: &str| {
        base.join(decode_entities(u.trim()).as_str())
            .ok()
            .filter(|u| matches!(u.scheme(), "http" | "https"))
            .map(|u| u.to_string())
    };
    p.image_url = og_image.or(tw_image).and_then(|u| abs(&u));
    icons.sort_by_key(|(r, _)| -r);
    p.favicon_url = icons
        .first()
        .and_then(|(_, h)| abs(h))
        .or_else(|| abs("/favicon.ico"));
    if p.site_name.is_empty() {
        p.site_name = base
            .host_str()
            .unwrap_or_default()
            .trim_start_matches("www.")
            .to_owned();
    }
    p
}

/// A title for a URL that has none: its last path segment or host.
fn fallback_title(url: &Url) -> String {
    let seg = url
        .path_segments()
        .and_then(|mut s| s.rfind(|s| !s.is_empty()).map(str::to_owned))
        .map(|s| decode_percent(&s));
    seg.filter(|s| !s.is_empty())
        .unwrap_or_else(|| url.host_str().unwrap_or_default().to_owned())
}

fn decode_percent(s: &str) -> String {
    url::form_urlencoded::parse(s.replace('+', "%2B").as_bytes())
        .map(|(k, _)| k.into_owned())
        .next()
        .unwrap_or_else(|| s.to_owned())
}

/// Validate a link URL (http/https, ≤ 2048 characters).
pub fn parse_link(url: &str) -> Result<Url> {
    let url = url.trim();
    if url.is_empty() || url.len() > 2048 {
        return Err(Error::Invalid(
            "enter a link of at most 2048 characters".into(),
        ));
    }
    let with_scheme = if url.contains("://") {
        url.to_owned()
    } else {
        format!("https://{url}")
    };
    let parsed =
        Url::parse(&with_scheme).map_err(|_| Error::Invalid("that is not a valid link".into()))?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
        return Err(Error::Invalid(
            "only http and https links can be attached".into(),
        ));
    }
    Ok(parsed)
}

/// Fetch a page's preview (no images are downloaded).
pub async fn preview(url: &str, policy: &Policy) -> Result<LinkPreview> {
    let parsed = parse_link(url)?;
    let res = ssrf::fetch_with(parsed.as_str(), &FetchLimits::default(), policy).await?;
    if !res.status.is_success() {
        return Err(Error::Invalid(format!(
            "the page answered {}",
            res.status.as_u16()
        )));
    }
    if res.content_type.contains("html") || res.content_type.is_empty() {
        let html = String::from_utf8_lossy(&res.body);
        let mut p = parse_html(&res.url, &html);
        if p.title.is_empty() {
            p.title = fallback_title(&res.url);
        }
        Ok(p)
    } else {
        Ok(LinkPreview {
            url: res.url.to_string(),
            title: fallback_title(&res.url),
            site_name: res.url.host_str().unwrap_or_default().to_owned(),
            image_url: res
                .content_type
                .starts_with("image/")
                .then(|| res.url.to_string()),
            ..Default::default()
        })
    }
}

/// Download an image through the SSRF guard and store it as a `link_preview`
/// object of `workspace_id` (re-encoded, at most `max_side` px). `None` on
/// any failure: previews are best effort.
pub async fn store_remote_image(
    db: &Db,
    media: &Media,
    workspace_id: &str,
    url: &str,
    max_side: u32,
    favicon: bool,
    policy: &Policy,
) -> Option<String> {
    let limits = FetchLimits {
        max_bytes: if favicon { 512 * 1024 } else { 5 * 1024 * 1024 },
        timeout: Duration::from_secs(8),
        max_redirects: 5,
        truncate: false,
    };
    let res = ssrf::fetch_with(url, &limits, policy).await.ok()?;
    if !res.status.is_success() || res.body.is_empty() {
        return None;
    }
    let body = res.body;
    let stored = if favicon {
        let limits = media.cfg.image.clone();
        let encoded = tokio::task::spawn_blocking(move || images::favicon(&body, &limits))
            .await
            .ok()?
            .ok()?;
        let key = format!("{}.png", ulid::Ulid::new().to_string().to_lowercase());
        media
            .storage
            .put(&key, Bytes::from(encoded.bytes), "image/png")
            .await
            .ok()?;
        Stored {
            src: media.url_for(&key),
            key,
            name: "favicon.png".into(),
            kind: super::FileKind::Image,
            content_type: "image/png".into(),
            size: 0,
            width: Some(encoded.width),
            height: Some(encoded.height),
            animated: false,
            thumbnails: Vec::new(),
        }
    } else {
        let opts = StoreOptions {
            max_bytes: 5 * 1024 * 1024,
            allow_documents: false,
            image: ProcessOptions {
                max_side: Some(max_side),
                ..Default::default()
            },
        };
        media.store("preview", &body, &opts).await.ok()?
    };
    let mut conn = db.acquire().await.ok()?;
    match objects::record(
        &mut conn,
        &stored,
        Purpose::LinkPreview,
        Some(workspace_id),
        None,
    )
    .await
    {
        Ok(_) => Some(stored.key),
        Err(_) => {
            media.discard(&stored).await;
            None
        }
    }
}

// ---------------------------------------------------------------- rows

pub struct CreateTaskLink {
    pub task_id: String,
    /// Only this workspace qualifies (the client's current one), if given.
    pub workspace_id: Option<String>,
    pub url: String,
    /// Required for picker links; overrides the fetched title otherwise.
    pub title: Option<String>,
    pub provider: Provider,
    /// A picker's thumbnail URL (fetched through the SSRF guard).
    pub thumbnail_url: Option<String>,
}

/// Attach a link to a task (see the module docs).
pub async fn create(
    db: &Db,
    media: &Media,
    viewer: &str,
    input: CreateTaskLink,
    policy: &Policy,
) -> Result<TaskLink> {
    let url = parse_link(&input.url)?;
    let ws = {
        let mut conn = db.acquire().await?;
        task_workspace(
            &mut conn,
            viewer,
            &input.task_id,
            input.workspace_id.as_deref(),
        )
        .await?
    };
    // Guests are read-mostly.
    crate::repo::collab::roles::require_role(
        db,
        viewer,
        &ws,
        crate::repo::collab::roles::Role::Member,
    )
    .await?;
    let given_title = input
        .title
        .as_deref()
        .map(|t| clean(t, 300))
        .filter(|t| !t.is_empty());
    let (mut title, mut description) = (String::new(), String::new());
    let mut site_name = input.provider.label().to_owned();
    let (mut image_key, mut favicon_key) = (None, None);
    if input.provider == Provider::Link {
        match preview(url.as_str(), policy).await {
            Ok(p) => {
                title = p.title;
                description = p.description;
                site_name = p.site_name;
                if let Some(img) = &p.image_url {
                    image_key = store_remote_image(db, media, &ws, img, 1024, false, policy).await;
                }
                if let Some(icon) = &p.favicon_url {
                    favicon_key = store_remote_image(db, media, &ws, icon, 64, true, policy).await;
                }
            }
            Err(e) => {
                // Unreachable pages are still attached (as a plain link) unless
                // the address itself is not allowed.
                if matches!(&e, Error::Invalid(m) if m.contains("can't be fetched")) {
                    return Err(e);
                }
                title = fallback_title(&url);
                site_name = url
                    .host_str()
                    .unwrap_or_default()
                    .trim_start_matches("www.")
                    .into();
            }
        }
    } else {
        if let Some(t) = input.thumbnail_url.as_deref().filter(|t| !t.is_empty()) {
            image_key = store_remote_image(db, media, &ws, t, 1024, false, policy).await;
        }
    }
    if let Some(t) = given_title {
        title = t;
    }
    if title.is_empty() {
        title = fallback_title(&url);
    }
    let row: TaskLink = sqlx::query_as(
        r#"INSERT INTO task_links
             (id, task_id, workspace_id, url, title, description, site_name, provider, image_key, favicon_key, created_by)
           VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)
           RETURNING *"#,
    )
    .bind(crate::id::new_id(PREFIX))
    .bind(&input.task_id)
    .bind(&ws)
    .bind(url.as_str())
    .bind(title.chars().take(512).collect::<String>())
    .bind(description)
    .bind(site_name.chars().take(255).collect::<String>())
    .bind(input.provider.as_str())
    .bind(&image_key)
    .bind(&favicon_key)
    .bind(viewer)
    .fetch_one(db)
    .await?;
    Ok(row)
}

/// Links of a task the viewer can see (oldest first).
pub async fn for_task(db: &Db, viewer: &str, task_id: &str) -> Result<Vec<TaskLink>> {
    let ws = {
        let mut conn = db.acquire().await?;
        task_workspace(&mut conn, viewer, task_id, None).await?
    };
    crate::repo::planning::ensure_task_visible(db, viewer, task_id).await?;
    Ok(sqlx::query_as(
        r#"SELECT * FROM task_links
           WHERE task_id = $1 AND workspace_id = $2 AND deleted_at IS NULL
           ORDER BY created_at, id"#,
    )
    .bind(task_id)
    .bind(ws)
    .fetch_all(db)
    .await?)
}

/// Links in a workspace, optionally of one project's tasks or of one
/// teammate's My Tasks (newest first; for the Files views).
pub async fn for_workspace(
    db: &Db,
    viewer: &str,
    workspace_id: &str,
    project_id: Option<&str>,
    teammate_id: Option<&str>,
) -> Result<Vec<TaskLink>> {
    crate::repo::util::ensure_member(db, viewer, workspace_id).await?;
    Ok(sqlx::query_as(
        r#"SELECT l.* FROM task_links l
           WHERE l.workspace_id = $1 AND l.deleted_at IS NULL
             AND planio_task_visible(l.task_id, $4)
             AND ($2::text IS NULL OR EXISTS (
                   SELECT 1 FROM project_tasks pt WHERE pt.task_id = l.task_id AND pt.project_id = $2))
             AND ($3::text IS NULL OR EXISTS (
                   SELECT 1 FROM teammate_tasks tt
                   WHERE tt.task_id = l.task_id AND tt.teammate_id = $3 AND tt.workspace_id = $1))
           ORDER BY l.created_at DESC, l.id
           LIMIT 500"#,
    )
    .bind(workspace_id)
    .bind(project_id)
    .bind(teammate_id)
    .bind(viewer)
    .fetch_all(db)
    .await?)
}

async fn may_delete(db: &Db, viewer: &str, link: &TaskLink) -> Result<()> {
    crate::repo::util::ensure_member(db, viewer, &link.workspace_id).await?;
    if link.created_by == viewer {
        return Ok(());
    }
    let ok: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM tasks WHERE id = $1 AND (created_by = $2 OR assignee_id = $2))",
    )
    .bind(&link.task_id)
    .bind(viewer)
    .fetch_one(db)
    .await?;
    if ok { Ok(()) } else { Err(Error::Forbidden) }
}

async fn find(db: &Db, id: &str) -> Result<TaskLink> {
    sqlx::query_as("SELECT * FROM task_links WHERE id = $1")
        .bind(id)
        .fetch_optional(db)
        .await?
        .ok_or_else(|| Error::NotFound(format!("task_links {id}")))
}

/// Delete (for Undo: soft) a link. `workspace_id` must be the link's.
pub async fn delete(db: &Db, viewer: &str, id: &str, workspace_id: &str) -> Result<TaskLink> {
    let link = find(db, id).await?;
    if link.workspace_id != workspace_id {
        return Err(Error::Forbidden);
    }
    may_delete(db, viewer, &link).await?;
    if link.deleted_at.is_some() {
        return Err(Error::NotFound(format!("task_links {id}")));
    }
    Ok(
        sqlx::query_as("UPDATE task_links SET deleted_at = now() WHERE id = $1 RETURNING *")
            .bind(id)
            .fetch_one(db)
            .await?,
    )
}

/// Undo [`delete`].
pub async fn undelete(db: &Db, viewer: &str, id: &str, workspace_id: &str) -> Result<TaskLink> {
    let link = find(db, id).await?;
    if link.workspace_id != workspace_id {
        return Err(Error::Forbidden);
    }
    may_delete(db, viewer, &link).await?;
    if link.deleted_at.is_none() {
        return Err(Error::NotFound(format!("deleted task_links {id}")));
    }
    Ok(sqlx::query_as(
        "UPDATE task_links SET deleted_at = NULL, updated_at = now() WHERE id = $1 RETURNING *",
    )
    .bind(id)
    .fetch_one(db)
    .await?)
}

/// Remove links deleted more than `older_than` ago and their preview images.
pub async fn sweep_deleted(db: &Db, media: &Media, older_than: Duration) -> Result<usize> {
    let rows: Vec<TaskLink> = sqlx::query_as(
        r#"DELETE FROM task_links
           WHERE deleted_at < now() - make_interval(secs => $1)
           RETURNING *"#,
    )
    .bind(older_than.as_secs_f64())
    .fetch_all(db)
    .await?;
    for r in &rows {
        for key in [&r.image_key, &r.favicon_key].into_iter().flatten() {
            let still: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM task_links WHERE image_key = $1 OR favicon_key = $1)",
            )
            .bind(key)
            .fetch_one(db)
            .await?;
            if !still {
                media.remove(db, key).await?;
            }
        }
    }
    Ok(rows.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_open_graph() {
        let base = Url::parse("https://www.example.com/blog/post").unwrap();
        let html = r#"<!doctype html><html><head>
            <meta charset="utf-8">
            <title> Plain   title &amp; more </title>
            <meta property="og:title" content="OG &quot;Title&quot;">
            <meta name=description content='A page about &lt;things&gt;'>
            <meta property="og:image" content="/img/cover.png?x=1&amp;y=2">
            <link rel="shortcut icon" href="/fav.ico">
            <link rel="apple-touch-icon" href="https://cdn.example.com/touch.png">
            </head><body><meta property="og:title" content="ignored"></body></html>"#;
        let p = parse_html(&base, html);
        assert_eq!(p.title, "OG \"Title\"");
        assert_eq!(p.description, "A page about <things>");
        assert_eq!(p.site_name, "example.com");
        assert_eq!(
            p.image_url.as_deref(),
            Some("https://www.example.com/img/cover.png?x=1&y=2")
        );
        assert_eq!(
            p.favicon_url.as_deref(),
            Some("https://www.example.com/fav.ico")
        );

        let bare = parse_html(&base, "<title>Only</title>");
        assert_eq!(bare.title, "Only");
        assert_eq!(
            bare.favicon_url.as_deref(),
            Some("https://www.example.com/favicon.ico")
        );
        // javascript: images are dropped.
        let js = parse_html(
            &base,
            r#"<meta property="og:image" content="javascript:alert(1)">"#,
        );
        assert!(js.image_url.is_none());
    }

    #[test]
    fn validates_links() {
        assert_eq!(
            parse_link("example.com/a b").unwrap().as_str(),
            "https://example.com/a%20b"
        );
        assert!(parse_link("javascript:alert(1)").is_err());
        assert!(parse_link("ftp://x/").is_err());
        assert!(parse_link("").is_err());
        assert_eq!(
            fallback_title(&Url::parse("https://x.com/docs/My%20File.pdf").unwrap()),
            "My File.pdf"
        );
    }
}
