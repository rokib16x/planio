//! Favorite projects and workspaces (sidebar stars). Personal data: every
//! operation acts on the viewer's own favorites only.

use super::{create, ensure_member, ensure_self, project_workspace};
use crate::{
    Error, Result,
    db::Db,
    models::{FavoriteProject, FavoriteWorkspace},
};

/// `favoriteProjectIds(teammateId)`: the teammate's favorite project ids.
pub async fn favorite_project_ids(db: &Db, teammate_id: &str) -> Result<Vec<String>> {
    Ok(sqlx::query_scalar(
        "SELECT project_id FROM favorite_projects WHERE teammate_id = $1 ORDER BY id",
    )
    .bind(teammate_id)
    .fetch_all(db)
    .await?)
}

/// `favoriteWorkspaceIds(teammateId, workspaceId)`: the teammate's favorite
/// workspace ids, restricted to `workspaceId` when given.
pub async fn favorite_workspace_ids(
    db: &Db,
    teammate_id: &str,
    workspace_id: Option<&str>,
) -> Result<Vec<String>> {
    Ok(sqlx::query_scalar(
        r#"SELECT workspace_id FROM favorite_workspaces
           WHERE teammate_id = $1 AND ($2::text IS NULL OR workspace_id = $2) ORDER BY id"#,
    )
    .bind(teammate_id)
    .bind(workspace_id)
    .fetch_all(db)
    .await?)
}

/// `createFavoriteProject`. Returns the row and the teammate's favorite
/// project ids afterwards (the `favoriteProjectIdsUpdated` payload).
/// Idempotent: an existing favorite is returned instead of a duplicate.
pub async fn create_favorite_project(
    db: &Db,
    viewer: &str,
    project_id: &str,
    teammate_id: &str,
) -> Result<(FavoriteProject, Vec<String>)> {
    ensure_self(viewer, teammate_id)?;
    ensure_member(db, viewer, &project_workspace(db, project_id).await?).await?;
    let mut tx = db.begin().await?;
    let existing: Option<FavoriteProject> = sqlx::query_as(
        "SELECT * FROM favorite_projects WHERE project_id = $1 AND teammate_id = $2 ORDER BY id LIMIT 1 FOR UPDATE",
    )
    .bind(project_id)
    .bind(teammate_id)
    .fetch_optional(&mut *tx)
    .await?;
    let row = match existing {
        Some(row) => row,
        None => {
            create::<FavoriteProject>(
                &mut tx,
                vec![
                    ("project_id", project_id.into()),
                    ("teammate_id", teammate_id.into()),
                ],
            )
            .await?
        }
    };
    tx.commit().await?;
    Ok((row, favorite_project_ids(db, teammate_id).await?))
}

/// `deleteFavoriteProject`. Returns the deleted row and the remaining ids.
pub async fn delete_favorite_project(
    db: &Db,
    viewer: &str,
    project_id: &str,
    teammate_id: &str,
) -> Result<(FavoriteProject, Vec<String>)> {
    ensure_self(viewer, teammate_id)?;
    let mut tx = db.begin().await?;
    let rows: Vec<FavoriteProject> = sqlx::query_as(
        "DELETE FROM favorite_projects WHERE project_id = $1 AND teammate_id = $2 RETURNING *",
    )
    .bind(project_id)
    .bind(teammate_id)
    .fetch_all(&mut *tx)
    .await?;
    let row = rows
        .into_iter()
        .min_by(|a, b| a.id.cmp(&b.id))
        .ok_or_else(|| Error::NotFound(format!("favorite project {project_id}")))?;
    tx.commit().await?;
    Ok((row, favorite_project_ids(db, teammate_id).await?))
}

/// `createFavoriteWorkspace`. Returns the row and
/// `favoriteWorkspaceIds(teammateId, workspaceId)` afterwards (the
/// `favoriteWorkspaceIdsUpdated` payload). Idempotent like projects.
pub async fn create_favorite_workspace(
    db: &Db,
    viewer: &str,
    workspace_id: &str,
    teammate_id: &str,
) -> Result<(FavoriteWorkspace, Vec<String>)> {
    ensure_self(viewer, teammate_id)?;
    ensure_member(db, viewer, workspace_id).await?;
    let mut tx = db.begin().await?;
    let existing: Option<FavoriteWorkspace> = sqlx::query_as(
        "SELECT * FROM favorite_workspaces WHERE workspace_id = $1 AND teammate_id = $2 ORDER BY id LIMIT 1 FOR UPDATE",
    )
    .bind(workspace_id)
    .bind(teammate_id)
    .fetch_optional(&mut *tx)
    .await?;
    let row = match existing {
        Some(row) => row,
        None => {
            create::<FavoriteWorkspace>(
                &mut tx,
                vec![
                    ("workspace_id", workspace_id.into()),
                    ("teammate_id", teammate_id.into()),
                ],
            )
            .await?
        }
    };
    tx.commit().await?;
    Ok((
        row,
        favorite_workspace_ids(db, teammate_id, Some(workspace_id)).await?,
    ))
}

/// `deleteFavoriteWorkspace`. Returns the deleted row and the remaining ids
/// for that workspace.
pub async fn delete_favorite_workspace(
    db: &Db,
    viewer: &str,
    workspace_id: &str,
    teammate_id: &str,
) -> Result<(FavoriteWorkspace, Vec<String>)> {
    ensure_self(viewer, teammate_id)?;
    let mut tx = db.begin().await?;
    let rows: Vec<FavoriteWorkspace> = sqlx::query_as(
        "DELETE FROM favorite_workspaces WHERE workspace_id = $1 AND teammate_id = $2 RETURNING *",
    )
    .bind(workspace_id)
    .bind(teammate_id)
    .fetch_all(&mut *tx)
    .await?;
    let row = rows
        .into_iter()
        .min_by(|a, b| a.id.cmp(&b.id))
        .ok_or_else(|| Error::NotFound(format!("favorite workspace {workspace_id}")))?;
    tx.commit().await?;
    Ok((
        row,
        favorite_workspace_ids(db, teammate_id, Some(workspace_id)).await?,
    ))
}
