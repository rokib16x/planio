//! Sliding-window rate limits stored in Postgres (`rate_limit_hits`), so a
//! limit holds across every instance. Each counted event is one row; a key is
//! over its limit when it has `max` rows younger than `window`. Keys are
//! stored as SHA-256 hashes (no email addresses at rest).
//!
//! Check-then-hit is not atomic: two concurrent requests can both pass the
//! check at `max - 1`. That overshoot of a few attempts is fine for throttles.

use std::time::Duration;

use sha2::{Digest, Sha256};

use crate::{Result, db::Db};

/// A named limit.
#[derive(Debug, Clone, Copy)]
pub struct Limit {
    /// Namespace of the counters (`login`, `oauth_token`, …).
    pub bucket: &'static str,
    pub window: Duration,
    pub max: i64,
}

impl Limit {
    pub const fn new(bucket: &'static str, window: Duration, max: i64) -> Self {
        Self {
            bucket,
            window,
            max,
        }
    }
}

/// Rows are kept this long at most (longer than any window).
pub const MAX_WINDOW: Duration = Duration::from_secs(24 * 60 * 60);

fn key_hash(key: &str) -> String {
    hex::encode(Sha256::digest(key.as_bytes()))
}

/// Hits of `key` within the window.
pub async fn count(db: &Db, limit: &Limit, key: &str) -> Result<i64> {
    Ok(sqlx::query_scalar(
        r#"SELECT count(*) FROM rate_limit_hits
           WHERE bucket = $1 AND key_hash = $2
             AND hit_at > clock_timestamp() - make_interval(secs => $3)"#,
    )
    .bind(limit.bucket)
    .bind(key_hash(key))
    .bind(limit.window.as_secs_f64())
    .fetch_one(db)
    .await?)
}

/// Has `key` used up its limit?
pub async fn exceeded(db: &Db, limit: &Limit, key: &str) -> Result<bool> {
    Ok(count(db, limit, key).await? >= limit.max)
}

/// Count one event for `key`.
pub async fn hit(db: &Db, limit: &Limit, key: &str) -> Result<()> {
    sqlx::query("INSERT INTO rate_limit_hits (bucket, key_hash) VALUES ($1, $2)")
        .bind(limit.bucket)
        .bind(key_hash(key))
        .execute(db)
        .await?;
    Ok(())
}

/// Forget `key`'s hits (e.g. after a successful log-in).
pub async fn clear(db: &Db, limit: &Limit, key: &str) -> Result<()> {
    sqlx::query("DELETE FROM rate_limit_hits WHERE bucket = $1 AND key_hash = $2")
        .bind(limit.bucket)
        .bind(key_hash(key))
        .execute(db)
        .await?;
    Ok(())
}

/// Delete hits older than [`MAX_WINDOW`] (cleanup job).
pub async fn prune(db: &Db) -> Result<u64> {
    Ok(
        sqlx::query("DELETE FROM rate_limit_hits WHERE hit_at < now() - make_interval(secs => $1)")
            .bind(MAX_WINDOW.as_secs_f64())
            .execute(db)
            .await?
            .rows_affected(),
    )
}
