//! Database side of the notification scheduler (`planio_api::domains::notify::jobs`).
//!
//! Everything here is safe when several server instances run it at once:
//! due alerts are de-duplicated by a primary key, reminders and outgoing emails
//! are claimed with `FOR UPDATE SKIP LOCKED` (an email claim is a 10-minute lease,
//! so a crashed instance's claims are picked up again), and digests are claimed
//! per teammate in `notification_digests`.

use std::time::Duration;

use super::Notification;
use crate::{Result, db::Db, id::new_id, models::EmailFrequency};

/// Email attempts before a notification's email is given up (`failed`).
pub const MAX_EMAIL_ATTEMPTS: i32 = 5;

/// Due-soon and overdue alerts (`planio_run_due_alerts`). Returns how many were created.
pub async fn run_due_alerts(db: &Db) -> Result<i32> {
    Ok(sqlx::query_scalar("SELECT planio_run_due_alerts()")
        .fetch_one(db)
        .await?)
}

/// Fire due reminders, each once (`planio_fire_reminders`). Returns how many fired.
pub async fn fire_reminders(db: &Db) -> Result<i32> {
    Ok(sqlx::query_scalar("SELECT planio_fire_reminders()")
        .fetch_one(db)
        .await?)
}

/// Mark pending emails nobody should get as `skipped`: already read or
/// archived, emails off (frequency or the kind's email preference), no
/// address, or the task / project no longer visible to the recipient.
pub async fn skip_unwanted(db: &Db) -> Result<u64> {
    Ok(sqlx::query(
        r#"UPDATE notifications n SET email_state = 'skipped'
           WHERE n.email_state = 'pending' AND (
             n.read_at IS NOT NULL OR n.archived_at IS NOT NULL
             OR planio_email_frequency(n.recipient_id) = 'OFF'
             OR NOT planio_notify_pref(n.recipient_id, planio_notify_category(n.kind), 'email')
             OR coalesce((SELECT t.email FROM teammates t WHERE t.id = n.recipient_id), '') NOT LIKE '%@%'
             OR (n.task_id IS NOT NULL AND NOT planio_task_visible(n.task_id, n.recipient_id))
             OR (n.project_id IS NOT NULL AND NOT planio_project_visible(n.project_id, n.recipient_id)))"#,
    )
    .execute(db)
    .await?
    .rows_affected())
}

/// Claim notifications for instant emails: recipients on `INSTANT`, unread,
/// not changed for `settle` (bursts coalesce first), due for an attempt.
pub async fn claim_instant(db: &Db, settle: Duration, limit: i64) -> Result<Vec<Notification>> {
    Ok(sqlx::query_as(
        r#"UPDATE notifications SET email_state = 'sending', email_next_at = now() + interval '10 minutes'
           WHERE id IN (
             SELECT n.id FROM notifications n
             WHERE n.email_state IN ('pending', 'sending') AND n.email_next_at <= now()
               AND n.updated_at <= now() - make_interval(secs => $1)
               AND n.read_at IS NULL AND n.archived_at IS NULL
               AND planio_email_frequency(n.recipient_id) = 'INSTANT'
             ORDER BY n.email_next_at LIMIT $2
             FOR UPDATE SKIP LOCKED)
           RETURNING *"#,
    )
    .bind(settle.as_secs_f64())
    .bind(limit)
    .fetch_all(db)
    .await?)
}

/// The emails of these notifications went out.
pub async fn mark_sent(db: &Db, ids: &[String]) -> Result<()> {
    sqlx::query(
        "UPDATE notifications SET email_state = 'sent', emailed_at = now() WHERE id = ANY($1)",
    )
    .bind(ids)
    .execute(db)
    .await?;
    Ok(())
}

/// Sending failed: retry later with exponential backoff (1, 2, 4, 8 … minutes),
/// or give up after [`MAX_EMAIL_ATTEMPTS`].
pub async fn mark_failed(db: &Db, ids: &[String]) -> Result<()> {
    sqlx::query(
        r#"UPDATE notifications SET
             email_attempts = email_attempts + 1,
             email_state = CASE WHEN email_attempts + 1 >= $2 THEN 'failed' ELSE 'pending' END,
             email_next_at = now() + make_interval(mins => power(2, email_attempts)::int)
           WHERE id = ANY($1)"#,
    )
    .bind(ids)
    .bind(MAX_EMAIL_ATTEMPTS)
    .execute(db)
    .await?;
    Ok(())
}

/// Teammates due for a digest: on `HOURLY` / `DAILY`, with pending unread
/// entries, and the period since their last digest (or, for a first digest,
/// since their oldest pending entry) is over.
pub async fn digest_candidates(db: &Db) -> Result<Vec<(String, EmailFrequency)>> {
    let rows: Vec<(String, String)> = sqlx::query_as(
        r#"SELECT n.recipient_id, planio_email_frequency(n.recipient_id) AS f
           FROM notifications n
           LEFT JOIN notification_digests d ON d.teammate_id = n.recipient_id
           WHERE n.email_state = 'pending' AND n.read_at IS NULL AND n.archived_at IS NULL
             AND planio_email_frequency(n.recipient_id) IN ('HOURLY', 'DAILY')
           GROUP BY n.recipient_id, d.last_sent_at
           HAVING coalesce(d.last_sent_at, min(n.updated_at)) <= now() -
             CASE planio_email_frequency(n.recipient_id) WHEN 'HOURLY' THEN interval '1 hour' ELSE interval '1 day' END
           LIMIT 200"#,
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(t, f)| {
            let f = if f == "DAILY" {
                EmailFrequency::Daily
            } else {
                EmailFrequency::Hourly
            };
            (t, f)
        })
        .collect())
}

/// Claim a teammate's digest (a 10-minute lease). False when another instance
/// has it or a failed attempt is still backing off.
pub async fn claim_digest(db: &Db, teammate_id: &str) -> Result<bool> {
    let claimed: Option<String> = sqlx::query_scalar(
        r#"INSERT INTO notification_digests (teammate_id, claimed_until)
           VALUES ($1, now() + interval '10 minutes')
           ON CONFLICT (teammate_id) DO UPDATE SET claimed_until = EXCLUDED.claimed_until
             WHERE notification_digests.claimed_until < now()
               AND notification_digests.next_attempt_at <= now()
           RETURNING teammate_id"#,
    )
    .bind(teammate_id)
    .fetch_optional(db)
    .await?;
    Ok(claimed.is_some())
}

/// The pending unread entries of a claimed digest (oldest first, at most 50;
/// the rest go in the next one), marked `sending`.
pub async fn claim_digest_items(db: &Db, teammate_id: &str) -> Result<Vec<Notification>> {
    Ok(sqlx::query_as(
        r#"UPDATE notifications SET email_state = 'sending', email_next_at = now() + interval '10 minutes'
           WHERE id IN (
             SELECT id FROM notifications
             WHERE recipient_id = $1 AND email_state = 'pending'
               AND read_at IS NULL AND archived_at IS NULL
             ORDER BY workspace_id, updated_at LIMIT 50
             FOR UPDATE SKIP LOCKED)
           RETURNING *"#,
    )
    .bind(teammate_id)
    .fetch_all(db)
    .await?)
}

/// Release a digest claim: sent (`ok`), or failed (back off; after
/// [`MAX_EMAIL_ATTEMPTS`] the entries are given up).
pub async fn finish_digest(db: &Db, teammate_id: &str, ids: &[String], ok: bool) -> Result<()> {
    if ok {
        mark_sent(db, ids).await?;
        sqlx::query(
            r#"UPDATE notification_digests SET last_sent_at = now(), attempts = 0,
                 next_attempt_at = now(), claimed_until = '-infinity' WHERE teammate_id = $1"#,
        )
        .bind(teammate_id)
        .execute(db)
        .await?;
        return Ok(());
    }
    let attempts: i32 = sqlx::query_scalar(
        r#"UPDATE notification_digests SET attempts = attempts + 1,
             next_attempt_at = now() + make_interval(mins => power(2, attempts)::int),
             claimed_until = '-infinity'
           WHERE teammate_id = $1 RETURNING attempts"#,
    )
    .bind(teammate_id)
    .fetch_one(db)
    .await?;
    let state = if attempts >= MAX_EMAIL_ATTEMPTS {
        sqlx::query("UPDATE notification_digests SET attempts = 0 WHERE teammate_id = $1")
            .bind(teammate_id)
            .execute(db)
            .await?;
        "failed"
    } else {
        "pending"
    };
    sqlx::query(
        "UPDATE notifications SET email_state = $2, email_attempts = $3, email_next_at = now() WHERE id = ANY($1)",
    )
    .bind(ids)
    .bind(state)
    .bind(attempts)
    .execute(db)
    .await?;
    Ok(())
}

/// One sent (or logged, or failed) email, for support and tests.
pub struct EmailLog<'a> {
    pub teammate_id: Option<&'a str>,
    pub kind: &'a str,
    pub to: &'a str,
    pub subject: &'a str,
    pub notification_ids: &'a [String],
    pub transport: &'a str,
    pub error: Option<&'a str>,
}

pub async fn log_email(db: &Db, e: EmailLog<'_>) -> Result<()> {
    sqlx::query(
        r#"INSERT INTO notification_emails (id, teammate_id, kind, to_address, subject, notification_ids, transport, error)
           VALUES ($1, $2, $3, $4, $5, $6, $7, $8)"#,
    )
    .bind(new_id("0ND"))
    .bind(e.teammate_id)
    .bind(e.kind)
    .bind(e.to)
    .bind(e.subject)
    .bind(e.notification_ids)
    .bind(e.transport)
    .bind(e.error)
    .execute(db)
    .await?;
    Ok(())
}

/// Forget old outbox data: email log rows and due alerts older than 90 days.
pub async fn prune(db: &Db) -> Result<()> {
    sqlx::query("DELETE FROM notification_emails WHERE created_at < now() - interval '90 days'")
        .execute(db)
        .await?;
    sqlx::query(
        "DELETE FROM notification_due_alerts WHERE created_at < now() - interval '90 days'",
    )
    .execute(db)
    .await?;
    Ok(())
}
