//! Cloud file pickers ("Attach a file" → Dropbox, Google Drive, Box,
//! OneDrive/SharePoint). Each is enabled only when its keys are set:
//!
//! | Provider | Variables |
//! | --- | --- |
//! | Dropbox Chooser | `DROPBOX_APP_KEY` |
//! | Google Picker | `GOOGLE_PICKER_CLIENT_ID`, `GOOGLE_PICKER_API_KEY` (`GOOGLE_PICKER_APP_ID` optional: the Cloud project number) |
//! | Box Content Picker | `BOX_CLIENT_ID`, `BOX_CLIENT_SECRET` (the secret stays on the server: it exchanges the OAuth code) |
//! | OneDrive/SharePoint File Picker | `ONEDRIVE_CLIENT_ID` (`ONEDRIVE_ENDPOINT_HINT` optional: a SharePoint/OneDrive for Business URL) |
//!
//! Only public identifiers are sent to browsers.

use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderConfig {
    /// `dropbox` | `google_drive` | `box` | `onedrive`.
    pub id: &'static str,
    pub name: &'static str,
    pub configured: bool,
    /// Dropbox app key / Google OAuth client ID / Box client ID / Azure app ID.
    pub client_id: Option<String>,
    /// Google browser API key.
    pub api_key: Option<String>,
    /// Google Cloud project number.
    pub app_id: Option<String>,
    /// OneDrive: `ONEDRIVE_ENDPOINT_HINT` (a SharePoint URL for business accounts).
    pub endpoint_hint: Option<String>,
    /// Shown when the provider is not configured.
    pub hint: String,
}

fn get(var: &dyn Fn(&str) -> Option<String>, k: &str) -> Option<String> {
    var(k)
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty())
}

/// Providers from the environment.
pub fn from_env() -> Vec<ProviderConfig> {
    from_lookup(&|k| std::env::var(k).ok())
}

pub fn from_lookup(var: &dyn Fn(&str) -> Option<String>) -> Vec<ProviderConfig> {
    let hint = |name: &str, vars: &str| {
        format!("{name} isn't set up on this server yet. An admin needs to set {vars}.")
    };
    let dropbox = get(var, "DROPBOX_APP_KEY");
    let (g_client, g_key) = (
        get(var, "GOOGLE_PICKER_CLIENT_ID"),
        get(var, "GOOGLE_PICKER_API_KEY"),
    );
    let (box_id, box_secret) = (get(var, "BOX_CLIENT_ID"), get(var, "BOX_CLIENT_SECRET"));
    let onedrive = get(var, "ONEDRIVE_CLIENT_ID");
    vec![
        ProviderConfig {
            id: "dropbox",
            name: "Dropbox",
            configured: dropbox.is_some(),
            client_id: dropbox,
            api_key: None,
            app_id: None,
            endpoint_hint: None,
            hint: hint("Dropbox", "DROPBOX_APP_KEY"),
        },
        ProviderConfig {
            id: "google_drive",
            name: "Google Drive",
            configured: g_client.is_some() && g_key.is_some(),
            client_id: g_client,
            api_key: g_key,
            app_id: get(var, "GOOGLE_PICKER_APP_ID"),
            endpoint_hint: None,
            hint: hint(
                "Google Drive",
                "GOOGLE_PICKER_CLIENT_ID and GOOGLE_PICKER_API_KEY",
            ),
        },
        ProviderConfig {
            id: "box",
            name: "Box",
            configured: box_id.is_some() && box_secret.is_some(),
            client_id: box_id,
            api_key: None,
            app_id: None,
            endpoint_hint: None,
            hint: hint("Box", "BOX_CLIENT_ID and BOX_CLIENT_SECRET"),
        },
        ProviderConfig {
            id: "onedrive",
            name: "OneDrive/SharePoint",
            configured: onedrive.is_some(),
            client_id: onedrive,
            api_key: None,
            app_id: None,
            endpoint_hint: get(var, "ONEDRIVE_ENDPOINT_HINT"),
            hint: hint("OneDrive/SharePoint", "ONEDRIVE_CLIENT_ID"),
        },
    ]
}

/// Box OAuth credentials (server side), when configured.
pub fn box_credentials() -> Option<(String, String)> {
    let var = |k: &str| std::env::var(k).ok();
    Some((get(&var, "BOX_CLIENT_ID")?, get(&var, "BOX_CLIENT_SECRET")?))
}

/// Exchange a Box OAuth authorization code for an access token (used by the
/// Box Content Picker in the browser; Box tokens last about an hour).
pub async fn box_exchange_code(code: &str) -> crate::Result<String> {
    let (client_id, secret) =
        box_credentials().ok_or_else(|| crate::Error::Invalid("Box is not configured".into()))?;
    #[derive(serde::Deserialize)]
    struct Token {
        access_token: String,
    }
    let body = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("grant_type", "authorization_code")
        .append_pair("code", code)
        .append_pair("client_id", &client_id)
        .append_pair("client_secret", &secret)
        .finish();
    let res = reqwest::Client::new()
        .post("https://api.box.com/oauth2/token")
        .header("content-type", "application/x-www-form-urlencoded")
        .body(body)
        .timeout(std::time::Duration::from_secs(10))
        .send()
        .await
        .map_err(|e| crate::Error::Internal(format!("box token: {e}")))?;
    if !res.status().is_success() {
        return Err(crate::Error::Invalid(format!(
            "Box refused the authorization ({})",
            res.status().as_u16()
        )));
    }
    let bytes = res
        .bytes()
        .await
        .map_err(|e| crate::Error::Internal(format!("box token: {e}")))?;
    let t: Token = serde_json::from_slice(&bytes)
        .map_err(|_| crate::Error::Internal("box token: unexpected answer".into()))?;
    Ok(t.access_token)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn configured_only_with_keys() {
        let none = from_lookup(&|_| None);
        assert!(none.iter().all(|p| !p.configured && p.hint.contains("set")));
        let some = from_lookup(&|k| match k {
            "DROPBOX_APP_KEY" => Some("abc".into()),
            "GOOGLE_PICKER_CLIENT_ID" => Some("g".into()),
            "BOX_CLIENT_ID" => Some("b".into()),
            "BOX_CLIENT_SECRET" => Some("  ".into()),
            _ => None,
        });
        let by = |id: &str| some.iter().find(|p| p.id == id).unwrap();
        assert!(by("dropbox").configured);
        assert_eq!(by("dropbox").client_id.as_deref(), Some("abc"));
        assert!(!by("google_drive").configured, "needs the API key too");
        assert!(!by("box").configured, "blank secret");
        assert!(!by("onedrive").configured);
    }
}
