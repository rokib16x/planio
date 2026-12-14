//! Intake forms: management (project Members), the public view and a
//! GraphQL submission path without files (the public page posts multipart
//! to `POST /api/forms/{id}/submit`, which also takes files).

use std::sync::OnceLock;

use async_graphql::{Context, ID, InputObject, Object, Subscription};
use futures::{Stream, StreamExt};
use planio_core::repo::{
    integrations::{
        events::{FORM_SUBMITTED, FormSubmitted},
        forms::{self, CaptchaConfig, FormInput, SubmitInput, SubmitOutcome},
    },
    media,
};

use super::types::{
    IntakeForm, IntakeFormField, IntakeFormSubmission, IntakeFormSubmitResult, PublicIntakeForm,
};
use crate::{
    Viewer,
    context::{CtxExt, GqlResult},
    subscription::{Scope, subscribe},
};

/// Captcha settings from the environment (read once).
pub fn captcha() -> &'static CaptchaConfig {
    static C: OnceLock<CaptchaConfig> = OnceLock::new();
    C.get_or_init(CaptchaConfig::from_env)
}

#[derive(InputObject)]
pub struct CreateIntakeFormInput {
    pub project_id: ID,
    pub title: String,
    pub description: Option<String>,
    /// Default: title (→ task name), details (→ description), email.
    pub fields: Option<Vec<IntakeFormField>>,
    pub is_enabled: Option<bool>,
    pub members_only: Option<bool>,
    pub section_id: Option<ID>,
    pub assignee_id: Option<ID>,
    pub tag_ids: Option<Vec<ID>>,
    pub confirmation_message: Option<String>,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct UpdateIntakeFormInput {
    pub id: ID,
    pub title: Option<String>,
    pub description: Option<String>,
    pub fields: Option<Vec<IntakeFormField>>,
    pub is_enabled: Option<bool>,
    pub members_only: Option<bool>,
    /// Empty string clears.
    pub section_id: Option<ID>,
    /// Empty string clears.
    pub assignee_id: Option<ID>,
    pub tag_ids: Option<Vec<ID>>,
    pub confirmation_message: Option<String>,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct IntakeFormValueInput {
    pub field_id: String,
    pub value: String,
}

#[derive(InputObject)]
pub struct SubmitIntakeFormInput {
    pub form_id: ID,
    /// Multi-choice fields repeat their `fieldId`.
    pub values: Vec<IntakeFormValueInput>,
    /// The honeypot (leave empty).
    #[graphql(default)]
    pub website: String,
    #[graphql(default)]
    pub captcha_token: String,
}

fn ids(v: Option<Vec<ID>>) -> Option<Vec<String>> {
    v.map(|v| v.into_iter().map(|i| i.0).collect())
}

async fn with_count(ctx: &Context<'_>, f: forms::Form) -> async_graphql::Result<IntakeForm> {
    let counts = forms::submission_counts(ctx.db(), &f.project_id)
        .await
        .gql()?;
    let n = counts.get(&f.id).copied().unwrap_or(0);
    Ok(IntakeForm::new(f, n))
}

#[derive(Default)]
pub struct FormsQuery;

#[Object]
impl FormsQuery {
    /// The project's intake forms (members who may see the project).
    async fn intake_forms(
        &self,
        ctx: &Context<'_>,
        project_id: ID,
    ) -> async_graphql::Result<Vec<IntakeForm>> {
        let viewer = ctx.viewer_id()?;
        let rows = forms::list(ctx.db(), &viewer, &project_id).await.gql()?;
        let counts = forms::submission_counts(ctx.db(), &project_id)
            .await
            .gql()?;
        Ok(rows
            .into_iter()
            .map(|f| {
                let n = counts.get(&f.id).copied().unwrap_or(0);
                IntakeForm::new(f, n)
            })
            .collect())
    }

    async fn intake_form(&self, ctx: &Context<'_>, id: ID) -> async_graphql::Result<IntakeForm> {
        let viewer = ctx.viewer_id()?;
        let f = forms::get(ctx.db(), &viewer, &id).await.gql()?;
        with_count(ctx, f).await
    }

    /// A form as its public link shows it (no sign-in needed).
    async fn public_intake_form(
        &self,
        ctx: &Context<'_>,
        id: ID,
    ) -> async_graphql::Result<PublicIntakeForm> {
        Ok(forms::public_form(ctx.db(), &id, captcha())
            .await
            .gql()?
            .into())
    }

    async fn intake_form_submissions(
        &self,
        ctx: &Context<'_>,
        form_id: ID,
        limit: Option<i32>,
    ) -> async_graphql::Result<Vec<IntakeFormSubmission>> {
        let viewer = ctx.viewer_id()?;
        let rows = forms::submissions(ctx.db(), &viewer, &form_id, i64::from(limit.unwrap_or(100)))
            .await
            .gql()?;
        Ok(rows.into_iter().map(Into::into).collect())
    }
}

#[derive(Default)]
pub struct FormsMutation;

#[Object]
impl FormsMutation {
    async fn create_intake_form(
        &self,
        ctx: &Context<'_>,
        input: CreateIntakeFormInput,
    ) -> async_graphql::Result<IntakeForm> {
        let viewer = ctx.viewer_id()?;
        let f = forms::create(
            ctx.db(),
            &viewer,
            &input.project_id,
            FormInput {
                title: Some(input.title),
                description: input.description,
                fields: input
                    .fields
                    .map(|f| f.into_iter().map(Into::into).collect()),
                is_enabled: input.is_enabled,
                members_only: input.members_only,
                section_id: input.section_id.map(|i| i.0),
                assignee_id: input.assignee_id.map(|i| i.0),
                tag_ids: ids(input.tag_ids),
                confirmation_message: input.confirmation_message,
            },
        )
        .await
        .gql()?;
        let _ = input.request_id;
        with_count(ctx, f).await
    }

    async fn update_intake_form(
        &self,
        ctx: &Context<'_>,
        input: UpdateIntakeFormInput,
    ) -> async_graphql::Result<IntakeForm> {
        let viewer = ctx.viewer_id()?;
        let f = forms::update(
            ctx.db(),
            &viewer,
            &input.id,
            FormInput {
                title: input.title,
                description: input.description,
                fields: input
                    .fields
                    .map(|f| f.into_iter().map(Into::into).collect()),
                is_enabled: input.is_enabled,
                members_only: input.members_only,
                section_id: input.section_id.map(|i| i.0),
                assignee_id: input.assignee_id.map(|i| i.0),
                tag_ids: ids(input.tag_ids),
                confirmation_message: input.confirmation_message,
            },
        )
        .await
        .gql()?;
        let _ = input.request_id;
        with_count(ctx, f).await
    }

    /// Delete a form and its submission log (created tasks stay).
    async fn delete_intake_form(&self, ctx: &Context<'_>, id: ID) -> async_graphql::Result<ID> {
        let viewer = ctx.viewer_id()?;
        let f = forms::delete(ctx.db(), &viewer, &id).await.gql()?;
        Ok(ID(f.id))
    }

    /// Submit a form without files (signed in or not). Rate limits apply per
    /// teammate, or to all anonymous GraphQL submissions together; the public
    /// page uses `POST /api/forms/{id}/submit` (per client address, files).
    async fn submit_intake_form(
        &self,
        ctx: &Context<'_>,
        input: SubmitIntakeFormInput,
    ) -> async_graphql::Result<IntakeFormSubmitResult> {
        let viewer = ctx.data_opt::<Viewer>().and_then(|v| v.teammate_id.clone());
        let client = match &viewer {
            Some(v) => format!("teammate:{v}"),
            None => "graphql-anonymous".to_owned(),
        };
        let out = forms::submit(
            ctx.db(),
            &media::global(),
            captcha(),
            &input.form_id,
            SubmitInput {
                values: input
                    .values
                    .into_iter()
                    .map(|v| (v.field_id, v.value))
                    .collect(),
                files: vec![],
                honeypot: input.website,
                captcha_token: input.captcha_token,
                client_ip: client,
                viewer,
            },
        )
        .await
        .gql()?;
        Ok(match out {
            SubmitOutcome::Created(s) => {
                forms::emit_submitted(ctx.db(), ctx.bus(), &s).await;
                IntakeFormSubmitResult {
                    ok: true,
                    confirmation_message: s.confirmation_message.clone(),
                    task_id: Some(ID(s.event.task_id.clone())),
                }
            }
            SubmitOutcome::Dropped => IntakeFormSubmitResult {
                ok: true,
                confirmation_message: String::new(),
                task_id: None,
            },
        })
    }
}

/// `intakeFormSubmitted` as GraphQL (for the forms page's live list).
#[derive(async_graphql::SimpleObject, Clone)]
pub struct IntakeFormSubmittedEvent {
    pub form_id: ID,
    pub project_id: ID,
    pub submission_id: ID,
    pub task_id: ID,
}

#[derive(Default)]
pub struct FormsSubscription;

#[Subscription]
impl FormsSubscription {
    /// New submissions of a form (members who may see its project).
    async fn intake_form_submitted(
        &self,
        ctx: &Context<'_>,
        form_id: ID,
    ) -> async_graphql::Result<impl Stream<Item = IntakeFormSubmittedEvent> + use<>> {
        let viewer = ctx.viewer_id()?;
        forms::get(ctx.db(), &viewer, &form_id).await.gql()?;
        Ok(subscribe::<FormSubmitted>(
            ctx.bus(),
            FORM_SUBMITTED,
            Scope::Key(&form_id),
            // Server-side events carry an empty request id; never skip them.
            planio_core::id::new_id("sub-"),
        )
        .map(|e| IntakeFormSubmittedEvent {
            form_id: ID(e.form_id),
            project_id: ID(e.project_id),
            submission_id: ID(e.submission_id),
            task_id: ID(e.task_id),
        }))
    }
}
