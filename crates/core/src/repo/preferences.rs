//! Preferences and account security for the settings page.
//!
//! - Preferences: one `teammate_preferences` row per teammate holding the
//!   [`Preferences`] document (defaults filled in on read; a missing row means
//!   all defaults). Updates are partial ([`PreferencesPatch`]).
//! - Sessions: the teammate's active refresh sessions, revocable one by one or
//!   all but the current one.
//! - Password change: checks the current password, then revokes the other
//!   sessions.
//! - Account deletion: refused while the teammate is the only owner of a
//!   workspace that has other members; otherwise their personal data (profile,
//!   password, sessions, preferences, favorites, memberships, likes) is removed
//!   and the teammate row is anonymized ("Deleted user") so tasks and comments
//!   they wrote stay readable for the rest of the team.

use chrono::{DateTime, Utc};
use serde::Serialize;

use crate::{
    Error, Result,
    auth::{hash_password, verify_password},
    db::Db,
    models::{Preferences, PreferencesPatch, Teammate},
};

// ------------------------------------------------------------------ preferences

/// The teammate's preferences (defaults when never saved).
pub async fn get(db: &Db, teammate_id: &str) -> Result<Preferences> {
    let row: Option<(i32, serde_json::Value)> = sqlx::query_as(
        "SELECT schema_version, data FROM teammate_preferences WHERE teammate_id = $1",
    )
    .bind(teammate_id)
    .fetch_optional(db)
    .await?;
    Ok(row
        .map(|(v, data)| Preferences::from_stored(v, data))
        .unwrap_or_default())
}

/// Apply a partial update and return the full result.
pub async fn update(db: &Db, teammate_id: &str, patch: PreferencesPatch) -> Result<Preferences> {
    let mut tx = db.begin().await?;
    // Serialize concurrent updates of the same teammate (two tabs).
    sqlx::query(
        r#"INSERT INTO teammate_preferences (teammate_id) VALUES ($1)
           ON CONFLICT (teammate_id) DO NOTHING"#,
    )
    .bind(teammate_id)
    .execute(&mut *tx)
    .await?;
    let (version, data): (i32, serde_json::Value) = sqlx::query_as(
        "SELECT schema_version, data FROM teammate_preferences WHERE teammate_id = $1 FOR UPDATE",
    )
    .bind(teammate_id)
    .fetch_one(&mut *tx)
    .await?;
    let mut prefs = Preferences::from_stored(version, data);
    prefs.apply(patch).map_err(Error::Invalid)?;
    let data = serde_json::to_value(&prefs).map_err(|e| Error::Internal(e.to_string()))?;
    sqlx::query(
        r#"UPDATE teammate_preferences SET data = $2, schema_version = $3, updated_at = now()
           WHERE teammate_id = $1"#,
    )
    .bind(teammate_id)
    .bind(data)
    .bind(prefs.schema_version)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(prefs)
}

// ------------------------------------------------------------------ sessions

/// An active sign-in of the teammate.
#[derive(Debug, Clone, PartialEq, Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct SessionRow {
    pub id: String,
    pub user_agent: Option<String>,
    pub created_at: DateTime<Utc>,
    pub last_used_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
}

/// Active (not revoked, not expired) sessions, most recently used first.
pub async fn sessions(db: &Db, teammate_id: &str) -> Result<Vec<SessionRow>> {
    Ok(sqlx::query_as(
        r#"SELECT id, user_agent, created_at, last_used_at, expires_at FROM sessions
           WHERE teammate_id = $1 AND revoked_at IS NULL AND expires_at > now()
           ORDER BY last_used_at DESC, created_at DESC, id"#,
    )
    .bind(teammate_id)
    .fetch_all(db)
    .await?)
}

/// Revoke one of the teammate's own sessions.
pub async fn revoke_session(db: &Db, teammate_id: &str, session_id: &str) -> Result<()> {
    let n = sqlx::query(
        r#"UPDATE sessions SET revoked_at = now()
           WHERE id = $1 AND teammate_id = $2 AND revoked_at IS NULL"#,
    )
    .bind(session_id)
    .bind(teammate_id)
    .execute(db)
    .await?
    .rows_affected();
    if n == 0 {
        return Err(Error::NotFound(format!("sessions {session_id}")));
    }
    crate::auth::note_revoked([session_id]);
    Ok(())
}

/// Revoke every session of the teammate except `keep` (all when `None`).
/// Returns how many were revoked.
pub async fn revoke_sessions(db: &Db, teammate_id: &str, keep: Option<&str>) -> Result<u64> {
    let ids: Vec<String> = sqlx::query_scalar(
        r#"UPDATE sessions SET revoked_at = now()
           WHERE teammate_id = $1 AND revoked_at IS NULL AND ($2::text IS NULL OR id <> $2)
           RETURNING id"#,
    )
    .bind(teammate_id)
    .bind(keep)
    .fetch_all(db)
    .await?;
    crate::auth::note_revoked(&ids);
    Ok(ids.len() as u64)
}

// ------------------------------------------------------------------ password

async fn password_hash(conn: &mut sqlx::PgConnection, teammate_id: &str) -> Result<Option<String>> {
    let row: Option<Option<String>> =
        sqlx::query_scalar("SELECT password_hash FROM teammates WHERE id = $1 FOR UPDATE")
            .bind(teammate_id)
            .fetch_optional(conn)
            .await?;
    row.ok_or_else(|| Error::NotFound(format!("teammates {teammate_id}")))
}

/// Change the password after checking the current one, then revoke every other
/// session (`keep_session` stays signed in). Returns the number revoked.
pub async fn change_password(
    db: &Db,
    teammate_id: &str,
    current: &str,
    new: &str,
    keep_session: Option<&str>,
) -> Result<u64> {
    if current == new {
        return Err(Error::Invalid(
            "the new password must differ from the current one".into(),
        ));
    }
    let new_hash = hash_password(new)?;
    let mut tx = db.begin().await?;
    let hash = password_hash(&mut tx, teammate_id).await?;
    if !hash.is_some_and(|h| verify_password(current, &h)) {
        return Err(Error::Invalid("the current password is incorrect".into()));
    }
    sqlx::query("UPDATE teammates SET password_hash = $2, updated_at = now() WHERE id = $1")
        .bind(teammate_id)
        .bind(&new_hash)
        .execute(&mut *tx)
        .await?;
    let revoked: Vec<String> = sqlx::query_scalar(
        r#"UPDATE sessions SET revoked_at = now()
           WHERE teammate_id = $1 AND revoked_at IS NULL AND ($2::text IS NULL OR id <> $2)
           RETURNING id"#,
    )
    .bind(teammate_id)
    .bind(keep_session)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    crate::auth::note_revoked(&revoked);
    Ok(revoked.len() as u64)
}

// ------------------------------------------------------------------ account deletion

/// A workspace that keeps the teammate from deleting their account.
#[derive(Debug, Clone, PartialEq, Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct OwnedWorkspace {
    pub workspace_id: String,
    pub name: String,
    /// Members other than the teammate.
    pub other_members: i64,
}

/// Workspaces the teammate is the only owner of while others are members.
pub async fn deletion_blockers<'c, E>(conn: E, teammate_id: &str) -> Result<Vec<OwnedWorkspace>>
where
    E: sqlx::PgExecutor<'c>,
{
    Ok(sqlx::query_as(
        r#"SELECT w.id AS workspace_id, w.name,
                  (SELECT count(DISTINCT o.teammate_id) FROM workspace_teammates o
                    WHERE o.workspace_id = w.id AND o.teammate_id <> $1) AS other_members
           FROM workspaces w
           WHERE EXISTS (SELECT 1 FROM workspace_teammates m
                          WHERE m.workspace_id = w.id AND m.teammate_id = $1 AND m.is_owner)
             AND EXISTS (SELECT 1 FROM workspace_teammates o
                          WHERE o.workspace_id = w.id AND o.teammate_id <> $1)
             AND NOT EXISTS (SELECT 1 FROM workspace_teammates o
                              WHERE o.workspace_id = w.id AND o.teammate_id <> $1 AND o.is_owner)
           ORDER BY w.name, w.id"#,
    )
    .bind(teammate_id)
    .fetch_all(conn)
    .await?)
}

/// Explain why deletion is blocked, naming the workspaces.
pub fn blocker_message(blockers: &[OwnedWorkspace]) -> String {
    let names: Vec<String> = blockers
        .iter()
        .map(|b| {
            format!(
                "\"{}\" ({} other member{})",
                b.name,
                b.other_members,
                if b.other_members == 1 { "" } else { "s" }
            )
        })
        .collect();
    format!(
        "you are the only owner of {}; make another member an owner or remove the other members first",
        names.join(", ")
    )
}

/// Delete the teammate's account: check the password and the typed
/// confirmation (their email), refuse while [`deletion_blockers`] is non-empty,
/// then remove personal data and anonymize the teammate row. Returns the
/// anonymized row.
pub async fn delete_account(
    db: &Db,
    teammate_id: &str,
    password: &str,
    confirmation: &str,
) -> Result<Teammate> {
    let mut tx = db.begin().await?;
    let email: Option<String> = sqlx::query_scalar("SELECT email FROM teammates WHERE id = $1")
        .bind(teammate_id)
        .fetch_optional(&mut *tx)
        .await?;
    let email = email.ok_or_else(|| Error::NotFound(format!("teammates {teammate_id}")))?;
    if !confirmation.trim().eq_ignore_ascii_case(email.trim()) {
        return Err(Error::Invalid(
            "type your email address to confirm the deletion".into(),
        ));
    }
    let hash = password_hash(&mut tx, teammate_id).await?;
    if !hash.is_some_and(|h| verify_password(password, &h)) {
        return Err(Error::Invalid("the password is incorrect".into()));
    }
    let blockers = deletion_blockers(&mut *tx, teammate_id).await?;
    if !blockers.is_empty() {
        return Err(Error::Conflict(blocker_message(&blockers)));
    }
    // Uploaded avatars are personal: their rows go now, their bytes after commit.
    let avatars: Vec<String> = sqlx::query_scalar(
        "SELECT key FROM media_objects WHERE purpose = 'avatar' AND uploaded_by = $1",
    )
    .bind(teammate_id)
    .fetch_all(&mut *tx)
    .await?;
    // Message images they uploaded that no message uses: rows now, bytes
    // after commit (images in messages that stay are kept).
    let message_images = crate::repo::media::messages::take_unused_of(&mut tx, teammate_id).await?;

    for sql in [
        "DELETE FROM sessions WHERE teammate_id = $1",
        // API access: tokens, and OAuth grants (their codes and tokens cascade).
        "DELETE FROM api_tokens WHERE teammate_id = $1",
        "DELETE FROM oauth_grants WHERE teammate_id = $1",
        "DELETE FROM teammate_preferences WHERE teammate_id = $1",
        "DELETE FROM favorite_projects WHERE teammate_id = $1",
        "DELETE FROM favorite_workspaces WHERE teammate_id = $1",
        "DELETE FROM task_likes WHERE teammate_id = $1",
        "DELETE FROM task_feed_likes WHERE teammate_id = $1",
        "DELETE FROM task_collaborators WHERE teammate_id = $1",
        "DELETE FROM teammate_task_columns WHERE teammate_id = $1",
        "DELETE FROM teammate_task_list_status WHERE teammate_id = $1",
        "DELETE FROM teammate_task_tab_status WHERE teammate_id = $1",
        "DELETE FROM project_teammates WHERE teammate_id = $1",
        "DELETE FROM workspace_teammates WHERE teammate_id = $1",
        // Collab (migration 0009): personal rows go; shared portfolios, goals and
        // messages stay (authored by "Deleted user") but lose them as owner.
        "DELETE FROM saved_searches WHERE teammate_id = $1",
        "DELETE FROM activity_reads WHERE teammate_id = $1",
        // Notifications (migration 0011).
        "DELETE FROM notifications WHERE recipient_id = $1",
        "DELETE FROM notification_mutes WHERE teammate_id = $1",
        "DELETE FROM task_reminders WHERE teammate_id = $1",
        "DELETE FROM notification_digests WHERE teammate_id = $1",
        "DELETE FROM workspace_message_likes WHERE teammate_id = $1",
        "DELETE FROM portfolio_members WHERE teammate_id = $1",
        // Security (migration 0016): second factor, SSO links, data exports.
        "DELETE FROM two_factor_totp WHERE teammate_id = $1",
        "DELETE FROM two_factor_recovery_codes WHERE teammate_id = $1",
        "DELETE FROM two_factor_trusted_devices WHERE teammate_id = $1",
        "DELETE FROM two_factor_failures WHERE teammate_id = $1",
        "DELETE FROM sso_identities WHERE teammate_id = $1",
        "DELETE FROM sso_login_states WHERE link_teammate_id = $1",
        // Archives are removed by the hourly export purge.
        "UPDATE data_exports SET expires_at = now() WHERE requested_by = $1 AND status = 'done'",
        "UPDATE data_exports SET status = 'failed', error = 'account deleted' WHERE requested_by = $1 AND status = 'queued'",
        "UPDATE portfolios SET owner_id = NULL, updated_at = now() WHERE owner_id = $1",
        "UPDATE goals SET owner_id = NULL, updated_at = now() WHERE owner_id = $1",
        "UPDATE workspace_invites SET revoked_at = now(), updated_at = now() WHERE invited_by = $1 AND accepted_at IS NULL AND revoked_at IS NULL",
        "UPDATE tasks SET assignee_id = NULL, updated_at = now() WHERE assignee_id = $1",
        "DELETE FROM media_objects WHERE purpose = 'avatar' AND uploaded_by = $1",
        "UPDATE media_objects SET uploaded_by = NULL WHERE uploaded_by = $1",
        "UPDATE workspace_media SET updated_by = NULL WHERE updated_by = $1",
        "UPDATE project_media SET updated_by = NULL WHERE updated_by = $1",
        "UPDATE task_covers SET updated_by = NULL WHERE updated_by = $1",
    ] {
        sqlx::query(sql).bind(teammate_id).execute(&mut *tx).await?;
    }
    let row: Teammate = sqlx::query_as(
        r#"UPDATE teammates SET
             name = 'Deleted user',
             email = 'deleted-' || lower(id) || '@deleted.planio.invalid',
             image = '',
             password_hash = NULL,
             updated_at = now()
           WHERE id = $1
           RETURNING id, name, image, email, created_at, updated_at"#,
    )
    .bind(teammate_id)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    let media = crate::repo::media::global();
    for key in message_images {
        let _ = media.storage.delete(&key).await;
    }
    for key in avatars {
        let _ = media.storage.delete(&key).await;
        for size in &media.cfg.image.thumbnail_sizes {
            for ext in ["webp", "jpg"] {
                let _ = media
                    .storage
                    .delete(&format!(
                        "thumbs/{}-{size}.{ext}",
                        key.split('.').next().unwrap_or_default()
                    ))
                    .await;
            }
        }
    }
    Ok(row)
}
