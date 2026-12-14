//! Optional invite emails. Planio works without email: the invite dialog
//! shows the link to copy. Sending uses the shared mailer
//! (`domains::notify::mail`, configured by `SMTP_*` and `PUBLIC_URL`) and is
//! only attempted when SMTP and `PUBLIC_URL` are set.

use crate::domains::notify::mail::{Mailer, OutgoingEmail, SmtpMailer};

/// Whether SMTP and `PUBLIC_URL` are configured.
pub fn configured() -> bool {
    crate::domains::notify::mail::smtp_configured()
        && std::env::var("PUBLIC_URL").is_ok_and(|u| !u.is_empty())
}

/// Send the invite email. Returns whether it was accepted by the SMTP server
/// (false when SMTP is not configured or sending failed; failures are logged).
pub async fn send_invite(to: &str, workspace: &str, inviter: &str, path: &str) -> bool {
    if !configured() {
        return false;
    }
    let base = std::env::var("PUBLIC_URL").unwrap_or_default();
    let link = format!("{}{path}", base.trim_end_matches('/'));
    let email = OutgoingEmail {
        to: to.to_owned(),
        subject: format!("{inviter} invited you to {workspace} on Planio"),
        text: format!(
            "{inviter} invited you to join the {workspace} workspace on Planio.\n\n\
             Open this link to accept (it expires in 7 days):\n{link}\n"
        ),
        ..Default::default()
    };
    match SmtpMailer::from_env() {
        Ok(Some(m)) => match m.send(&email).await {
            Ok(()) => true,
            Err(e) => {
                tracing::warn!(error = %e, "invite email failed");
                false
            }
        },
        Ok(None) => false,
        Err(e) => {
            tracing::warn!(error = %e, "invite email: bad SMTP configuration");
            false
        }
    }
}
