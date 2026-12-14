//! Workspace feature bundles: what a workspace shows beyond the core.
//!
//! The core (Home, My Tasks, Inbox, projects with List and Board, search,
//! settings) is always on. Everything else belongs to one [`Bundle`], which the
//! workspace owner picks during onboarding and can change later in
//! Settings → Features. Bundles only hide UI: the GraphQL API, the MCP server
//! and background jobs keep working whatever is switched on.

use serde::{Deserialize, Serialize};

/// A group of optional features, stored by its [`Bundle::key`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Bundle {
    /// Timeline, Calendar and Dashboard project tabs.
    Views,
    /// Files and Docs project tabs.
    FilesDocs,
    /// Messages, Goals and Portfolios.
    Team,
    /// Custom fields, saved views and bulk actions.
    Fields,
    /// Repeating tasks, rules, time tracking and Workload.
    Automation,
    /// Intake forms, importers, webhooks, API tokens and MCP.
    Integrations,
}

impl Bundle {
    pub const ALL: [Bundle; 6] = [
        Bundle::Views,
        Bundle::FilesDocs,
        Bundle::Team,
        Bundle::Fields,
        Bundle::Automation,
        Bundle::Integrations,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Bundle::Views => "views",
            Bundle::FilesDocs => "files_docs",
            Bundle::Team => "team",
            Bundle::Fields => "fields",
            Bundle::Automation => "automation",
            Bundle::Integrations => "integrations",
        }
    }

    pub fn from_key(key: &str) -> Option<Bundle> {
        Bundle::ALL.into_iter().find(|b| b.key() == key)
    }

    pub fn label(self) -> &'static str {
        match self {
            Bundle::Views => "Timeline, calendar and dashboard",
            Bundle::FilesDocs => "Files and docs",
            Bundle::Team => "Messages, goals and portfolios",
            Bundle::Fields => "Custom fields and saved views",
            Bundle::Automation => "Automation and time tracking",
            Bundle::Integrations => "Forms, imports and integrations",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Bundle::Views => {
                "See project work on a Gantt timeline, a calendar and a chart dashboard."
            }
            Bundle::FilesDocs => {
                "A Files tab with every attachment and a Docs tab for project notes."
            }
            Bundle::Team => "Workspace messages, goals with progress, and portfolios of projects.",
            Bundle::Fields => {
                "Your own task fields, filters you can save, and editing many tasks at once."
            }
            Bundle::Automation => {
                "Repeating tasks, project rules, a timer with time reports, and Workload."
            }
            Bundle::Integrations => {
                "Intake forms, Trello/Jira/Asana imports, webhooks, API tokens and MCP."
            }
        }
    }
}

/// A starting point offered by onboarding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Preset {
    JustMe,
    Team,
    Everything,
}

impl Preset {
    pub const ALL: [Preset; 3] = [Preset::JustMe, Preset::Team, Preset::Everything];

    pub fn label(self) -> &'static str {
        match self {
            Preset::JustMe => "Just me",
            Preset::Team => "A team",
            Preset::Everything => "Everything",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Preset::JustMe => "Simple lists and boards for your own tasks.",
            Preset::Team => "Shared projects with timelines, files and team updates.",
            Preset::Everything => "Every feature Planio has. You can turn things off later.",
        }
    }

    pub fn bundles(self) -> Vec<Bundle> {
        match self {
            Preset::JustMe => vec![],
            Preset::Team => vec![Bundle::Views, Bundle::FilesDocs, Bundle::Team],
            Preset::Everything => Bundle::ALL.to_vec(),
        }
    }
}

/// A workspace's feature choice, as the API returns it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceFeatures {
    /// Bundle keys that are on (unknown keys are ignored).
    pub enabled: Vec<String>,
    /// The owner finished onboarding (or the workspace predates it).
    pub onboarded: bool,
    /// The viewer may change the choice (workspace admins and owners).
    #[serde(default)]
    pub can_manage: bool,
}

impl Default for WorkspaceFeatures {
    /// Everything on: what the UI shows when the choice could not be loaded,
    /// so nothing disappears because of a failed request.
    fn default() -> Self {
        Self {
            enabled: Bundle::ALL.iter().map(|b| b.key().to_owned()).collect(),
            onboarded: true,
            can_manage: false,
        }
    }
}

impl WorkspaceFeatures {
    pub fn has(&self, bundle: Bundle) -> bool {
        self.enabled.iter().any(|k| k == bundle.key())
    }
}

/// Keep known keys only, in [`Bundle::ALL`] order, without duplicates.
pub fn normalize_keys<S: AsRef<str>>(keys: &[S]) -> Vec<String> {
    Bundle::ALL
        .iter()
        .filter(|b| keys.iter().any(|k| k.as_ref() == b.key()))
        .map(|b| b.key().to_owned())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_round_trip() {
        for b in Bundle::ALL {
            assert_eq!(Bundle::from_key(b.key()), Some(b));
        }
        assert_eq!(Bundle::from_key("nope"), None);
    }

    #[test]
    fn normalize_drops_unknown_and_duplicates() {
        assert_eq!(
            normalize_keys(&["team", "views", "bogus", "team"]),
            vec!["views".to_owned(), "team".to_owned()]
        );
    }

    #[test]
    fn presets_grow() {
        assert!(Preset::JustMe.bundles().is_empty());
        assert_eq!(Preset::Everything.bundles().len(), Bundle::ALL.len());
    }
}
