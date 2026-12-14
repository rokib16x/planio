//! The notification scheduler: a tokio interval in the server that
//!
//! - creates due-soon / overdue alerts (every 5 minutes),
//! - fires due "Remind me" reminders (every tick),
//! - sends notification emails: instant ones (after `NOTIFY_EMAIL_DELAY_SECS`,
//!   default 120, without further changes, and only while unread) and hourly /
//!   daily digests, with retries and exponential backoff.
//!
//! Safe with several server instances (see `planio_core::repo::notify::jobs`).
//! [`run_once`] does one pass (tests call it directly).

use std::{sync::Arc, time::Duration};

use planio_core::{
    Result,
    db::Db,
    repo::notify::{
        self as repo,
        email::{self, Links, SCOPE_ALL, unsubscribe_token},
        jobs::{self, EmailLog},
    },
};
use tokio::task::JoinHandle;

use super::mail::{Mailer, OutgoingEmail, public_url};

/// Scheduler settings.
#[derive(Clone)]
pub struct JobsConfig {
    /// Signs unsubscribe links (the server's `AUTH_SECRET`).
    pub secret: Vec<u8>,
    /// The app's origin for links.
    pub base_url: String,
    /// How long an entry must stay unchanged (and unread) before its instant email.
    pub email_delay: Duration,
    /// Time between passes.
    pub tick: Duration,
}

impl JobsConfig {
    /// From `PUBLIC_URL`, `NOTIFY_EMAIL_DELAY_SECS` (default 120) and
    /// `NOTIFY_TICK_SECS` (default 30).
    pub fn from_env(secret: &[u8]) -> Self {
        let secs = |k: &str, d: u64| {
            std::env::var(k)
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(d)
        };
        Self {
            secret: secret.to_vec(),
            base_url: public_url(),
            email_delay: Duration::from_secs(secs("NOTIFY_EMAIL_DELAY_SECS", 120)),
            tick: Duration::from_secs(secs("NOTIFY_TICK_SECS", 30).max(1)),
        }
    }

    fn links(&self, teammate_id: &str, scope: &str) -> Links {
        let url = |s: &str| {
            format!(
                "{}/api/notify/unsubscribe?t={}",
                self.base_url,
                unsubscribe_token(&self.secret, teammate_id, s)
            )
        };
        Links {
            base_url: self.base_url.clone(),
            unsubscribe: url(scope),
            unsubscribe_all: url(SCOPE_ALL),
        }
    }
}

/// What one pass did.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct RunReport {
    pub due_alerts: i32,
    pub reminders: i32,
    pub instant_emails: usize,
    pub digests: usize,
    pub failed: usize,
}

/// Run the scheduler until the process ends.
pub fn spawn(db: Db, mailer: Arc<dyn Mailer>, config: JobsConfig) -> JoinHandle<()> {
    tracing::info!(
        transport = mailer.transport(),
        delay_secs = config.email_delay.as_secs(),
        "notification scheduler started"
    );
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(config.tick);
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut last_due = None::<tokio::time::Instant>;
        let mut last_prune = tokio::time::Instant::now();
        loop {
            interval.tick().await;
            let due = last_due.is_none_or(|t| t.elapsed() >= Duration::from_secs(300));
            if due {
                last_due = Some(tokio::time::Instant::now());
            }
            match pass(&db, mailer.as_ref(), &config, due).await {
                Ok(r) if r != RunReport::default() => tracing::info!(?r, "notification jobs"),
                Ok(_) => {}
                Err(e) => tracing::warn!(error = %e, "notification jobs failed"),
            }
            if last_prune.elapsed() >= Duration::from_secs(24 * 3600) {
                last_prune = tokio::time::Instant::now();
                let _ = jobs::prune(&db).await;
            }
        }
    })
}

/// One full pass: due alerts, reminders, emails.
pub async fn run_once(db: &Db, mailer: &dyn Mailer, config: &JobsConfig) -> Result<RunReport> {
    pass(db, mailer, config, true).await
}

async fn pass(
    db: &Db,
    mailer: &dyn Mailer,
    config: &JobsConfig,
    due_alerts: bool,
) -> Result<RunReport> {
    let mut report = RunReport::default();
    if due_alerts {
        report.due_alerts = jobs::run_due_alerts(db).await?;
    }
    report.reminders = jobs::fire_reminders(db).await?;
    send_emails(db, mailer, config, &mut report).await?;
    Ok(report)
}

async fn deliver(
    db: &Db,
    mailer: &dyn Mailer,
    teammate_id: &str,
    kind: &str,
    email: &OutgoingEmail,
    ids: &[String],
) -> bool {
    let result = mailer.send(email).await;
    let error = result.as_ref().err().cloned();
    if let Some(e) = &error {
        tracing::warn!(error = %e, to = %email.to, "notification email failed");
    }
    let _ = jobs::log_email(
        db,
        EmailLog {
            teammate_id: Some(teammate_id),
            kind,
            to: &email.to,
            subject: &email.subject,
            notification_ids: ids,
            transport: mailer.transport(),
            error: error.as_deref(),
        },
    )
    .await;
    result.is_ok()
}

async fn send_emails(
    db: &Db,
    mailer: &dyn Mailer,
    config: &JobsConfig,
    report: &mut RunReport,
) -> Result<()> {
    jobs::skip_unwanted(db).await?;

    // Instant emails.
    loop {
        let claimed = jobs::claim_instant(db, config.email_delay, 50).await?;
        if claimed.is_empty() {
            break;
        }
        let n = claimed.len();
        for item in email::load_items(db, claimed).await? {
            let ids = vec![item.notification.id.clone()];
            let links = config.links(
                &item.notification.recipient_id,
                repo::category(&item.notification.kind),
            );
            let r = email::render_instant(&item, &links);
            let out = OutgoingEmail {
                to: item.recipient_email.clone(),
                subject: r.subject,
                text: r.text,
                html: Some(r.html),
                unsubscribe_url: Some(links.unsubscribe.clone()),
            };
            if deliver(
                db,
                mailer,
                &item.notification.recipient_id,
                "instant",
                &out,
                &ids,
            )
            .await
            {
                jobs::mark_sent(db, &ids).await?;
                report.instant_emails += 1;
            } else {
                jobs::mark_failed(db, &ids).await?;
                report.failed += 1;
            }
        }
        if n < 50 {
            break;
        }
    }

    // Digests.
    for (teammate, frequency) in jobs::digest_candidates(db).await? {
        if !jobs::claim_digest(db, &teammate).await? {
            continue;
        }
        let rows = jobs::claim_digest_items(db, &teammate).await?;
        let ids: Vec<String> = rows.iter().map(|n| n.id.clone()).collect();
        if rows.is_empty() {
            jobs::finish_digest(db, &teammate, &ids, true).await?;
            continue;
        }
        let items = email::load_items(db, rows).await?;
        let links = config.links(&teammate, SCOPE_ALL);
        let r = email::render_digest(&items, frequency, &links);
        let out = OutgoingEmail {
            to: items[0].recipient_email.clone(),
            subject: r.subject,
            text: r.text,
            html: Some(r.html),
            unsubscribe_url: Some(links.unsubscribe.clone()),
        };
        let ok = deliver(db, mailer, &teammate, "digest", &out, &ids).await;
        jobs::finish_digest(db, &teammate, &ids, ok).await?;
        if ok {
            report.digests += 1;
        } else {
            report.failed += 1;
        }
    }
    Ok(())
}
