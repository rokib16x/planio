//! Security: the second log-in step (`/login/2fa`), SSO buttons on the auth
//! pages, the Account & security settings (two-factor authentication,
//! sign-in methods, email, "download my data", security activity) and the
//! Admin Console's Security and Audit log tabs.

pub mod admin;
pub mod graphql;
pub mod login;
pub mod settings;

pub use admin::{AdminSecurityPanel, AuditLogPanel};
pub use login::{SsoButtons, TwoFactorLoginPage};
pub use settings::SecuritySettings;

use serde::Deserialize;
use serde_json::Value;

use crate::{
    auth::urlencode, components::ui::dates::date_prefs, features::task_detail::time::to_local,
    state::entities::parse_time,
};

/// "Mar 5, 5:30 pm" in the viewer's date preferences.
pub(crate) fn when(s: &str) -> String {
    let Some(t) = parse_time(s) else {
        return String::new();
    };
    let p = date_prefs();
    let l = to_local(t);
    format!("{}, {}", p.short_date(l.date()), p.time(l.time()))
}

/// A `data:` URL for a small text download (recovery codes, CSV).
pub(crate) fn text_data_url(mime: &str, text: &str) -> String {
    format!("data:{mime};charset=utf-8,{}", urlencode(text))
}

/// "1.2 MB".
pub(crate) fn size_label(bytes: f64) -> String {
    if bytes >= 1_048_576.0 {
        format!("{:.1} MB", bytes / 1_048_576.0)
    } else if bytes >= 1024.0 {
        format!("{:.0} KB", bytes / 1024.0)
    } else {
        format!("{bytes:.0} B")
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DataExport {
    pub id: String,
    pub kind: String,
    pub status: String,
    pub progress: i64,
    pub size_bytes: Option<f64>,
    pub error: Option<String>,
    pub created_at: String,
    pub expires_at: Option<String>,
    pub download_path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditEvent {
    pub id: String,
    pub action: String,
    #[serde(default)]
    pub actor_id: Option<String>,
    pub actor_email: Option<String>,
    #[serde(default)]
    pub target_type: Option<String>,
    #[serde(default)]
    pub target_id: Option<String>,
    pub ip: Option<String>,
    pub user_agent: Option<String>,
    pub metadata: Value,
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditPage {
    pub events: Vec<AuditEvent>,
    pub next_cursor: Option<String>,
}

/// A readable label for an action name.
pub(crate) fn action_label(action: &str) -> String {
    match action {
        "auth.login" => "Signed in".into(),
        "auth.login_failed" => "Failed sign-in".into(),
        "auth.signup" => "Account created".into(),
        "auth.two_factor_failed" => "Wrong two-factor code".into(),
        "two_factor.enabled" => "Two-factor authentication turned on".into(),
        "two_factor.disabled" => "Two-factor authentication turned off".into(),
        "two_factor.recovery_codes_regenerated" => "New recovery codes".into(),
        "two_factor.recovery_code_used" => "Recovery code used".into(),
        "two_factor.devices_forgotten" => "Remembered devices forgotten".into(),
        "sso.login" => "Signed in with SSO".into(),
        "sso.login_failed" => "Failed SSO sign-in".into(),
        "sso.linked" => "Sign-in provider linked".into(),
        "sso.unlinked" => "Sign-in provider unlinked".into(),
        "account.email_changed" => "Email changed".into(),
        "account.password_changed" => "Password changed".into(),
        "account.deleted" => "Account deleted".into(),
        "session.revoked" => "Session signed out".into(),
        "session.revoked_others" => "Other sessions signed out".into(),
        "api_token.created" => "API token created".into(),
        "api_token.revoked" => "API token revoked".into(),
        "oauth.grant_revoked" => "App access revoked".into(),
        "export.requested" => "Export requested".into(),
        "export.downloaded" => "Export downloaded".into(),
        other => other.replace(['.', '_'], " "),
    }
}

/// "Chrome on macOS · 203.0.113.7" from an event.
pub(crate) fn event_where(e: &AuditEvent) -> String {
    let device = e
        .user_agent
        .as_deref()
        .map(|ua| planio_core::models::device_label(Some(ua)))
        .unwrap_or_default();
    [device, e.ip.clone().unwrap_or_default()]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
}
