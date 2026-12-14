//! Housekeeping for rows that are dead weight once expired: refresh sessions,
//! OAuth codes and tokens, workspace invites, rate-limit hits and relayed large
//! events. Run hourly by the server (`jobs::run_exclusive`).

use std::time::Duration;

use crate::{Result, db::Db};

/// Expired or revoked sessions, invites and OAuth tokens are kept this long
/// (so "signed out" sessions and used invites can still be explained) and
/// then deleted.
pub const KEEP_EXPIRED_DAYS: i32 = 30;
/// Relayed large events are read by the other instances within moments.
pub const EVENTS_RETENTION: Duration = Duration::from_secs(60 * 60);

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct CleanupReport {
    pub sessions: u64,
    pub oauth_codes: u64,
    pub oauth_tokens: u64,
    pub invites: u64,
    pub rate_limit_hits: u64,
    pub events: u64,
}

impl CleanupReport {
    pub fn total(&self) -> u64 {
        self.sessions
            + self.oauth_codes
            + self.oauth_tokens
            + self.invites
            + self.rate_limit_hits
            + self.events
    }
}

async fn exec(db: &Db, sql: &'static str) -> Result<u64> {
    Ok(sqlx::query(sql)
        .bind(KEEP_EXPIRED_DAYS)
        .execute(db)
        .await?
        .rows_affected())
}

pub async fn run(db: &Db) -> Result<CleanupReport> {
    Ok(CleanupReport {
        sessions: exec(
            db,
            r#"DELETE FROM sessions
               WHERE expires_at < now() - make_interval(days => $1)
                  OR revoked_at < now() - make_interval(days => $1)"#,
        )
        .await?,
        oauth_codes: exec(
            db,
            "DELETE FROM oauth_codes WHERE expires_at < now() - make_interval(days => 1) AND $1 > 0",
        )
        .await?,
        oauth_tokens: exec(
            db,
            r#"DELETE FROM oauth_tokens
               WHERE expires_at < now() - make_interval(days => $1)
                  OR revoked_at < now() - make_interval(days => $1)"#,
        )
        .await?,
        invites: exec(
            db,
            r#"DELETE FROM workspace_invites
               WHERE accepted_at IS NULL
                 AND (expires_at < now() - make_interval(days => $1)
                      OR revoked_at < now() - make_interval(days => $1))"#,
        )
        .await?,
        rate_limit_hits: super::rate_limit::prune(db).await?,
        events: crate::events::prune(db, EVENTS_RETENTION).await?,
    })
}
