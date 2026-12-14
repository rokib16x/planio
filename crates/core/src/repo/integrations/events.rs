//! Event-bus topics raised by the integrations area. Other areas (the
//! notifications agent, webhooks) may consume them; payloads are JSON with
//! camelCase keys.
//!
//! | topic                  | scope        | payload                    |
//! |------------------------|--------------|----------------------------|
//! | `intakeFormSubmitted`  | form id      | [`FormSubmitted`]          |
//! | `docChanged`           | doc id       | [`super::docs::Doc`]       |
//! | `docsChanged`          | workspace    | [`DocsChanged`]            |
//! | `importJobUpdated`     | job id       | [`super::importers::ImportJob`] |
//!
//! Tasks created by form submissions and imports are also announced on the
//! usual task topics (`taskUpdated`, `projectTaskCreated`, `taskAssigned`, …),
//! so open views update and webhooks fire `task.created`.

use serde::{Deserialize, Serialize};

pub const FORM_SUBMITTED: &str = "intakeFormSubmitted";
pub const DOC_CHANGED: &str = "docChanged";
pub const DOCS_CHANGED: &str = "docsChanged";
pub const IMPORT_JOB_UPDATED: &str = "importJobUpdated";

/// A form submission created a task. `notify` lists the teammates who should
/// hear about it (the form's creator, the default assignee and the project's
/// owners), for the notifications area.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct FormSubmitted {
    pub form_id: String,
    pub form_title: String,
    pub workspace_id: String,
    pub project_id: String,
    pub submission_id: String,
    pub task_id: String,
    pub task_name: String,
    /// Signed-in submitter (members-only forms), else empty.
    pub submitter_id: String,
    /// The value of the first email field, if any.
    pub submitter_email: String,
    pub notify: Vec<String>,
}

/// The doc list of a workspace (or one of its projects) changed.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DocsChanged {
    pub doc_id: String,
    /// Empty for workspace docs.
    pub project_id: String,
    pub deleted: bool,
}
