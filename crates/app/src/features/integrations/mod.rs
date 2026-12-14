//! Integrations & productivity (API group `domains/integrations`):
//!
//! - [`palette`]: the command palette (Ctrl/⌘+K and the header button):
//!   jump to anything, recent items and actions; other areas add actions
//!   with [`palette::PaletteState::register`];
//! - [`forms`]: the project "Forms" tab (builder, preview, submissions) and
//!   the public `/forms/:id` page;
//! - [`webhooks`]: Settings → Webhooks (workspace admins);
//! - [`import`]: `/import` (Trello, Jira, Asana, Monday, Trello JSON);
//! - [`docs`]: the project "Docs" tab and workspace docs (`/docs`).

pub mod docs;
pub mod forms;
pub mod graphql;
pub mod import;
pub mod palette;
pub mod webhooks;

use serde::de::DeserializeOwned;
use serde_json::Value;

pub use docs::{ProjectDocsResources, ProjectDocsTab, WorkspaceDocsPage};
pub use forms::{FormThanksPage, ProjectFormsTab, PublicFormPage};
pub use import::ImportPage;
pub use palette::{CommandPalette, PaletteButton, provide_palette};
pub use webhooks::WebhooksSettings;

use crate::{
    api::{gql, handle_error},
    components::ui::dates::{date_prefs, parse_local, tz_offset},
};

/// Run a document and decode one top-level field.
pub(crate) async fn fetch<T: DeserializeOwned>(
    doc: &str,
    field: &str,
    vars: Value,
) -> Result<T, String> {
    let v = gql::<Value>(doc, vars)
        .await
        .map_err(|e| handle_error(e).to_string())?;
    serde_json::from_value(v.get(field).cloned().unwrap_or(Value::Null)).map_err(|e| e.to_string())
}

/// `Jan 5, 3:30 pm` in the viewer's date and time format.
pub(crate) fn when(ts: &str) -> String {
    let p = date_prefs();
    parse_local(ts, tz_offset())
        .map(|t| format!("{}, {}", p.short_date(t.date_naive()), p.time(t.time())))
        .unwrap_or_default()
}

/// Copy text to the clipboard and confirm with a toast.
pub(crate) fn copy_text(text: &str, message: &'static str) {
    crate::features::project::commands::copy_with_toast(text.to_owned(), message);
}

/// The site origin (`https://host`), for absolute links (browser only).
pub(crate) fn origin() -> String {
    #[cfg(feature = "hydrate")]
    {
        leptos::prelude::window()
            .location()
            .origin()
            .unwrap_or_default()
    }
    #[cfg(not(feature = "hydrate"))]
    {
        String::new()
    }
}
