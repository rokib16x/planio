//! Inbox additions: per-teammate read state ("Unread only") and "Archive all".

use super::roles::{Role, require_role};
use crate::{Result, db::Db, repo::workspace::activities};

/// Ids of the workspace's Inbox entries (live and archived) the viewer has read.
pub async fn read_activity_ids(db: &Db, viewer: &str, workspace_id: &str) -> Result<Vec<String>> {
    require_role(db, viewer, workspace_id, Role::Guest).await?;
    Ok(sqlx::query_scalar(
        r#"SELECT r.activity_id FROM activity_reads r
           WHERE r.teammate_id = $1 AND r.activity_id IN (
             SELECT id FROM task_activities WHERE workspace_id = $2
             UNION SELECT id FROM workspace_activities WHERE workspace_id = $2
             UNION SELECT id FROM archived_task_activities WHERE workspace_id = $2
             UNION SELECT id FROM archived_workspace_activities WHERE workspace_id = $2)
           ORDER BY r.activity_id"#,
    )
    .bind(viewer)
    .bind(workspace_id)
    .fetch_all(db)
    .await?)
}

/// Mark entries of the workspace read (`read`) or unread for the viewer.
/// Ids that are not entries of the workspace are ignored. Returns the ids changed.
pub async fn set_read(
    db: &Db,
    viewer: &str,
    workspace_id: &str,
    ids: &[String],
    read: bool,
) -> Result<Vec<String>> {
    require_role(db, viewer, workspace_id, Role::Guest).await?;
    let valid: Vec<String> = sqlx::query_scalar(
        r#"SELECT id FROM (
             SELECT id FROM task_activities WHERE workspace_id = $1
             UNION SELECT id FROM workspace_activities WHERE workspace_id = $1
             UNION SELECT id FROM archived_task_activities WHERE workspace_id = $1
             UNION SELECT id FROM archived_workspace_activities WHERE workspace_id = $1) a
           WHERE id = ANY($2) ORDER BY id"#,
    )
    .bind(workspace_id)
    .bind(ids)
    .fetch_all(db)
    .await?;
    if read {
        sqlx::query(
            "INSERT INTO activity_reads (teammate_id, activity_id) SELECT $1, unnest($2::text[]) ON CONFLICT DO NOTHING",
        )
        .bind(viewer)
        .bind(&valid)
        .execute(db)
        .await?;
    } else {
        sqlx::query("DELETE FROM activity_reads WHERE teammate_id = $1 AND activity_id = ANY($2)")
            .bind(viewer)
            .bind(&valid)
            .execute(db)
            .await?;
    }
    Ok(valid)
}

/// Archive every Inbox entry of the workspace (members only). Returns the
/// archived entries.
pub async fn archive_all(
    db: &Db,
    viewer: &str,
    workspace_id: &str,
) -> Result<Vec<activities::ActivityEntry>> {
    require_role(db, viewer, workspace_id, Role::Guest).await?;
    let mut out = Vec::new();
    for e in activities::activities(db, viewer, workspace_id).await? {
        match activities::set_archived(db, viewer, &e.id, &e.kind, workspace_id, true).await {
            Ok(a) => out.push(a),
            // Archived concurrently by someone else.
            Err(crate::Error::NotFound(_)) => {}
            Err(err) => return Err(err),
        }
    }
    Ok(out)
}
