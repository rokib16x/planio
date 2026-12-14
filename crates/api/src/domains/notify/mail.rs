//! Outgoing email (`lettre`), shared by notification emails and invites.
//!
//! Configured from the environment:
//!
//! - `SMTP_HOST` (enables SMTP), `SMTP_PORT` (default 587 with STARTTLS, 465 with
//!   `SMTP_TLS=tls`), `SMTP_TLS` = `starttls` (default) | `tls` | `none` (plain,
//!   local relays only), `SMTP_USERNAME` / `SMTP_PASSWORD` (optional),
//!   `SMTP_FROM` (default `Planio <no-reply@localhost>`);
//! - `PUBLIC_URL`: the app's origin for links in emails.
//!
//! Without `SMTP_HOST`, [`from_env`] returns the dev-mode [`LogMailer`], which
//! logs each email (recipient, subject and text body) instead of sending it.

use std::{sync::Arc, time::Duration};

use futures::future::BoxFuture;
use lettre::{
    AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor,
    message::{MultiPart, header::ContentType},
    transport::smtp::authentication::Credentials,
};

/// One email to send.
#[derive(Debug, Clone, Default)]
pub struct OutgoingEmail {
    pub to: String,
    pub subject: String,
    pub text: String,
    /// HTML alternative (optional).
    pub html: Option<String>,
    /// `List-Unsubscribe` URL; with it the message also carries
    /// `List-Unsubscribe-Post: List-Unsubscribe=One-Click` (RFC 8058).
    pub unsubscribe_url: Option<String>,
}

/// Something that delivers emails.
pub trait Mailer: Send + Sync {
    fn send<'a>(&'a self, email: &'a OutgoingEmail) -> BoxFuture<'a, Result<(), String>>;
    /// `smtp` or `log` (recorded in `notification_emails.transport`).
    fn transport(&self) -> &'static str;
}

/// SMTP delivery.
pub struct SmtpMailer {
    transport: AsyncSmtpTransport<Tokio1Executor>,
    from: String,
}

impl SmtpMailer {
    /// From the `SMTP_*` variables; `None` when `SMTP_HOST` is not set.
    pub fn from_env() -> Result<Option<Self>, String> {
        let Some(host) = std::env::var("SMTP_HOST").ok().filter(|h| !h.is_empty()) else {
            return Ok(None);
        };
        let tls = std::env::var("SMTP_TLS").unwrap_or_else(|_| "starttls".into());
        let mut builder = match tls.as_str() {
            "none" => AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(&host),
            "tls" => {
                AsyncSmtpTransport::<Tokio1Executor>::relay(&host).map_err(|e| e.to_string())?
            }
            _ => AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(&host)
                .map_err(|e| e.to_string())?,
        };
        if let Some(port) = std::env::var("SMTP_PORT").ok().and_then(|p| p.parse().ok()) {
            builder = builder.port(port);
        }
        if let (Ok(user), Ok(pass)) = (
            std::env::var("SMTP_USERNAME"),
            std::env::var("SMTP_PASSWORD"),
        ) && !user.is_empty()
        {
            builder = builder.credentials(Credentials::new(user, pass));
        }
        Ok(Some(Self {
            transport: builder.timeout(Some(Duration::from_secs(15))).build(),
            from: from_address(),
        }))
    }
}

/// `SMTP_FROM` or the default sender.
pub fn from_address() -> String {
    std::env::var("SMTP_FROM")
        .ok()
        .filter(|f| !f.is_empty())
        .unwrap_or_else(|| "Planio <no-reply@localhost>".into())
}

/// Build the MIME message (text, or text + HTML alternative).
pub fn build_message(from: &str, email: &OutgoingEmail) -> Result<Message, String> {
    let mut b = Message::builder()
        .from(from.parse().map_err(|e| format!("bad SMTP_FROM: {e}"))?)
        .to(email
            .to
            .parse()
            .map_err(|e| format!("bad recipient address: {e}"))?)
        .subject(email.subject.clone());
    if let Some(url) = &email.unsubscribe_url {
        b = b
            .header(ListUnsubscribe(format!("<{url}>")))
            .header(ListUnsubscribePost);
    }
    match &email.html {
        Some(html) => b.multipart(MultiPart::alternative_plain_html(
            email.text.clone(),
            html.clone(),
        )),
        None => b.header(ContentType::TEXT_PLAIN).body(email.text.clone()),
    }
    .map_err(|e| e.to_string())
}

impl Mailer for SmtpMailer {
    fn send<'a>(&'a self, email: &'a OutgoingEmail) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            let message = build_message(&self.from, email)?;
            self.transport
                .send(message)
                .await
                .map(|_| ())
                .map_err(|e| e.to_string())
        })
    }

    fn transport(&self) -> &'static str {
        "smtp"
    }
}

/// Dev mode: log emails instead of sending them.
pub struct LogMailer;

impl Mailer for LogMailer {
    fn send<'a>(&'a self, email: &'a OutgoingEmail) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            tracing::info!(
                to = %email.to,
                subject = %email.subject,
                unsubscribe = email.unsubscribe_url.as_deref().unwrap_or(""),
                "email (dev mode, SMTP_HOST not set; not sent):\n{}",
                email.text
            );
            Ok(())
        })
    }

    fn transport(&self) -> &'static str {
        "log"
    }
}

/// The configured mailer: SMTP when `SMTP_HOST` is set, else the [`LogMailer`].
pub fn from_env() -> Arc<dyn Mailer> {
    match SmtpMailer::from_env() {
        Ok(Some(m)) => Arc::new(m),
        Ok(None) => Arc::new(LogMailer),
        Err(e) => {
            tracing::error!(error = %e, "bad SMTP configuration; logging emails instead");
            Arc::new(LogMailer)
        }
    }
}

/// Whether real SMTP delivery is configured.
pub fn smtp_configured() -> bool {
    std::env::var("SMTP_HOST").is_ok_and(|h| !h.is_empty())
}

/// `PUBLIC_URL` without a trailing slash (or a local default for dev mode).
pub fn public_url() -> String {
    std::env::var("PUBLIC_URL")
        .ok()
        .filter(|u| !u.is_empty())
        .unwrap_or_else(|| {
            let addr =
                std::env::var("LEPTOS_SITE_ADDR").unwrap_or_else(|_| "127.0.0.1:3000".into());
            format!("http://{addr}")
        })
        .trim_end_matches('/')
        .to_owned()
}

#[derive(Clone)]
struct ListUnsubscribe(String);

impl lettre::message::header::Header for ListUnsubscribe {
    fn name() -> lettre::message::header::HeaderName {
        lettre::message::header::HeaderName::new_from_ascii_str("List-Unsubscribe")
    }
    fn parse(s: &str) -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        Ok(Self(s.to_owned()))
    }
    fn display(&self) -> lettre::message::header::HeaderValue {
        lettre::message::header::HeaderValue::new(Self::name(), self.0.clone())
    }
}

#[derive(Clone)]
struct ListUnsubscribePost;

impl lettre::message::header::Header for ListUnsubscribePost {
    fn name() -> lettre::message::header::HeaderName {
        lettre::message::header::HeaderName::new_from_ascii_str("List-Unsubscribe-Post")
    }
    fn parse(_: &str) -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        Ok(Self)
    }
    fn display(&self) -> lettre::message::header::HeaderValue {
        lettre::message::header::HeaderValue::new(
            Self::name(),
            "List-Unsubscribe=One-Click".to_owned(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_click_unsubscribe_headers() {
        let m = build_message(
            "Planio <no-reply@example.com>",
            &OutgoingEmail {
                to: "sam@example.com".into(),
                subject: "Hi".into(),
                text: "Text".into(),
                html: Some("<p>Html</p>".into()),
                unsubscribe_url: Some("https://p.example/api/notify/unsubscribe?t=abc".into()),
            },
        )
        .unwrap();
        let raw = String::from_utf8(m.formatted()).unwrap();
        assert!(raw.contains("List-Unsubscribe: <https://p.example/api/notify/unsubscribe?t=abc>"));
        assert!(raw.contains("List-Unsubscribe-Post: List-Unsubscribe=One-Click"));
        assert!(raw.contains("multipart/alternative"));
    }
}
