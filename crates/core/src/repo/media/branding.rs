//! Workspace icons and project covers (`workspace_media`, `project_media`).
//!
//! The image is uploaded first (`POST /api/media/images` with
//! `purpose=workspace_icon|project_cover`, which records a `media_objects` row
//! of that workspace), then set with `setWorkspaceIcon` / `setProjectCover`.
//! Workspace admins change the icon (like renaming the workspace); members
//! (not guests) change project and board covers. `src` must be an object uploaded for that
//! purpose in the same workspace. Clearing (`src = None`) restores the
//! color/icon fallback. A replaced image's bytes are removed.

use serde::{Deserialize, Serialize};

use super::{Media, objects::Purpose};
use crate::{
    Error, Result,
    db::Db,
    repo::{
        collab::roles::{Role, require_role},
        util::ensure_member,
    },
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectCover {
    pub project_id: String,
    pub src: String,
}

/// A board card's cover image.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskCover {
    pub task_id: String,
    pub src: String,
}

/// The images of a workspace, its projects and its board cards.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceMedia {
    pub workspace_id: String,
    pub icon_src: Option<String>,
    pub project_covers: Vec<ProjectCover>,
    pub task_covers: Vec<TaskCover>,
}

/// The workspace's icon and project covers.
pub async fn workspace_media(
    db: &Db,
    media: &Media,
    viewer: &str,
    workspace_id: &str,
) -> Result<WorkspaceMedia> {
    ensure_member(db, viewer, workspace_id).await?;
    load(db, media, viewer, workspace_id).await
}

/// Covers of projects and tasks the viewer may not see (private projects,
/// the trash) are left out.
async fn load(db: &Db, media: &Media, viewer: &str, workspace_id: &str) -> Result<WorkspaceMedia> {
    let icon: Option<String> = sqlx::query_scalar(
        "SELECT icon_key FROM workspace_media WHERE workspace_id = $1 AND icon_key IS NOT NULL",
    )
    .bind(workspace_id)
    .fetch_optional(db)
    .await?;
    let covers: Vec<(String, String)> = sqlx::query_as(
        r#"SELECT pm.project_id, pm.cover_key FROM project_media pm
           JOIN projects p ON p.id = pm.project_id
           WHERE pm.workspace_id = $1 AND p.workspace_id = $1 AND pm.cover_key IS NOT NULL
             AND planio_project_visible(p.id, $2)
           ORDER BY pm.project_id"#,
    )
    .bind(workspace_id)
    .bind(viewer)
    .fetch_all(db)
    .await?;
    let task_covers: Vec<(String, String)> = sqlx::query_as(
        "SELECT task_id, media_key FROM task_covers WHERE workspace_id = $1 AND planio_task_visible(task_id, $2) ORDER BY task_id",
    )
    .bind(workspace_id)
    .bind(viewer)
    .fetch_all(db)
    .await?;
    Ok(WorkspaceMedia {
        task_covers: task_covers
            .into_iter()
            .map(|(task_id, key)| TaskCover {
                task_id,
                src: media.url_for(&key),
            })
            .collect(),
        workspace_id: workspace_id.to_owned(),
        icon_src: icon.map(|k| media.url_for(&k)),
        project_covers: covers
            .into_iter()
            .map(|(project_id, key)| ProjectCover {
                project_id,
                src: media.url_for(&key),
            })
            .collect(),
    })
}

/// The key of `src` if it is an object uploaded for `purpose` in `workspace_id`.
async fn uploaded_key(
    db: &Db,
    media: &Media,
    src: &str,
    purpose: Purpose,
    workspace_id: &str,
) -> Result<String> {
    let key = media
        .key_from_src(src)
        .ok_or_else(|| Error::Invalid("src must be an uploaded image".into()))?;
    let ok: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM media_objects WHERE key = $1 AND purpose = $2 AND workspace_id = $3)",
    )
    .bind(&key)
    .bind(purpose.as_str())
    .bind(workspace_id)
    .fetch_one(db)
    .await?;
    if ok {
        Ok(key)
    } else {
        Err(Error::Invalid(
            "src must be an image uploaded for this workspace".into(),
        ))
    }
}

async fn drop_unused(db: &Db, media: &Media, old: Option<String>, new: Option<&str>) {
    if let Some(old) = old
        && Some(old.as_str()) != new
        && let Err(e) = media.remove(db, &old).await
    {
        tracing::warn!(error = %e, key = %old, "removing a replaced image failed");
    }
}

/// Set or clear a workspace's icon. Returns the workspace's media.
pub async fn set_workspace_icon(
    db: &Db,
    media: &Media,
    viewer: &str,
    workspace_id: &str,
    src: Option<&str>,
) -> Result<WorkspaceMedia> {
    // Like renaming the workspace.
    require_role(db, viewer, workspace_id, Role::Admin).await?;
    let key = match src.filter(|s| !s.is_empty()) {
        Some(s) => Some(uploaded_key(db, media, s, Purpose::WorkspaceIcon, workspace_id).await?),
        None => None,
    };
    let old: Option<Option<String>> =
        sqlx::query_scalar("SELECT icon_key FROM workspace_media WHERE workspace_id = $1")
            .bind(workspace_id)
            .fetch_optional(db)
            .await?;
    sqlx::query(
        r#"INSERT INTO workspace_media (workspace_id, icon_key, updated_by) VALUES ($1, $2, $3)
           ON CONFLICT (workspace_id) DO UPDATE
             SET icon_key = EXCLUDED.icon_key, updated_by = EXCLUDED.updated_by, updated_at = now()"#,
    )
    .bind(workspace_id)
    .bind(&key)
    .bind(viewer)
    .execute(db)
    .await?;
    drop_unused(db, media, old.flatten(), key.as_deref()).await;
    load(db, media, viewer, workspace_id).await
}

/// Set or clear a project's cover. Returns the workspace's media.
pub async fn set_project_cover(
    db: &Db,
    media: &Media,
    viewer: &str,
    project_id: &str,
    src: Option<&str>,
) -> Result<WorkspaceMedia> {
    let workspace_id: String =
        sqlx::query_scalar("SELECT workspace_id FROM projects WHERE id = $1")
            .bind(project_id)
            .fetch_optional(db)
            .await?
            .ok_or_else(|| Error::NotFound(format!("projects {project_id}")))?;
    require_role(db, viewer, &workspace_id, Role::Member).await?;
    let key = match src.filter(|s| !s.is_empty()) {
        Some(s) => Some(uploaded_key(db, media, s, Purpose::ProjectCover, &workspace_id).await?),
        None => None,
    };
    let old: Option<Option<String>> =
        sqlx::query_scalar("SELECT cover_key FROM project_media WHERE project_id = $1")
            .bind(project_id)
            .fetch_optional(db)
            .await?;
    sqlx::query(
        r#"INSERT INTO project_media (project_id, workspace_id, cover_key, updated_by) VALUES ($1, $2, $3, $4)
           ON CONFLICT (project_id) DO UPDATE
             SET cover_key = EXCLUDED.cover_key, workspace_id = EXCLUDED.workspace_id,
                 updated_by = EXCLUDED.updated_by, updated_at = now()"#,
    )
    .bind(project_id)
    .bind(&workspace_id)
    .bind(&key)
    .bind(viewer)
    .execute(db)
    .await?;
    drop_unused(db, media, old.flatten(), key.as_deref()).await;
    load(db, media, viewer, &workspace_id).await
}

/// Set or clear a task's board cover: `src` must be an image attachment or a
/// link preview image stored in the task's workspace. Returns the workspace's
/// media.
pub async fn set_task_cover(
    db: &Db,
    media: &Media,
    viewer: &str,
    task_id: &str,
    src: Option<&str>,
) -> Result<WorkspaceMedia> {
    let workspace_id = {
        let mut conn = db.acquire().await?;
        crate::repo::social::task_workspace(&mut conn, viewer, task_id, None).await?
    };
    require_role(db, viewer, &workspace_id, Role::Member).await?;
    match src.filter(|s| !s.is_empty()) {
        Some(s) => {
            let key = media
                .key_from_src(s)
                .ok_or_else(|| Error::Invalid("src must be an uploaded image".into()))?;
            let ok: bool = sqlx::query_scalar(
                r#"SELECT EXISTS (SELECT 1 FROM media_objects
                   WHERE key = $1 AND workspace_id = $2 AND content_type LIKE 'image/%'
                     AND purpose IN ('attachment', 'link_preview'))"#,
            )
            .bind(&key)
            .bind(&workspace_id)
            .fetch_one(db)
            .await?;
            if !ok {
                return Err(Error::Invalid(
                    "the cover must be an image of this workspace".into(),
                ));
            }
            sqlx::query(
                r#"INSERT INTO task_covers (task_id, workspace_id, media_key, updated_by)
                   VALUES ($1, $2, $3, $4)
                   ON CONFLICT (task_id) DO UPDATE SET media_key = EXCLUDED.media_key,
                     workspace_id = EXCLUDED.workspace_id, updated_by = EXCLUDED.updated_by,
                     updated_at = now()"#,
            )
            .bind(task_id)
            .bind(&workspace_id)
            .bind(&key)
            .bind(viewer)
            .execute(db)
            .await?;
        }
        None => {
            sqlx::query("DELETE FROM task_covers WHERE task_id = $1")
                .bind(task_id)
                .execute(db)
                .await?;
        }
    }
    load(db, media, viewer, &workspace_id).await
}

/// The workspace an image upload for `purpose` belongs to, after checking the
/// viewer may upload it: avatars have none; workspace icons and message
/// images need `workspace_id`, project covers `project_id` (membership and
/// role checked).
pub async fn upload_scope(
    db: &Db,
    viewer: &str,
    purpose: Purpose,
    workspace_id: Option<&str>,
    project_id: Option<&str>,
) -> Result<Option<String>> {
    match purpose {
        Purpose::Avatar => Ok(None),
        Purpose::WorkspaceIcon => {
            let ws = workspace_id
                .filter(|w| !w.is_empty())
                .ok_or_else(|| Error::Invalid("workspaceId is required".into()))?;
            require_role(db, viewer, ws, Role::Admin).await?;
            Ok(Some(ws.to_owned()))
        }
        Purpose::ProjectCover => {
            let pid = project_id
                .filter(|p| !p.is_empty())
                .ok_or_else(|| Error::Invalid("projectId is required".into()))?;
            let ws: String = sqlx::query_scalar("SELECT workspace_id FROM projects WHERE id = $1")
                .bind(pid)
                .fetch_optional(db)
                .await?
                .ok_or_else(|| Error::NotFound(format!("projects {pid}")))?;
            require_role(db, viewer, &ws, Role::Member).await?;
            Ok(Some(ws))
        }
        // Messages: any member (guests reply too, see `collab::messages`).
        Purpose::MessageImage => {
            let ws = workspace_id
                .filter(|w| !w.is_empty())
                .ok_or_else(|| Error::Invalid("workspaceId is required".into()))?;
            require_role(db, viewer, ws, Role::Guest).await?;
            Ok(Some(ws.to_owned()))
        }
        _ => Err(Error::Invalid(
            "purpose must be avatar, workspace_icon, project_cover or message_image".into(),
        )),
    }
}

/// An image upload (`POST /api/media/images`).
pub struct UploadImage<'a> {
    pub purpose: Purpose,
    pub workspace_id: Option<&'a str>,
    pub project_id: Option<&'a str>,
    pub original_name: &'a str,
    pub bytes: &'a [u8],
    /// Crop rectangle in the auto-oriented image's pixels (from the client's
    /// crop UI); avatars and icons are made square either way.
    pub crop: Option<super::images::CropRect>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UploadedImage {
    pub src: String,
    pub key: String,
    pub width: u32,
    pub height: u32,
    pub purpose: Purpose,
    pub workspace_id: Option<String>,
}

/// Longest side of a stored avatar / workspace icon and of a project cover.
pub const AVATAR_SIDE: u32 = 512;
pub const COVER_SIDE: u32 = 2048;

/// Check, process (square crop for avatars and icons, downscale) and store an
/// image upload.
pub async fn upload_image(
    db: &Db,
    media: &Media,
    viewer: &str,
    input: UploadImage<'_>,
) -> Result<UploadedImage> {
    let ws = upload_scope(
        db,
        viewer,
        input.purpose,
        input.workspace_id,
        input.project_id,
    )
    .await?;
    let square = matches!(input.purpose, Purpose::Avatar | Purpose::WorkspaceIcon);
    let opts = super::objects::StoreOptions {
        max_bytes: media.cfg.image_max_bytes,
        allow_documents: false,
        image: super::images::ProcessOptions {
            crop: input.crop,
            square,
            max_side: Some(if square { AVATAR_SIDE } else { COVER_SIDE }),
        },
    };
    let (stored, _) = super::objects::store_and_record(
        db,
        media,
        input.original_name,
        input.bytes,
        &opts,
        input.purpose,
        ws.as_deref(),
        Some(viewer),
    )
    .await?;
    Ok(UploadedImage {
        src: stored.src,
        key: stored.key,
        width: stored.width.unwrap_or_default(),
        height: stored.height.unwrap_or_default(),
        purpose: input.purpose,
        workspace_id: ws,
    })
}
