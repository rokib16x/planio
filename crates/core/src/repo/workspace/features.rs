//! Feature bundles per workspace (`workspace_features`, migration 0017).
//! See [`crate::models::features`] for what each bundle covers.

use sqlx::PgConnection;

use crate::{
    Result,
    db::Db,
    models::features::{Bundle, WorkspaceFeatures, normalize_keys},
    repo::collab::roles::{Role, require_role},
};

/// The workspace's choice as `viewer` sees it. A workspace without a row has
/// not been onboarded: only the core is on until its owner picks.
pub async fn get(db: &Db, viewer: &str, workspace_id: &str) -> Result<WorkspaceFeatures> {
    let role = require_role(db, viewer, workspace_id, Role::Guest).await?;
    let row: Option<(Vec<String>,)> =
        sqlx::query_as("SELECT enabled FROM workspace_features WHERE workspace_id = $1")
            .bind(workspace_id)
            .fetch_optional(db)
            .await?;
    let can_manage = role >= Role::Admin;
    Ok(match row {
        Some((enabled,)) => WorkspaceFeatures {
            enabled: normalize_keys(&enabled),
            onboarded: true,
            can_manage,
        },
        None => WorkspaceFeatures {
            enabled: Vec::new(),
            onboarded: false,
            can_manage,
        },
    })
}

/// Save the choice (finishes onboarding). Workspace admins and owners only.
pub async fn set(
    db: &Db,
    viewer: &str,
    workspace_id: &str,
    enabled: &[String],
) -> Result<WorkspaceFeatures> {
    require_role(db, viewer, workspace_id, Role::Admin).await?;
    let enabled = normalize_keys(enabled);
    sqlx::query(
        r#"INSERT INTO workspace_features (workspace_id, enabled, updated_by)
           VALUES ($1, $2, $3)
           ON CONFLICT (workspace_id) DO UPDATE
           SET enabled = EXCLUDED.enabled, updated_by = EXCLUDED.updated_by, updated_at = now()"#,
    )
    .bind(workspace_id)
    .bind(&enabled)
    .bind(viewer)
    .execute(db)
    .await?;
    get(db, viewer, workspace_id).await
}

/// Every bundle on and onboarding done (the demo seed).
pub async fn mark_all_onboarded(conn: &mut PgConnection, workspace_id: &str) -> Result<()> {
    let all: Vec<String> = Bundle::ALL.iter().map(|b| b.key().to_owned()).collect();
    sqlx::query(
        r#"INSERT INTO workspace_features (workspace_id, enabled) VALUES ($1, $2)
           ON CONFLICT (workspace_id) DO UPDATE SET enabled = EXCLUDED.enabled"#,
    )
    .bind(workspace_id)
    .bind(&all)
    .execute(&mut *conn)
    .await?;
    Ok(())
}
