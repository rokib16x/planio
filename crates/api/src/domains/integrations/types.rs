//! Output and input types of the integrations group (built from
//! `planio_core::repo::integrations` rows; events travel on the bus as the
//! core rows).

use async_graphql::{ID, InputObject, SimpleObject};
use chrono::{DateTime, Utc};
use planio_core::repo::integrations::{
    docs, events::DocsChanged, forms, importers, palette::PaletteItem, webhooks,
};

use crate::scalars::{Any, Map, fmt_time};

fn t(d: &DateTime<Utc>) -> String {
    fmt_time(d)
}

fn ot(d: &Option<DateTime<Utc>>) -> Option<String> {
    d.as_ref().map(fmt_time)
}

fn oid(s: &Option<String>) -> Option<ID> {
    s.clone().filter(|s| !s.is_empty()).map(ID)
}

// ---------------------------------------------------------------------------
// Palette

/// A command-palette search result or recent item.
#[derive(SimpleObject, Clone, Debug)]
pub struct PaletteResult {
    /// `task`, `project`, `person`, `portfolio`, `goal`, `saved_search`, `doc`.
    pub kind: String,
    pub id: ID,
    pub title: String,
    pub subtitle: String,
    /// The app path to open.
    pub href: String,
    pub completed: bool,
    /// The project of a task or project doc, else null.
    pub project_id: Option<ID>,
    pub score: i32,
}

impl From<PaletteItem> for PaletteResult {
    fn from(i: PaletteItem) -> Self {
        Self {
            kind: i.kind,
            id: ID(i.id),
            title: i.title,
            subtitle: i.subtitle,
            href: i.href,
            completed: i.completed,
            project_id: oid(&Some(i.project_id)),
            score: i.score,
        }
    }
}

// ---------------------------------------------------------------------------
// Forms

#[derive(SimpleObject, InputObject, Clone, Debug, Default)]
#[graphql(input_name = "IntakeFormFieldInput")]
pub struct IntakeFormField {
    /// Stable id (letters, digits, `-`, `_`); empty on input = generated.
    #[graphql(default)]
    pub id: String,
    /// `short_text`, `long_text`, `number`, `date`, `single_choice`,
    /// `multi_choice`, `file`, `email`.
    pub kind: String,
    pub label: String,
    #[graphql(default)]
    pub help: String,
    #[graphql(default)]
    pub required: bool,
    /// Choices of `single_choice` / `multi_choice` fields.
    #[graphql(default)]
    pub options: Vec<String>,
    /// Task field the answer fills: `name`, `description`, `due_date`,
    /// `assignee`, `section`, `tags`, `custom:<customFieldId>`, or empty (listed
    /// in the description).
    #[graphql(default)]
    pub map_to: String,
}

impl From<forms::FormField> for IntakeFormField {
    fn from(f: forms::FormField) -> Self {
        Self {
            id: f.id,
            kind: f.kind,
            label: f.label,
            help: f.help,
            required: f.required,
            options: f.options,
            map_to: f.map_to,
        }
    }
}

impl From<IntakeFormField> for forms::FormField {
    fn from(f: IntakeFormField) -> Self {
        Self {
            id: f.id,
            kind: f.kind,
            label: f.label,
            help: f.help,
            required: f.required,
            options: f.options,
            map_to: f.map_to,
        }
    }
}

#[derive(SimpleObject, Clone, Debug)]
pub struct IntakeForm {
    pub id: ID,
    pub workspace_id: ID,
    pub project_id: ID,
    pub title: String,
    pub description: String,
    pub fields: Vec<IntakeFormField>,
    pub is_enabled: bool,
    pub members_only: bool,
    /// Default section of created tasks.
    pub section_id: Option<ID>,
    /// Default assignee of created tasks.
    pub assignee_id: Option<ID>,
    /// Tags added to created tasks.
    pub tag_ids: Vec<ID>,
    pub confirmation_message: String,
    pub created_by: ID,
    pub created_at: String,
    pub updated_at: String,
    /// The public link (path), `/forms/<id>`.
    pub link: String,
    pub submission_count: i32,
}

impl IntakeForm {
    pub fn new(f: forms::Form, submission_count: i64) -> Self {
        Self {
            link: format!("/forms/{}", f.id),
            id: ID(f.id),
            workspace_id: ID(f.workspace_id),
            project_id: ID(f.project_id),
            title: f.title,
            description: f.description,
            fields: f.fields.into_iter().map(Into::into).collect(),
            is_enabled: f.is_enabled,
            members_only: f.members_only,
            section_id: oid(&f.section_id),
            assignee_id: oid(&f.assignee_id),
            tag_ids: f.tag_ids.into_iter().map(ID).collect(),
            confirmation_message: f.confirmation_message,
            created_by: ID(f.created_by),
            created_at: t(&f.created_at),
            updated_at: t(&f.updated_at),
            submission_count: i32::try_from(submission_count).unwrap_or(i32::MAX),
        }
    }
}

/// What anyone with a form's link sees.
#[derive(SimpleObject, Clone, Debug)]
pub struct PublicIntakeForm {
    pub id: ID,
    pub title: String,
    pub description: String,
    pub fields: Vec<PublicIntakeFormField>,
    pub members_only: bool,
    /// False when the form is disabled or can't take submissions.
    pub available: bool,
    pub confirmation_message: String,
    /// `hcaptcha`, `turnstile` or empty.
    pub captcha_provider: String,
    pub captcha_site_key: String,
}

#[derive(SimpleObject, Clone, Debug)]
pub struct PublicIntakeFormField {
    pub id: String,
    pub kind: String,
    pub label: String,
    pub help: String,
    pub required: bool,
    pub options: Vec<String>,
}

impl From<forms::PublicForm> for PublicIntakeForm {
    fn from(f: forms::PublicForm) -> Self {
        Self {
            id: ID(f.id),
            title: f.title,
            description: f.description,
            fields: f
                .fields
                .into_iter()
                .map(|x| PublicIntakeFormField {
                    id: x.id,
                    kind: x.kind,
                    label: x.label,
                    help: x.help,
                    required: x.required,
                    options: x.options,
                })
                .collect(),
            members_only: f.members_only,
            available: f.available,
            confirmation_message: f.confirmation_message,
            captcha_provider: f.captcha_provider,
            captcha_site_key: f.captcha_site_key,
        }
    }
}

#[derive(SimpleObject, Clone, Debug)]
pub struct IntakeFormAnswer {
    pub field_id: String,
    pub label: String,
    pub value: String,
    pub files: Vec<String>,
}

#[derive(SimpleObject, Clone, Debug)]
pub struct IntakeFormSubmission {
    pub id: ID,
    pub form_id: ID,
    pub task_id: Option<ID>,
    pub submitter_id: Option<ID>,
    pub submitter_email: String,
    pub answers: Vec<IntakeFormAnswer>,
    pub created_at: String,
}

impl From<forms::Submission> for IntakeFormSubmission {
    fn from(s: forms::Submission) -> Self {
        Self {
            id: ID(s.id),
            form_id: ID(s.form_id),
            task_id: oid(&s.task_id),
            submitter_id: oid(&s.submitter_id),
            submitter_email: s.submitter_email,
            answers: s
                .answers
                .into_iter()
                .map(|a| IntakeFormAnswer {
                    field_id: a.field_id,
                    label: a.label,
                    value: a.value,
                    files: a.files,
                })
                .collect(),
            created_at: t(&s.created_at),
        }
    }
}

/// The result of a submission.
#[derive(SimpleObject, Clone, Debug)]
pub struct IntakeFormSubmitResult {
    pub ok: bool,
    pub confirmation_message: String,
    /// The created task (null when the submission was dropped as spam).
    pub task_id: Option<ID>,
}

// ---------------------------------------------------------------------------
// Webhooks

#[derive(SimpleObject, Clone, Debug)]
pub struct Webhook {
    pub id: ID,
    pub workspace_id: ID,
    pub url: String,
    pub description: String,
    pub events: Vec<String>,
    pub is_enabled: bool,
    pub consecutive_failures: i32,
    /// Why the webhook was disabled automatically (empty otherwise).
    pub disabled_reason: String,
    /// `whsec_…1a2b` (the secret itself is only returned on create / rotate).
    pub secret_hint: String,
    /// Whose visibility the webhook follows (see `docs/WEBHOOKS.md`).
    pub created_by: ID,
    pub created_at: String,
    pub updated_at: String,
}

impl From<webhooks::Webhook> for Webhook {
    fn from(w: webhooks::Webhook) -> Self {
        Self {
            secret_hint: w.secret_hint(),
            id: ID(w.id),
            workspace_id: ID(w.workspace_id),
            url: w.url,
            description: w.description,
            events: w.events,
            is_enabled: w.is_enabled,
            consecutive_failures: w.consecutive_failures,
            disabled_reason: w.disabled_reason,
            created_by: ID(w.created_by),
            created_at: t(&w.created_at),
            updated_at: t(&w.updated_at),
        }
    }
}

/// A webhook with its signing secret (only after create / rotate).
#[derive(SimpleObject, Clone, Debug)]
pub struct WebhookWithSecret {
    pub webhook: Webhook,
    pub secret: String,
}

impl From<webhooks::Webhook> for WebhookWithSecret {
    fn from(w: webhooks::Webhook) -> Self {
        Self {
            secret: w.secret.clone(),
            webhook: w.into(),
        }
    }
}

#[derive(SimpleObject, Clone, Debug)]
pub struct WebhookDelivery {
    pub id: ID,
    pub webhook_id: ID,
    pub event_type: String,
    /// `pending`, `sending`, `succeeded` or `failed`.
    pub status: String,
    pub attempts: i32,
    pub next_attempt_at: String,
    pub response_code: Option<i32>,
    pub response_body: String,
    pub latency_ms: Option<i32>,
    pub error: String,
    pub payload: Any,
    pub created_at: String,
    pub delivered_at: Option<String>,
}

impl From<webhooks::Delivery> for WebhookDelivery {
    fn from(d: webhooks::Delivery) -> Self {
        Self {
            id: ID(d.id),
            webhook_id: ID(d.webhook_id),
            event_type: d.event_type,
            status: d.status,
            attempts: d.attempts,
            next_attempt_at: t(&d.next_attempt_at),
            response_code: d.response_code,
            response_body: d.response_body,
            latency_ms: d.latency_ms,
            error: d.error,
            payload: Any(d.payload),
            created_at: t(&d.created_at),
            delivered_at: ot(&d.delivered_at),
        }
    }
}

#[derive(SimpleObject, Clone, Debug)]
pub struct WebhookEventType {
    #[graphql(name = "type")]
    pub kind: String,
    pub description: String,
}

// ---------------------------------------------------------------------------
// Importers

#[derive(SimpleObject, Clone, Debug)]
pub struct ImportSource {
    /// `trello`, `trello_json`, `jira`, `asana`, `monday`, `csv`.
    pub source: String,
    pub label: String,
    /// The file the source expects: `csv` or `json`.
    pub format: String,
}

/// Which column feeds which task field (header names).
#[derive(SimpleObject, InputObject, Clone, Debug, Default)]
#[graphql(input_name = "ImportMappingInput")]
pub struct ImportMapping {
    pub name: Option<String>,
    pub description: Option<String>,
    pub section: Option<String>,
    pub assignee: Option<String>,
    pub due_date: Option<String>,
    pub start_date: Option<String>,
    pub completed: Option<String>,
    pub tags: Option<String>,
    pub parent: Option<String>,
    pub external_id: Option<String>,
    pub comments: Option<String>,
}

impl From<importers::Mapping> for ImportMapping {
    fn from(m: importers::Mapping) -> Self {
        Self {
            name: m.name,
            description: m.description,
            section: m.section,
            assignee: m.assignee,
            due_date: m.due_date,
            start_date: m.start_date,
            completed: m.completed,
            tags: m.tags,
            parent: m.parent,
            external_id: m.external_id,
            comments: m.comments,
        }
    }
}

impl From<ImportMapping> for importers::Mapping {
    fn from(m: ImportMapping) -> Self {
        let f = |v: Option<String>| v.filter(|s| !s.trim().is_empty());
        Self {
            name: f(m.name),
            description: f(m.description),
            section: f(m.section),
            assignee: f(m.assignee),
            due_date: f(m.due_date),
            start_date: f(m.start_date),
            completed: f(m.completed),
            tags: f(m.tags),
            parent: f(m.parent),
            external_id: f(m.external_id),
            comments: f(m.comments),
        }
    }
}

#[derive(SimpleObject, Clone, Debug)]
pub struct ImportPreviewRow {
    pub line: i32,
    pub name: String,
    pub section: String,
    pub assignee: String,
    pub due_date: Option<String>,
    pub completed: bool,
    pub tags: Vec<String>,
    pub parent: String,
    pub subtasks: i32,
    pub comments: i32,
    pub description: String,
}

#[derive(SimpleObject, Clone, Debug, Default)]
pub struct ImportReport {
    pub rows: i32,
    pub tasks_created: i32,
    pub subtasks_created: i32,
    pub sections_created: Vec<String>,
    pub tags_created: Vec<String>,
    pub comments_created: i32,
    pub completed: i32,
    pub assigned: i32,
    pub unmatched_assignees: Vec<String>,
    pub skipped_existing: i32,
    pub warnings: Vec<String>,
}

fn n(v: usize) -> i32 {
    i32::try_from(v).unwrap_or(i32::MAX)
}

impl From<importers::Report> for ImportReport {
    fn from(r: importers::Report) -> Self {
        Self {
            rows: n(r.rows),
            tasks_created: n(r.tasks_created),
            subtasks_created: n(r.subtasks_created),
            sections_created: r.sections_created,
            tags_created: r.tags_created,
            comments_created: n(r.comments_created),
            completed: n(r.completed),
            assigned: n(r.assigned),
            unmatched_assignees: r.unmatched_assignees,
            skipped_existing: n(r.skipped_existing),
            warnings: r.warnings,
        }
    }
}

#[derive(SimpleObject, Clone, Debug)]
pub struct ImportPreview {
    pub source: String,
    pub headers: Vec<String>,
    pub mapping: ImportMapping,
    /// The first rows as they would be imported.
    pub sample: Vec<ImportPreviewRow>,
    /// Dry run: what the import would create.
    pub report: ImportReport,
    pub already_imported_at: Option<String>,
}

impl From<importers::Preview> for ImportPreview {
    fn from(p: importers::Preview) -> Self {
        Self {
            source: p.source.as_str().to_owned(),
            headers: p.headers,
            mapping: p.mapping.into(),
            sample: p
                .sample
                .into_iter()
                .map(|r| ImportPreviewRow {
                    line: n(r.line),
                    name: r.name,
                    section: r.section,
                    assignee: r.assignee,
                    due_date: ot(&r.due),
                    completed: r.completed,
                    tags: r.tags,
                    parent: r.parent,
                    subtasks: n(r.subtasks.len()),
                    comments: n(r.comments.len()),
                    description: r.description.chars().take(200).collect(),
                })
                .collect(),
            report: p.report.into(),
            already_imported_at: ot(&p.already_imported_at),
        }
    }
}

#[derive(SimpleObject, Clone, Debug)]
pub struct ImportJob {
    pub id: ID,
    pub workspace_id: ID,
    pub project_id: ID,
    pub created_by: ID,
    pub source: String,
    pub file_name: String,
    /// `queued`, `running`, `succeeded` or `failed`.
    pub status: String,
    pub total: i32,
    pub processed: i32,
    pub report: ImportReport,
    pub error: String,
    pub created_at: String,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
}

impl From<importers::ImportJob> for ImportJob {
    fn from(j: importers::ImportJob) -> Self {
        let report: importers::Report = serde_json::from_value(j.report).unwrap_or_default();
        Self {
            id: ID(j.id),
            workspace_id: ID(j.workspace_id),
            project_id: ID(j.project_id),
            created_by: ID(j.created_by),
            source: j.source,
            file_name: j.file_name,
            status: j.status,
            total: j.total,
            processed: j.processed,
            report: report.into(),
            error: j.error,
            created_at: t(&j.created_at),
            started_at: ot(&j.started_at),
            finished_at: ot(&j.finished_at),
        }
    }
}

// ---------------------------------------------------------------------------
// Docs

#[derive(SimpleObject, Clone, Debug)]
pub struct Doc {
    pub id: ID,
    pub workspace_id: ID,
    /// Null for workspace docs.
    pub project_id: Option<ID>,
    pub parent_id: Option<ID>,
    pub title: String,
    /// ProseMirror JSON.
    pub body: Map,
    pub position: f64,
    /// Bumped by every save; pass it back as `baseVersion`.
    pub version: i32,
    pub created_by: Option<ID>,
    pub updated_by: Option<ID>,
    pub created_at: String,
    pub updated_at: String,
}

impl From<docs::Doc> for Doc {
    fn from(d: docs::Doc) -> Self {
        Self {
            id: ID(d.id),
            workspace_id: ID(d.workspace_id),
            project_id: oid(&d.project_id),
            parent_id: oid(&d.parent_id),
            title: d.title,
            body: Map(d.body),
            position: d.position,
            version: d.version,
            created_by: oid(&d.created_by),
            updated_by: oid(&d.updated_by),
            created_at: t(&d.created_at),
            updated_at: t(&d.updated_at),
        }
    }
}

#[derive(SimpleObject, Clone, Debug)]
pub struct DocVersion {
    pub id: ID,
    pub doc_id: ID,
    pub version: i32,
    pub title: String,
    pub body: Map,
    pub created_by: Option<ID>,
    pub created_at: String,
}

impl From<docs::DocVersion> for DocVersion {
    fn from(v: docs::DocVersion) -> Self {
        Self {
            id: ID(v.id),
            doc_id: ID(v.doc_id),
            version: v.version,
            title: v.title,
            body: Map(v.body),
            created_by: oid(&v.created_by),
            created_at: t(&v.created_at),
        }
    }
}

/// A doc list changed (`docsChanged`).
#[derive(SimpleObject, Clone, Debug)]
pub struct DocsChangedEvent {
    pub doc_id: ID,
    pub project_id: Option<ID>,
    pub deleted: bool,
}

impl From<DocsChanged> for DocsChangedEvent {
    fn from(e: DocsChanged) -> Self {
        Self {
            doc_id: ID(e.doc_id),
            project_id: oid(&Some(e.project_id)),
            deleted: e.deleted,
        }
    }
}

#[derive(SimpleObject, Clone, Debug)]
pub struct DeleteDocPayload {
    pub id: ID,
    /// The doc and its sub-pages.
    pub deleted_ids: Vec<ID>,
}
