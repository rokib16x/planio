//! Security emails ("new sign-in", "two-factor authentication turned off",
//! "email changed"…) through the shared mailer (`domains::notify::mail`: SMTP,
//! or logged in dev mode). Sent in the background; failures are logged.
//! `SECURITY_EMAILS=0` turns them off.

use planio_core::db::Db;

use crate::domains::notify::mail::{self, OutgoingEmail};

fn enabled() -> bool {
    std::env::var("SECURITY_EMAILS").map_or(true, |v| v != "0" && v != "false")
}

/// Email the teammate (at `to`, or their current address) about a security
/// event. `what` is one line ("Two-factor authentication was turned off").
pub fn send(db: &Db, teammate_id: &str, to: Option<String>, subject: &str, what: String) {
    if !enabled() {
        return;
    }
    let (db, teammate_id, subject) = (db.clone(), teammate_id.to_owned(), subject.to_owned());
    tokio::spawn(async move {
        let to = match to {
            Some(t) => t,
            None => {
                match sqlx::query_scalar::<_, String>("SELECT email FROM teammates WHERE id = $1")
                    .bind(&teammate_id)
                    .fetch_optional(&db)
                    .await
                {
                    Ok(Some(e)) => e,
                    _ => return,
                }
            }
        };
        let text = format!(
            "{what}\n\nIf this wasn't you, change your password and review your security settings:\n{}/settings/account\n\n— Planio",
            mail::public_url()
        );
        let email = OutgoingEmail {
            to,
            subject: format!("Planio: {subject}"),
            text,
            ..Default::default()
        };
        if let Err(e) = mail::from_env().send(&email).await {
            tracing::warn!(error = %e, "security email not sent");
        }
    });
}
