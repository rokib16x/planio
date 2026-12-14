//! Guest access expiry. Admins give a guest (or a guest invite) an end
//! date; [`remove_expired`] (an hourly job) removes guests whose access
//! ended, like `removeWorkspaceMember` does (their tasks are unassigned and
//! they leave the workspace's projects and portfolios).
//!
//! What guests can see is enforced in SQL (migration 0016): only projects
//! they were explicitly added to, and no My Tasks-only tasks of others.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::{
    Error, Result,
    db::Db,
    repo::collab::{
        admin,
        roles::{Role, require_role, role_of},
    },
};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Guest {
    pub teammate_id: String,
    pub name: String,
    pub email: String,
    pub joined_at: DateTime<Utc>,
    pub expires_at: Option<DateTime<Utc>>,
    /// Projects the guest was added to.
    pub project_count: i64,
}

/// The workspace's guests with their expiry (admins).
pub async fn list(db: &Db, viewer: &str, workspace_id: &str) -> Result<Vec<Guest>> {
    require_role(db, viewer, workspace_id, Role::Admin).await?;
    Ok(sqlx::query_as(
        r#"SELECT wt.teammate_id, t.name, t.email, wt.created_at AS joined_at, e.expires_at,
                  (SELECT count(*) FROM project_teammates pt JOIN projects p ON p.id = pt.project_id
                    WHERE pt.teammate_id = wt.teammate_id AND p.workspace_id = wt.workspace_id) AS project_count
             FROM workspace_teammates wt
             JOIN teammates t ON t.id = wt.teammate_id
             LEFT JOIN guest_access_expirations e
               ON e.workspace_id = wt.workspace_id AND e.teammate_id = wt.teammate_id
            WHERE wt.workspace_id = $1 AND NOT wt.is_owner AND lower(wt.role) = 'guest'
            ORDER BY e.expires_at NULLS LAST, lower(t.name)"#,
    )
    .bind(workspace_id)
    .fetch_all(db)
    .await?)
}

fn check_future(at: Option<DateTime<Utc>>) -> Result<()> {
    match at {
        Some(t) if t <= Utc::now() => Err(Error::Invalid(
            "the access end date must be in the future".into(),
        )),
        _ => Ok(()),
    }
}

/// Set (or clear with `None`) when a guest's access ends (admins).
pub async fn set_expiry(
    db: &Db,
    viewer: &str,
    workspace_id: &str,
    teammate_id: &str,
    expires_at: Option<DateTime<Utc>>,
) -> Result<()> {
    require_role(db, viewer, workspace_id, Role::Admin).await?;
    check_future(expires_at)?;
    if role_of(db, teammate_id, workspace_id).await? != Some(Role::Guest) {
        return Err(Error::Invalid("only guests' access can expire".into()));
    }
    match expires_at {
        Some(at) => {
            sqlx::query(
                r#"INSERT INTO guest_access_expirations (workspace_id, teammate_id, expires_at, set_by)
                   VALUES ($1, $2, $3, $4)
                   ON CONFLICT (workspace_id, teammate_id)
                   DO UPDATE SET expires_at = EXCLUDED.expires_at, set_by = EXCLUDED.set_by, updated_at = now()"#,
            )
            .bind(workspace_id)
            .bind(teammate_id)
            .bind(at)
            .bind(viewer)
            .execute(db)
            .await?;
        }
        None => {
            sqlx::query(
                "DELETE FROM guest_access_expirations WHERE workspace_id = $1 AND teammate_id = $2",
            )
            .bind(workspace_id)
            .bind(teammate_id)
            .execute(db)
            .await?;
        }
    }
    Ok(())
}

/// Set (or clear) the access end date a pending guest invite carries; it
/// applies when the invite is accepted. Returns the invite's workspace.
pub async fn set_invite_expiry(
    db: &Db,
    viewer: &str,
    invite_id: &str,
    expires_at: Option<DateTime<Utc>>,
) -> Result<String> {
    let invite: Option<(String, String, Option<DateTime<Utc>>)> = sqlx::query_as(
        "SELECT workspace_id, role, accepted_at FROM workspace_invites WHERE id = $1",
    )
    .bind(invite_id)
    .fetch_optional(db)
    .await?;
    let Some((workspace_id, role, accepted)) = invite else {
        return Err(Error::NotFound(format!("invite {invite_id}")));
    };
    require_role(db, viewer, &workspace_id, Role::Admin).await?;
    check_future(expires_at)?;
    if role != "Guest" {
        return Err(Error::Invalid("only guest invites can expire".into()));
    }
    if accepted.is_some() {
        return Err(Error::Invalid("the invite was already accepted".into()));
    }
    match expires_at {
        Some(at) => {
            sqlx::query(
                r#"INSERT INTO workspace_invite_guest_expirations (invite_id, expires_at) VALUES ($1, $2)
                   ON CONFLICT (invite_id) DO UPDATE SET expires_at = EXCLUDED.expires_at"#,
            )
            .bind(invite_id)
            .bind(at)
            .execute(db)
            .await?;
        }
        None => {
            sqlx::query("DELETE FROM workspace_invite_guest_expirations WHERE invite_id = $1")
                .bind(invite_id)
                .execute(db)
                .await?;
        }
    }
    Ok(workspace_id)
}

/// Remove guests whose access ended. Returns `(workspace, teammate)` pairs.
pub async fn remove_expired(db: &Db) -> Result<Vec<(String, String)>> {
    let due: Vec<(String, String)> = sqlx::query_as(
        "SELECT workspace_id, teammate_id FROM guest_access_expirations WHERE expires_at <= now() ORDER BY expires_at LIMIT 500",
    )
    .fetch_all(db)
    .await?;
    let mut removed = Vec::new();
    for (ws, teammate) in due {
        let mut tx = db.begin().await?;
        admin::lock_workspace(&mut tx, &ws).await?;
        match admin::member_in(&mut tx, &ws, &teammate).await {
            // Only guests: someone promoted since keeps their access.
            Ok(m) if m.role() == Role::Guest => {
                admin::detach(&mut tx, &ws, &m, None).await?;
                removed.push((ws.clone(), teammate.clone()));
            }
            _ => {}
        }
        sqlx::query(
            "DELETE FROM guest_access_expirations WHERE workspace_id = $1 AND teammate_id = $2",
        )
        .bind(&ws)
        .bind(&teammate)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
    }
    Ok(removed)
}
