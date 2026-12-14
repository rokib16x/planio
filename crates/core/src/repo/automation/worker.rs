//! Background loops of the work-management area (started by the server).
//!
//! - The rule queue: woken by `NOTIFY planio_automation` (sent by the queue
//!   triggers) and every few seconds as a fallback; [`super::engine::process_pending`]
//!   claims events with `SKIP LOCKED`, so any number of instances share it.
//! - Every minute: scheduled occurrences ([`super::recurrence::run_scheduled`],
//!   rows claimed with `SKIP LOCKED`) and due-date triggers
//!   ([`super::engine::scan_due`], deduplicated by `automation_due_fired`),
//!   under a session advisory lock so only one instance scans at a time.

use std::time::Duration;

use sqlx::postgres::PgListener;

use crate::{db::Db, events::EventBus};

/// Advisory lock key of the minute scan.
pub const SCAN_LOCK_KEY: i64 = 0x706c_616e_696f_0014;

pub fn spawn(db: Db, bus: EventBus) {
    let (qdb, qbus) = (db.clone(), bus.clone());
    tokio::spawn(async move { queue_loop(qdb, qbus).await });
    tokio::spawn(async move { minute_loop(db, bus).await });
}

async fn drain(db: &Db, bus: &EventBus) {
    if let Err(e) = super::engine::process_pending(db, bus).await {
        tracing::warn!(error = %e, "automation queue failed");
    }
}

async fn queue_loop(db: Db, bus: EventBus) {
    loop {
        let mut listener = match PgListener::connect_with(&db).await {
            Ok(mut l) => match l.listen("planio_automation").await {
                Ok(()) => Some(l),
                Err(e) => {
                    tracing::warn!(error = %e, "automation LISTEN failed; polling");
                    None
                }
            },
            Err(e) => {
                tracing::warn!(error = %e, "automation listener connect failed; polling");
                None
            }
        };
        drain(&db, &bus).await;
        loop {
            match listener.as_mut() {
                Some(l) => match tokio::time::timeout(Duration::from_secs(5), l.recv()).await {
                    Ok(Ok(_)) | Err(_) => drain(&db, &bus).await,
                    Ok(Err(e)) => {
                        tracing::warn!(error = %e, "automation listener lost; reconnecting");
                        break;
                    }
                },
                None => {
                    tokio::time::sleep(Duration::from_secs(2)).await;
                    drain(&db, &bus).await;
                    // Try to listen again now and then.
                    break;
                }
            }
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

/// One scan (scheduled occurrences and due-date triggers) if no other
/// instance is scanning. Returns `(occurrences, due rules)`.
pub async fn scan_once(db: &Db, bus: &EventBus) -> crate::Result<Option<(usize, usize)>> {
    let mut conn = db.acquire().await?;
    let got: bool = sqlx::query_scalar("SELECT pg_try_advisory_lock($1)")
        .bind(SCAN_LOCK_KEY)
        .fetch_one(&mut *conn)
        .await?;
    if !got {
        return Ok(None);
    }
    let now = chrono::Utc::now();
    let result = async {
        let occ = super::recurrence::run_scheduled(db, bus, now).await?;
        let due = super::engine::scan_due(db, bus, now).await?;
        crate::Result::Ok((occ, due))
    }
    .await;
    let _ = sqlx::query("SELECT pg_advisory_unlock($1)")
        .bind(SCAN_LOCK_KEY)
        .execute(&mut *conn)
        .await;
    result.map(Some)
}

async fn minute_loop(db: Db, bus: EventBus) {
    let mut tick = tokio::time::interval(Duration::from_secs(60));
    loop {
        tick.tick().await;
        match scan_once(&db, &bus).await {
            Ok(Some((occ, due))) if occ + due > 0 => {
                tracing::info!(occurrences = occ, due_rules = due, "automation scan")
            }
            Ok(_) => {}
            Err(e) => tracing::warn!(error = %e, "automation scan failed"),
        }
    }
}
