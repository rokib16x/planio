//! Intake forms: a project's form, shared as a link (`/forms/:id`), whose
//! submissions create tasks.
//!
//! - **Fields** ([`FormField`]): short / long text, number, date, single /
//!   multi choice, file upload, email. Each may be mapped (`mapTo`) to the
//!   task's `name`, `description`, `due_date`, `assignee` (a workspace member
//!   matched by email or name), `section` (an existing section, by name) or
//!   `tags` (existing workspace tags, by name); unmapped answers are listed in
//!   the task description. `custom:<fieldId>` maps to a custom field through
//!   [`set_custom_field_hook`] (the custom-fields area registers it; without
//!   a hook the answer goes to the description).
//! - **Access**: forms are created and edited by Members who may change the
//!   project. A form is only reachable while enabled and its project is
//!   neither archived nor in the trash. Public forms need no login;
//!   "members only" forms need a signed-in member of the workspace. The
//!   public view ([`PublicForm`]) never shows the project or its name.
//! - **Spam**: a honeypot field (a filled honeypot is accepted silently and
//!   dropped), per-client and per-form rate limits ([`CLIENT_LIMIT`],
//!   [`FORM_HOURLY_LIMIT`]; the client address is only stored hashed) and an
//!   optional hCaptcha / Cloudflare Turnstile check ([`CaptchaConfig`], from
//!   `FORMS_CAPTCHA_PROVIDER`, `FORMS_CAPTCHA_SITE_KEY`,
//!   `FORMS_CAPTCHA_SECRET`).
//! - **Submissions** create a task in the form's project (default section,
//!   assignee and tags from the form unless a mapped field says otherwise),
//!   attach uploaded files through the media layer (task attachments of the
//!   task's first story), and are recorded in `intake_form_submissions`.
//!   [`emit_submitted`] broadcasts the task on the usual topics and
//!   [`super::events::FORM_SUBMITTED`] for notifications.

use std::{
    collections::HashMap,
    future::Future,
    pin::Pin,
    sync::{Arc, OnceLock},
};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::types::Json;

use super::{
    clip,
    events::{FORM_SUBMITTED, FormSubmitted},
    project_member_writer, sha256_hex,
    taskgen::{self, Created, TaskSpec},
};
use crate::{
    Error, Result,
    db::Db,
    events::EventBus,
    id::new_id,
    repo::{
        collab::roles::{Role, require_role},
        media::{
            Media,
            objects::{self, Purpose, Stored},
        },
        planning::{project_access, projects::parse_date, text::text_doc},
        social::files::file_type_id,
        tasks::assign_task,
    },
};

/// Most submissions from one client per form in [`CLIENT_WINDOW_MINUTES`].
pub const CLIENT_LIMIT: i64 = 5;
pub const CLIENT_WINDOW_MINUTES: i64 = 10;
/// Most submissions per form and hour (all clients).
pub const FORM_HOURLY_LIMIT: i64 = 200;
/// Most fields per form, files per submission, characters per answer.
pub const MAX_FIELDS: usize = 40;
pub const MAX_FILES: usize = 5;
pub const MAX_ANSWER_CHARS: usize = 10_000;
/// The honeypot's form field name.
pub const HONEYPOT: &str = "website";

pub const FIELD_KINDS: &[&str] = &[
    "short_text",
    "long_text",
    "number",
    "date",
    "single_choice",
    "multi_choice",
    "file",
    "email",
];

pub const MAP_TARGETS: &[&str] = &[
    "",
    "name",
    "description",
    "due_date",
    "assignee",
    "section",
    "tags",
];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct FormField {
    pub id: String,
    pub kind: String,
    pub label: String,
    pub help: String,
    pub required: bool,
    pub options: Vec<String>,
    /// See the module docs (`""` = description listing).
    pub map_to: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Form {
    pub id: String,
    pub workspace_id: String,
    pub project_id: String,
    pub title: String,
    pub description: String,
    #[sqlx(json)]
    pub fields: Vec<FormField>,
    pub is_enabled: bool,
    pub members_only: bool,
    pub section_id: Option<String>,
    pub assignee_id: Option<String>,
    #[sqlx(json)]
    pub tag_ids: Vec<String>,
    pub confirmation_message: String,
    pub created_by: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// What `/forms/:id` shows (no project, mappings or defaults).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PublicForm {
    pub id: String,
    pub title: String,
    pub description: String,
    pub fields: Vec<PublicField>,
    pub members_only: bool,
    /// `false` when the form is disabled or its project archived / trashed.
    pub available: bool,
    pub confirmation_message: String,
    pub captcha_provider: String,
    pub captcha_site_key: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PublicField {
    pub id: String,
    pub kind: String,
    pub label: String,
    pub help: String,
    pub required: bool,
    pub options: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Answer {
    pub field_id: String,
    pub label: String,
    pub value: String,
    /// Uploaded file names (file fields).
    #[serde(default)]
    pub files: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Submission {
    pub id: String,
    pub form_id: String,
    pub task_id: Option<String>,
    pub submitter_id: Option<String>,
    pub submitter_email: String,
    #[sqlx(json)]
    pub answers: Vec<Answer>,
    pub created_at: DateTime<Utc>,
}

/// Form settings for create / update (`None` keeps the current value).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FormInput {
    pub title: Option<String>,
    pub description: Option<String>,
    pub fields: Option<Vec<FormField>>,
    pub is_enabled: Option<bool>,
    pub members_only: Option<bool>,
    /// `Some("")` clears.
    pub section_id: Option<String>,
    pub assignee_id: Option<String>,
    pub tag_ids: Option<Vec<String>>,
    pub confirmation_message: Option<String>,
}

// ---------------------------------------------------------------------------
// Custom-field extension point
// ---------------------------------------------------------------------------

/// Sets a custom field on a task: `(db, task_id, custom_field_id, value, actor)`.
pub type CustomFieldHook = Arc<
    dyn Fn(Db, String, String, String, String) -> Pin<Box<dyn Future<Output = Result<()>> + Send>>
        + Send
        + Sync,
>;

static CUSTOM_FIELD_HOOK: OnceLock<CustomFieldHook> = OnceLock::new();

/// Register how `custom:<id>` mappings set custom fields (the custom-fields
/// area calls this once at startup with its `set_field_value`). Returns
/// `false` when a hook was already set.
pub fn set_custom_field_hook(hook: CustomFieldHook) -> bool {
    CUSTOM_FIELD_HOOK.set(hook).is_ok()
}

fn custom_target(map_to: &str) -> Option<&str> {
    map_to.strip_prefix("custom:").filter(|s| !s.is_empty())
}

// ---------------------------------------------------------------------------
// Captcha
// ---------------------------------------------------------------------------

/// Optional captcha for public forms.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CaptchaConfig {
    /// `hcaptcha` or `turnstile`; empty = off.
    pub provider: String,
    pub site_key: String,
    pub secret: String,
}

impl CaptchaConfig {
    pub fn from_env() -> Self {
        let get = |k: &str| std::env::var(k).unwrap_or_default().trim().to_owned();
        let provider = get("FORMS_CAPTCHA_PROVIDER").to_ascii_lowercase();
        let c = Self {
            provider,
            site_key: get("FORMS_CAPTCHA_SITE_KEY"),
            secret: get("FORMS_CAPTCHA_SECRET"),
        };
        if c.enabled() { c } else { Self::default() }
    }

    pub fn enabled(&self) -> bool {
        matches!(self.provider.as_str(), "hcaptcha" | "turnstile")
            && !self.site_key.is_empty()
            && !self.secret.is_empty()
    }

    /// The response field the widget posts.
    pub fn response_field(&self) -> &'static str {
        match self.provider.as_str() {
            "turnstile" => "cf-turnstile-response",
            _ => "h-captcha-response",
        }
    }

    fn verify_url(&self) -> &'static str {
        match self.provider.as_str() {
            "turnstile" => "https://challenges.cloudflare.com/turnstile/v0/siteverify",
            _ => "https://api.hcaptcha.com/siteverify",
        }
    }

    /// Ask the provider whether `token` is valid.
    pub async fn verify(&self, token: &str, client_ip: &str) -> Result<bool> {
        if !self.enabled() {
            return Ok(true);
        }
        if token.trim().is_empty() {
            return Ok(false);
        }
        let client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(8))
            .build()
            .map_err(|e| Error::Internal(format!("http client: {e}")))?;
        let mut form = vec![("secret", self.secret.as_str()), ("response", token)];
        if !client_ip.is_empty() {
            form.push(("remoteip", client_ip));
        }
        let body = form
            .iter()
            .map(|(k, v)| {
                format!(
                    "{k}={}",
                    url::form_urlencoded::byte_serialize(v.as_bytes()).collect::<String>()
                )
            })
            .collect::<Vec<_>>()
            .join("&");
        let res = client
            .post(self.verify_url())
            .header("content-type", "application/x-www-form-urlencoded")
            .body(body)
            .send()
            .await
            .map_err(|e| Error::Internal(format!("captcha: {e}")))?;
        let text = res
            .text()
            .await
            .map_err(|e| Error::Internal(format!("captcha: {e}")))?;
        let v: Value = serde_json::from_str(&text).unwrap_or_default();
        Ok(v.get("success").and_then(Value::as_bool).unwrap_or(false))
    }
}

// ---------------------------------------------------------------------------
// Management
// ---------------------------------------------------------------------------

const COLS: &str = "id, workspace_id, project_id, title, description, fields, is_enabled, members_only, section_id, assignee_id, tag_ids, confirmation_message, created_by, created_at, updated_at";

async fn load(db: &Db, id: &str) -> Result<Form> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {COLS} FROM intake_forms WHERE id = $1"
    )))
    .bind(id)
    .fetch_optional(db)
    .await?
    .ok_or_else(|| Error::NotFound(format!("form {id}")))
}

/// A form the viewer may see (project visible, workspace member).
pub async fn get(db: &Db, viewer: &str, id: &str) -> Result<Form> {
    let f = load(db, id).await?;
    project_access(db, viewer, &f.project_id)
        .await
        .map_err(|_| Error::NotFound(format!("form {id}")))?;
    Ok(f)
}

/// The project's forms, newest first.
pub async fn list(db: &Db, viewer: &str, project_id: &str) -> Result<Vec<Form>> {
    project_access(db, viewer, project_id).await?;
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {COLS} FROM intake_forms WHERE project_id = $1 ORDER BY created_at DESC, id"
    )))
    .bind(project_id)
    .fetch_all(db)
    .await?)
}

/// Check and normalize fields: known kinds and targets, ids, at most one
/// field per task target (except tags), choices for choice fields.
pub fn normalize_fields(fields: Vec<FormField>) -> Result<Vec<FormField>> {
    if fields.len() > MAX_FIELDS {
        return Err(Error::Invalid(format!("at most {MAX_FIELDS} fields")));
    }
    let mut out: Vec<FormField> = Vec::with_capacity(fields.len());
    for mut f in fields {
        if !FIELD_KINDS.contains(&f.kind.as_str()) {
            return Err(Error::Invalid(format!("unknown field kind {:?}", f.kind)));
        }
        f.id = f.id.trim().to_ascii_lowercase();
        if f.id.is_empty() {
            f.id = taskgen::short_id();
        }
        if f.id.len() > 40
            || !f
                .id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        {
            return Err(Error::Invalid(
                "field ids use letters, digits, - and _".into(),
            ));
        }
        if out.iter().any(|o| o.id == f.id) {
            return Err(Error::Invalid(format!("duplicate field id {:?}", f.id)));
        }
        f.label = clip(&f.label, 200);
        if f.label.is_empty() {
            return Err(Error::Invalid("every field needs a label".into()));
        }
        f.help = clip(&f.help, 500);
        f.options = f
            .options
            .iter()
            .map(|o| clip(o, 200))
            .filter(|o| !o.is_empty())
            .take(100)
            .collect();
        let choice = matches!(f.kind.as_str(), "single_choice" | "multi_choice");
        if choice && f.options.is_empty() {
            return Err(Error::Invalid(format!("{:?} needs options", f.label)));
        }
        if !choice {
            f.options.clear();
        }
        f.map_to = f.map_to.trim().to_owned();
        let ok = match f.map_to.as_str() {
            "" => true,
            "name" => matches!(
                f.kind.as_str(),
                "short_text" | "long_text" | "email" | "single_choice"
            ),
            "description" => matches!(f.kind.as_str(), "short_text" | "long_text"),
            "due_date" => f.kind == "date",
            "assignee" => matches!(f.kind.as_str(), "email" | "short_text" | "single_choice"),
            "section" => matches!(f.kind.as_str(), "single_choice" | "short_text"),
            "tags" => matches!(
                f.kind.as_str(),
                "multi_choice" | "single_choice" | "short_text"
            ),
            other => custom_target(other).is_some() && f.kind != "file",
        };
        if !ok {
            return Err(Error::Invalid(format!(
                "a {} field can't be mapped to {:?}",
                f.kind, f.map_to
            )));
        }
        if !f.map_to.is_empty() && f.map_to != "tags" && out.iter().any(|o| o.map_to == f.map_to) {
            return Err(Error::Invalid(format!(
                "only one field can be mapped to {}",
                f.map_to
            )));
        }
        out.push(f);
    }
    Ok(out)
}

/// The default fields of a new form: the request's title (task name), details
/// (description) and the requester's email.
pub fn default_fields() -> Vec<FormField> {
    vec![
        FormField {
            id: "title".into(),
            kind: "short_text".into(),
            label: "Request title".into(),
            required: true,
            map_to: "name".into(),
            ..Default::default()
        },
        FormField {
            id: "details".into(),
            kind: "long_text".into(),
            label: "Details".into(),
            map_to: "description".into(),
            ..Default::default()
        },
        FormField {
            id: "email".into(),
            kind: "email".into(),
            label: "Your email".into(),
            required: true,
            ..Default::default()
        },
    ]
}

async fn check_defaults(db: &Db, f: &Form) -> Result<()> {
    if let Some(s) = &f.section_id {
        let ok: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM project_task_sections WHERE id = $1 AND project_id = $2)",
        )
        .bind(s)
        .bind(&f.project_id)
        .fetch_one(db)
        .await?;
        if !ok {
            return Err(Error::Invalid("the section is not in the project".into()));
        }
    }
    if let Some(a) = &f.assignee_id {
        crate::repo::util::ensure_member(db, a, &f.workspace_id)
            .await
            .map_err(|_| Error::Invalid("the assignee is not a member of the workspace".into()))?;
    }
    for t in &f.tag_ids {
        let ok: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM tags WHERE id = $1 AND workspace_id = $2)",
        )
        .bind(t)
        .bind(&f.workspace_id)
        .fetch_one(db)
        .await?;
        if !ok {
            return Err(Error::Invalid("unknown tag".into()));
        }
    }
    Ok(())
}

fn apply(f: &mut Form, input: FormInput) -> Result<()> {
    if let Some(t) = input.title {
        f.title = clip(&t, 255);
    }
    if f.title.is_empty() {
        return Err(Error::Invalid("the form needs a title".into()));
    }
    if let Some(d) = input.description {
        f.description = clip(&d, 5000);
    }
    if let Some(fields) = input.fields {
        f.fields = normalize_fields(fields)?;
    }
    if let Some(v) = input.is_enabled {
        f.is_enabled = v;
    }
    if let Some(v) = input.members_only {
        f.members_only = v;
    }
    if let Some(s) = input.section_id {
        f.section_id = Some(s).filter(|s| !s.is_empty());
    }
    if let Some(a) = input.assignee_id {
        f.assignee_id = Some(a).filter(|s| !s.is_empty());
    }
    if let Some(t) = input.tag_ids {
        let mut t: Vec<String> = t.into_iter().filter(|s| !s.is_empty()).collect();
        t.dedup();
        f.tag_ids = t;
    }
    if let Some(m) = input.confirmation_message {
        f.confirmation_message = clip(&m, 2000);
    }
    Ok(())
}

async fn save(db: &Db, f: &Form, insert: bool) -> Result<Form> {
    let q = if insert {
        sqlx::query_as(sqlx::AssertSqlSafe(format!(
            r#"INSERT INTO intake_forms (id, workspace_id, project_id, title, description, fields, is_enabled,
                 members_only, section_id, assignee_id, tag_ids, confirmation_message, created_by)
               VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13) RETURNING {COLS}"#
        )))
        .bind(&f.id)
        .bind(&f.workspace_id)
        .bind(&f.project_id)
    } else {
        sqlx::query_as(sqlx::AssertSqlSafe(format!(
            r#"UPDATE intake_forms SET title = $2, description = $3, fields = $4, is_enabled = $5,
                 members_only = $6, section_id = $7, assignee_id = $8, tag_ids = $9,
                 confirmation_message = $10, updated_at = now()
               WHERE id = $1 RETURNING {COLS}"#
        )))
        .bind(&f.id)
    };
    let q = q
        .bind(&f.title)
        .bind(&f.description)
        .bind(Json(&f.fields))
        .bind(f.is_enabled)
        .bind(f.members_only)
        .bind(&f.section_id)
        .bind(&f.assignee_id)
        .bind(Json(&f.tag_ids))
        .bind(&f.confirmation_message);
    let q = if insert { q.bind(&f.created_by) } else { q };
    Ok(q.fetch_one(db).await?)
}

/// `createIntakeForm`: a new (disabled) form with the default fields unless
/// `fields` is given.
pub async fn create(db: &Db, viewer: &str, project_id: &str, input: FormInput) -> Result<Form> {
    let ws = project_member_writer(db, viewer, project_id).await?;
    let now = Utc::now();
    let mut f = Form {
        id: new_id("0IF"),
        workspace_id: ws,
        project_id: project_id.to_owned(),
        title: String::new(),
        description: String::new(),
        fields: default_fields(),
        is_enabled: false,
        members_only: false,
        section_id: None,
        assignee_id: None,
        tag_ids: vec![],
        confirmation_message: String::new(),
        created_by: viewer.to_owned(),
        created_at: now,
        updated_at: now,
    };
    apply(&mut f, input)?;
    check_defaults(db, &f).await?;
    save(db, &f, true).await
}

/// `updateIntakeForm`.
pub async fn update(db: &Db, viewer: &str, id: &str, input: FormInput) -> Result<Form> {
    let mut f = get(db, viewer, id).await?;
    project_member_writer(db, viewer, &f.project_id).await?;
    apply(&mut f, input)?;
    check_defaults(db, &f).await?;
    save(db, &f, false).await
}

/// `deleteIntakeForm` (its submissions go too; created tasks stay).
pub async fn delete(db: &Db, viewer: &str, id: &str) -> Result<Form> {
    let f = get(db, viewer, id).await?;
    project_member_writer(db, viewer, &f.project_id).await?;
    sqlx::query("DELETE FROM intake_forms WHERE id = $1")
        .bind(id)
        .execute(db)
        .await?;
    Ok(f)
}

/// The form's submissions, newest first.
pub async fn submissions(
    db: &Db,
    viewer: &str,
    form_id: &str,
    limit: i64,
) -> Result<Vec<Submission>> {
    get(db, viewer, form_id).await?;
    Ok(sqlx::query_as(
        r#"SELECT id, form_id, task_id, submitter_id, submitter_email, answers, created_at
           FROM intake_form_submissions WHERE form_id = $1 ORDER BY created_at DESC, id DESC LIMIT $2"#,
    )
    .bind(form_id)
    .bind(limit.clamp(1, 500))
    .fetch_all(db)
    .await?)
}

/// Number of submissions per form of a project.
pub async fn submission_counts(db: &Db, project_id: &str) -> Result<HashMap<String, i64>> {
    let rows: Vec<(String, i64)> = sqlx::query_as(
        r#"SELECT s.form_id, count(*) FROM intake_form_submissions s
           JOIN intake_forms f ON f.id = s.form_id WHERE f.project_id = $1 GROUP BY s.form_id"#,
    )
    .bind(project_id)
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().collect())
}

// ---------------------------------------------------------------------------
// Public side
// ---------------------------------------------------------------------------

async fn project_open(db: &Db, project_id: &str) -> Result<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM projects WHERE id = $1 AND archived_at IS NULL AND deleted_at IS NULL)",
    )
    .bind(project_id)
    .fetch_one(db)
    .await?)
}

/// `/forms/:id`: the form as anyone with the link sees it (`NotFound` for
/// unknown ids). `available` is false when it can't take submissions.
pub async fn public_form(db: &Db, id: &str, captcha: &CaptchaConfig) -> Result<PublicForm> {
    let f = load(db, id).await?;
    let available = f.is_enabled && project_open(db, &f.project_id).await?;
    Ok(PublicForm {
        id: f.id,
        title: f.title,
        description: f.description,
        fields: f
            .fields
            .into_iter()
            .map(|x| PublicField {
                id: x.id,
                kind: x.kind,
                label: x.label,
                help: x.help,
                required: x.required,
                options: x.options,
            })
            .collect(),
        members_only: f.members_only,
        available,
        confirmation_message: f.confirmation_message,
        captcha_provider: if f.members_only {
            String::new()
        } else {
            captcha.provider.clone()
        },
        captcha_site_key: if f.members_only {
            String::new()
        } else {
            captcha.site_key.clone()
        },
    })
}

/// An uploaded file of a submission.
pub struct UploadedFile {
    pub field_id: String,
    pub name: String,
    pub bytes: Vec<u8>,
}

/// A submission as posted.
#[derive(Default)]
pub struct SubmitInput {
    /// `(fieldId, value)`; multi-choice fields repeat their id.
    pub values: Vec<(String, String)>,
    pub files: Vec<UploadedFile>,
    /// The honeypot's value (must be empty).
    pub honeypot: String,
    pub captcha_token: String,
    /// The client's address (only its hash is stored).
    pub client_ip: String,
    /// The signed-in teammate, if any.
    pub viewer: Option<String>,
}

/// What a submission did.
pub enum SubmitOutcome {
    /// Created a task.
    Created(Box<Submitted>),
    /// Looked like spam (honeypot): nothing was created, but the client is
    /// shown the normal confirmation.
    Dropped,
}

pub struct Submitted {
    pub submission: Submission,
    pub event: FormSubmitted,
    pub confirmation_message: String,
    created: Created,
}

fn invalid(m: impl Into<String>) -> Error {
    Error::Invalid(m.into())
}

fn valid_email(s: &str) -> bool {
    let s = s.trim();
    let Some((local, domain)) = s.split_once('@') else {
        return false;
    };
    !local.is_empty()
        && domain.contains('.')
        && !domain.starts_with('.')
        && !domain.ends_with('.')
        && !s.contains(char::is_whitespace)
        && s.len() <= 254
}

/// Validate answers against the fields; returns `fieldId → values`.
fn collect_answers(
    fields: &[FormField],
    values: &[(String, String)],
    files: &[UploadedFile],
) -> Result<HashMap<String, Vec<String>>> {
    let mut by: HashMap<String, Vec<String>> = HashMap::new();
    for (k, v) in values {
        if fields.iter().any(|f| f.id == *k) {
            let v = v.trim();
            if v.chars().count() > MAX_ANSWER_CHARS {
                return Err(invalid("an answer is too long"));
            }
            if !v.is_empty() {
                by.entry(k.clone()).or_default().push(v.to_owned());
            }
        }
    }
    if files.len() > MAX_FILES {
        return Err(invalid(format!("at most {MAX_FILES} files")));
    }
    for file in files {
        match fields.iter().find(|f| f.id == file.field_id) {
            Some(f) if f.kind == "file" => {}
            _ => return Err(invalid("a file was sent for a field that takes no files")),
        }
    }
    for f in fields {
        let vals = by.get(&f.id).cloned().unwrap_or_default();
        let has_file = files.iter().any(|x| x.field_id == f.id);
        if f.required && vals.is_empty() && !has_file {
            return Err(invalid(format!("{:?} is required", f.label)));
        }
        if vals.len() > 1 && f.kind != "multi_choice" {
            return Err(invalid(format!("{:?} takes one value", f.label)));
        }
        for v in &vals {
            let ok = match f.kind.as_str() {
                "number" => v.parse::<f64>().is_ok_and(f64::is_finite),
                "date" => chrono::NaiveDate::parse_from_str(v, "%Y-%m-%d").is_ok(),
                "email" => valid_email(v),
                "single_choice" | "multi_choice" => f.options.iter().any(|o| o == v),
                "short_text" => v.chars().count() <= 500 && !v.contains('\n'),
                "file" => false,
                _ => true,
            };
            if !ok {
                return Err(invalid(format!("{:?} has an invalid value", f.label)));
            }
        }
    }
    Ok(by)
}

fn client_hash(ip: &str) -> String {
    if ip.is_empty() {
        String::new()
    } else {
        sha256_hex(format!("planio-form-client:{ip}").as_bytes())
    }
}

/// Spam limits (per client and per form).
async fn check_rate(db: &Db, form_id: &str, hash: &str) -> Result<()> {
    if !hash.is_empty() {
        let n: i64 = sqlx::query_scalar(
            r#"SELECT count(*) FROM intake_form_submissions
               WHERE form_id = $1 AND client_hash = $2
                 AND created_at > now() - make_interval(mins => $3::int)"#,
        )
        .bind(form_id)
        .bind(hash)
        .bind(CLIENT_WINDOW_MINUTES as i32)
        .fetch_one(db)
        .await?;
        if n >= CLIENT_LIMIT {
            return Err(Error::Conflict(
                "too many submissions; please try again in a few minutes".into(),
            ));
        }
    }
    let n: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM intake_form_submissions WHERE form_id = $1 AND created_at > now() - interval '1 hour'",
    )
    .bind(form_id)
    .fetch_one(db)
    .await?;
    if n >= FORM_HOURLY_LIMIT {
        return Err(Error::Conflict(
            "this form is receiving too many submissions; please try again later".into(),
        ));
    }
    Ok(())
}

/// Submit a form (see the module docs). Errors: `NotFound` (unknown or
/// unavailable form), `Unauthorized` / `Forbidden` (members-only form),
/// `Invalid` (answers, captcha), `Conflict` (rate limit).
pub async fn submit(
    db: &Db,
    media: &Media,
    captcha: &CaptchaConfig,
    form_id: &str,
    input: SubmitInput,
) -> Result<SubmitOutcome> {
    let form = load(db, form_id).await?;
    if !form.is_enabled || !project_open(db, &form.project_id).await? {
        return Err(Error::NotFound(format!("form {form_id}")));
    }
    let member = match &input.viewer {
        Some(v) => require_role(db, v, &form.workspace_id, Role::Guest)
            .await
            .is_ok()
            .then(|| v.clone()),
        None => None,
    };
    if form.members_only {
        if input.viewer.is_none() {
            return Err(Error::Unauthorized);
        }
        if member.is_none() {
            return Err(Error::Forbidden);
        }
    }
    if !input.honeypot.trim().is_empty() {
        return Ok(SubmitOutcome::Dropped);
    }
    let hash = client_hash(&input.client_ip);
    check_rate(db, &form.id, &hash).await?;
    if !form.members_only
        && !captcha
            .verify(&input.captcha_token, &input.client_ip)
            .await?
    {
        return Err(invalid("please complete the captcha"));
    }
    let answers = collect_answers(&form.fields, &input.values, &input.files)?;

    // Files first (outside the transaction); removed again if anything fails.
    let opts = media.attachment_options();
    let mut stored: Vec<(String, Stored)> = Vec::new();
    for f in &input.files {
        match objects::store_and_record(
            db,
            media,
            &f.name,
            &f.bytes,
            &opts,
            Purpose::Attachment,
            Some(&form.workspace_id),
            member.as_deref(),
        )
        .await
        {
            Ok((s, _)) => stored.push((f.field_id.clone(), s)),
            Err(e) => {
                for (_, s) in &stored {
                    let _ = media.remove(db, &s.key).await;
                }
                return Err(e);
            }
        }
    }
    match create_task(db, &form, member.as_deref(), &answers, &stored, &hash).await {
        Ok(s) => Ok(SubmitOutcome::Created(Box::new(s))),
        Err(e) => {
            for (_, s) in &stored {
                let _ = media.remove(db, &s.key).await;
            }
            Err(e)
        }
    }
}

async fn create_task(
    db: &Db,
    form: &Form,
    member: Option<&str>,
    answers: &HashMap<String, Vec<String>>,
    stored: &[(String, Stored)],
    client_hash: &str,
) -> Result<Submitted> {
    let actor = member.unwrap_or(&form.created_by).to_owned();
    let first = |target: &str| -> Option<(&FormField, String)> {
        form.fields
            .iter()
            .find(|f| f.map_to == target)
            .and_then(|f| {
                answers
                    .get(&f.id)
                    .and_then(|v| v.first())
                    .map(|v| (f, v.clone()))
            })
    };
    // The submitter's email: an unmapped email field first (a mapped one is
    // usually someone else, e.g. the assignee).
    let mut email_fields: Vec<&FormField> =
        form.fields.iter().filter(|f| f.kind == "email").collect();
    email_fields.sort_by_key(|f| !f.map_to.is_empty());
    let submitter_email = email_fields
        .iter()
        .find_map(|f| answers.get(&f.id).and_then(|v| v.first()).cloned())
        .unwrap_or_default();
    let name = first("name").map(|(_, v)| v).unwrap_or_else(|| {
        let who = if submitter_email.is_empty() {
            "submission".to_owned()
        } else {
            submitter_email.clone()
        };
        format!("{}: {who}", form.title)
    });

    // The answer list.
    let mut listing: Vec<Answer> = Vec::new();
    for f in &form.fields {
        let vals = answers.get(&f.id).cloned().unwrap_or_default();
        let files: Vec<String> = stored
            .iter()
            .filter(|(id, _)| *id == f.id)
            .map(|(_, s)| s.name.clone())
            .collect();
        if vals.is_empty() && files.is_empty() {
            continue;
        }
        listing.push(Answer {
            field_id: f.id.clone(),
            label: f.label.clone(),
            value: vals.join(", "),
            files,
        });
    }

    let mut tx = db.begin().await?;
    let mut known_sections = taskgen::sections(&mut tx, &form.project_id).await?;
    let mut created = Created::default();
    let section_id = match first("section").and_then(|(_, v)| {
        known_sections
            .iter()
            .find(|s| s.name.eq_ignore_ascii_case(v.trim()))
            .map(|s| s.id.clone())
    }) {
        Some(id) => id,
        None => match &form.section_id {
            Some(id) if known_sections.iter().any(|s| s.id == *id) => id.clone(),
            _ => {
                taskgen::first_section(
                    &mut tx,
                    &form.project_id,
                    &mut known_sections,
                    &mut created.sections,
                )
                .await?
            }
        },
    };
    let members = taskgen::members(&mut tx, &form.workspace_id).await?;
    let assignee = first("assignee")
        .and_then(|(_, v)| taskgen::match_member(&members, &v))
        .or_else(|| form.assignee_id.clone());
    let due = first("due_date").and_then(|(_, v)| parse_date(&v));

    // Description: the mapped text, then the other answers.
    let mut text = first("description").map(|(_, v)| v).unwrap_or_default();
    let hook = CUSTOM_FIELD_HOOK.get();
    let other: Vec<&Answer> = listing
        .iter()
        .filter(|a| {
            let f = form.fields.iter().find(|f| f.id == a.field_id);
            f.is_some_and(|f| {
                f.map_to.is_empty() || (custom_target(&f.map_to).is_some() && hook.is_none())
            })
        })
        .collect();
    if !other.is_empty() {
        if !text.is_empty() {
            text.push_str("\n\n");
        }
        for a in other {
            let mut v = a.value.clone();
            if !a.files.is_empty() {
                if !v.is_empty() {
                    v.push_str(", ");
                }
                v.push_str(&format!("attached: {}", a.files.join(", ")));
            }
            text.push_str(&format!("{}: {v}\n", a.label));
        }
    }
    text.push_str(&format!("\nSubmitted through the form \"{}\".", form.title));
    let ins = taskgen::insert_task(
        &mut tx,
        TaskSpec {
            created_by: &actor,
            name: &name,
            description: Some(text_doc(text.trim())),
            start: None,
            due,
            completed: false,
            project_section: Some((&form.project_id, &section_id)),
            parent: None,
        },
    )
    .await?;
    let task_id = ins.task.id.clone();

    // Tags: the form's defaults plus mapped answers (existing tags only).
    let mut tag_ids: Vec<String> = form.tag_ids.clone();
    let mut known_tags = taskgen::workspace_tags(&mut tx, &form.workspace_id).await?;
    for f in form.fields.iter().filter(|f| f.map_to == "tags") {
        for v in answers.get(&f.id).cloned().unwrap_or_default() {
            for name in v.split(',') {
                if let Some(id) = taskgen::tag_named(
                    &mut tx,
                    &form.workspace_id,
                    name,
                    &mut known_tags,
                    false,
                    &mut created.tags,
                )
                .await?
                {
                    tag_ids.push(id);
                }
            }
        }
    }
    tag_ids.sort();
    tag_ids.dedup();
    for t in &tag_ids {
        let ok: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM tags WHERE id = $1 AND workspace_id = $2)",
        )
        .bind(t)
        .bind(&form.workspace_id)
        .fetch_one(&mut *tx)
        .await?;
        if ok {
            taskgen::add_tag(&mut tx, &task_id, t).await?;
        }
    }
    if !tag_ids.is_empty() {
        created.tagged_tasks.push(task_id.clone());
    }

    // Attachments on the first story.
    for (_, s) in stored {
        let file_type_id = file_type_id(db, s.kind).await?;
        let row: crate::models::TaskFile = sqlx::query_as(
            r#"INSERT INTO task_files (id, name, src, attached, file_type_id, project_id, task_id, task_feed_id)
               VALUES ($1, $2, $3, true, $4, $5, $6, $7) RETURNING *"#,
        )
        .bind(<crate::models::TaskFile as crate::id::Prefixed>::new_id())
        .bind(s.name.chars().take(255).collect::<String>())
        .bind(&s.src)
        .bind(file_type_id)
        .bind(&form.project_id)
        .bind(&task_id)
        .bind(&ins.feed_id)
        .fetch_one(&mut *tx)
        .await?;
        created.files.push(row);
    }

    let submission: Submission = sqlx::query_as(
        r#"INSERT INTO intake_form_submissions (id, form_id, task_id, submitter_id, submitter_email, answers, client_hash)
           VALUES ($1, $2, $3, $4, $5, $6, $7)
           RETURNING id, form_id, task_id, submitter_id, submitter_email, answers, created_at"#,
    )
    .bind(new_id("0IS"))
    .bind(&form.id)
    .bind(&task_id)
    .bind(member)
    .bind(&submitter_email)
    .bind(Json(&listing))
    .bind(client_hash)
    .fetch_one(&mut *tx)
    .await?;
    let task_name = ins.task.name.clone();
    created.tasks.push((ins.task, ins.project_task));
    tx.commit().await?;

    // After commit: assignment (My Tasks row) and custom fields.
    if let Some(a) = assignee {
        match assign_task(db, &task_id, &a, &form.workspace_id).await {
            Ok(res) => created.assignments.push(res),
            Err(e) => tracing::warn!(error = %e, "form submission: could not assign"),
        }
    }
    if let Some(hook) = hook {
        for f in &form.fields {
            if let (Some(target), Some(v)) = (custom_target(&f.map_to), answers.get(&f.id))
                && let Err(e) = hook(
                    db.clone(),
                    task_id.clone(),
                    target.to_owned(),
                    v.join(", "),
                    actor.clone(),
                )
                .await
            {
                tracing::warn!(error = %e, field = %target, "form submission: custom field");
            }
        }
    }

    // Who hears about it: the form's creator, the default assignee and the
    // project's owners (not the submitter).
    let owners: Vec<String> = sqlx::query_scalar(
        "SELECT teammate_id FROM project_teammates WHERE project_id = $1 AND is_owner",
    )
    .bind(&form.project_id)
    .fetch_all(db)
    .await?;
    let mut notify = vec![form.created_by.clone()];
    notify.extend(form.assignee_id.clone());
    notify.extend(owners);
    notify.sort();
    notify.dedup();
    notify.retain(|t| Some(t.as_str()) != member);
    // An explicit Inbox entry ("new form submission") for each of them,
    // through the notifications area's `planio_notify` (respects their
    // preferences and mutes; one entry per submission).
    for recipient in &notify {
        let r = sqlx::query(
            r#"SELECT planio_notify($1, $2, 'task_added', $3, $4, $5, NULL, NULL, $6, $7)"#,
        )
        .bind(recipient)
        .bind(member)
        .bind(&form.workspace_id)
        .bind(&task_id)
        .bind(&form.project_id)
        .bind(json!({
            "source": "form",
            "formId": form.id,
            "formTitle": form.title,
            "submitterEmail": submitter_email,
            "excerpt": format!("New submission of \"{}\"", form.title),
        }))
        .bind(format!("form_submitted:{}", submission.id))
        .execute(db)
        .await;
        if let Err(e) = r {
            tracing::warn!(error = %e, "form submission: notification failed");
        }
    }

    Ok(Submitted {
        event: FormSubmitted {
            form_id: form.id.clone(),
            form_title: form.title.clone(),
            workspace_id: form.workspace_id.clone(),
            project_id: form.project_id.clone(),
            submission_id: submission.id.clone(),
            task_id,
            task_name,
            submitter_id: member.unwrap_or_default().to_owned(),
            submitter_email,
            notify,
        },
        submission,
        confirmation_message: form.confirmation_message.clone(),
        created,
    })
}

/// Broadcast a submission: the task on the usual topics (so the project's
/// open views show it) and [`FORM_SUBMITTED`].
pub async fn emit_submitted(db: &Db, bus: &EventBus, s: &Submitted) {
    taskgen::emit_created(db, bus, &s.event.workspace_id, "", &s.created).await;
    bus.emit(
        FORM_SUBMITTED,
        &s.event.workspace_id,
        "",
        &s.event.form_id,
        &s.event,
    );
}

/// The form as JSON for exports and MCP.
pub fn form_json(f: &Form) -> Value {
    json!({
        "id": f.id,
        "projectId": f.project_id,
        "title": f.title,
        "description": f.description,
        "enabled": f.is_enabled,
        "membersOnly": f.members_only,
        "fields": f.fields,
        "link": format!("/forms/{}", f.id),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field(id: &str, kind: &str, map_to: &str) -> FormField {
        FormField {
            id: id.into(),
            kind: kind.into(),
            label: id.into(),
            map_to: map_to.into(),
            options: vec!["A".into(), "B".into()],
            ..Default::default()
        }
    }

    #[test]
    fn field_rules() {
        assert!(normalize_fields(default_fields()).is_ok());
        assert!(normalize_fields(vec![field("a", "date", "name")]).is_err());
        assert!(normalize_fields(vec![field("a", "bogus", "")]).is_err());
        assert!(
            normalize_fields(vec![
                field("a", "short_text", "name"),
                field("b", "long_text", "name")
            ])
            .is_err()
        );
        assert!(
            normalize_fields(vec![
                field("a", "multi_choice", "tags"),
                field("b", "short_text", "tags")
            ])
            .is_ok()
        );
        assert!(normalize_fields(vec![field("a", "short_text", "custom:0CF1")]).is_ok());
        assert!(normalize_fields(vec![field("a", "file", "custom:0CF1")]).is_err());
        let mut no_opts = field("c", "single_choice", "");
        no_opts.options.clear();
        assert!(normalize_fields(vec![no_opts]).is_err());
        let f = normalize_fields(vec![FormField {
            label: "No id".into(),
            ..field("", "short_text", "")
        }])
        .unwrap();
        assert!(!f[0].id.is_empty());
        // Options of non-choice fields are dropped.
        assert!(f[0].options.is_empty());
    }

    #[test]
    fn answers() {
        let fields = normalize_fields(vec![
            FormField {
                required: true,
                ..field("t", "short_text", "name")
            },
            field("n", "number", ""),
            field("d", "date", ""),
            field("e", "email", ""),
            field("m", "multi_choice", ""),
            field("f", "file", ""),
        ])
        .unwrap();
        let v = |pairs: &[(&str, &str)]| -> Vec<(String, String)> {
            pairs
                .iter()
                .map(|(a, b)| (a.to_string(), b.to_string()))
                .collect()
        };
        assert!(
            collect_answers(&fields, &v(&[("n", "1")]), &[]).is_err(),
            "required"
        );
        let ok = collect_answers(
            &fields,
            &v(&[
                ("t", "Hi"),
                ("n", "2.5"),
                ("d", "2026-12-01"),
                ("e", "a@b.co"),
                ("m", "A"),
                ("m", "B"),
            ]),
            &[],
        )
        .unwrap();
        assert_eq!(ok["m"], vec!["A", "B"]);
        assert!(collect_answers(&fields, &v(&[("t", "x"), ("n", "abc")]), &[]).is_err());
        assert!(collect_answers(&fields, &v(&[("t", "x"), ("d", "12/01/2026")]), &[]).is_err());
        assert!(collect_answers(&fields, &v(&[("t", "x"), ("e", "nope")]), &[]).is_err());
        assert!(collect_answers(&fields, &v(&[("t", "x"), ("m", "C")]), &[]).is_err());
        assert!(collect_answers(&fields, &v(&[("t", "x"), ("t", "y")]), &[]).is_err());
        let file = |id: &str| UploadedFile {
            field_id: id.into(),
            name: "a.txt".into(),
            bytes: b"hi".to_vec(),
        };
        assert!(collect_answers(&fields, &v(&[("t", "x")]), &[file("f")]).is_ok());
        assert!(collect_answers(&fields, &v(&[("t", "x")]), &[file("t")]).is_err());
    }

    #[test]
    fn emails() {
        assert!(valid_email("ann@example.com"));
        assert!(!valid_email("ann@example"));
        assert!(!valid_email("@example.com"));
        assert!(!valid_email("a b@example.com"));
    }
}
