//! Outgoing webhooks (workspace Admins and Owners). Deliveries are made by
//! the server's background worker (`planio_core::repo::integrations::webhooks`).

use std::sync::OnceLock;

use async_graphql::{Context, ID, InputObject, Object};
use planio_core::repo::integrations::webhooks::{self, WebhookConfig, WebhookInput};

use super::types::{Webhook, WebhookDelivery, WebhookEventType, WebhookWithSecret};
use crate::context::{CtxExt, GqlResult};

/// Target rules from the environment (read once).
pub fn config() -> &'static WebhookConfig {
    static C: OnceLock<WebhookConfig> = OnceLock::new();
    C.get_or_init(WebhookConfig::from_env)
}

#[derive(InputObject)]
pub struct CreateWebhookInput {
    pub workspace_id: ID,
    /// `https://…` (public addresses only).
    pub url: String,
    pub description: Option<String>,
    /// Event types (see `webhookEventTypes`).
    pub events: Vec<String>,
    pub is_enabled: Option<bool>,
}

#[derive(InputObject)]
pub struct UpdateWebhookInput {
    pub id: ID,
    pub url: Option<String>,
    pub description: Option<String>,
    pub events: Option<Vec<String>>,
    /// Enabling resets the failure count.
    pub is_enabled: Option<bool>,
}

#[derive(Default)]
pub struct WebhooksQuery;

#[Object]
impl WebhooksQuery {
    /// The workspace's webhooks (Admins and Owners).
    async fn webhooks(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
    ) -> async_graphql::Result<Vec<Webhook>> {
        let viewer = ctx.viewer_id()?;
        Ok(webhooks::list(ctx.db(), &viewer, &workspace_id)
            .await
            .gql()?
            .into_iter()
            .map(Into::into)
            .collect())
    }

    async fn webhook(&self, ctx: &Context<'_>, id: ID) -> async_graphql::Result<Webhook> {
        let viewer = ctx.viewer_id()?;
        Ok(webhooks::get(ctx.db(), &viewer, &id).await.gql()?.into())
    }

    /// A webhook's delivery log, newest first.
    async fn webhook_deliveries(
        &self,
        ctx: &Context<'_>,
        webhook_id: ID,
        limit: Option<i32>,
    ) -> async_graphql::Result<Vec<WebhookDelivery>> {
        let viewer = ctx.viewer_id()?;
        Ok(webhooks::deliveries(
            ctx.db(),
            &viewer,
            &webhook_id,
            i64::from(limit.unwrap_or(50)),
        )
        .await
        .gql()?
        .into_iter()
        .map(Into::into)
        .collect())
    }

    /// The events a webhook can subscribe to.
    async fn webhook_event_types(&self) -> Vec<WebhookEventType> {
        webhooks::EVENT_TYPES
            .iter()
            .map(|(t, d)| WebhookEventType {
                kind: (*t).to_owned(),
                description: (*d).to_owned(),
            })
            .collect()
    }
}

#[derive(Default)]
pub struct WebhooksMutation;

#[Object]
impl WebhooksMutation {
    /// Create a webhook. The signing secret is returned only here and by
    /// `rotateWebhookSecret`.
    async fn create_webhook(
        &self,
        ctx: &Context<'_>,
        input: CreateWebhookInput,
    ) -> async_graphql::Result<WebhookWithSecret> {
        let viewer = ctx.viewer_id()?;
        Ok(webhooks::create(
            ctx.db(),
            &viewer,
            &input.workspace_id,
            WebhookInput {
                url: Some(input.url),
                description: input.description,
                events: Some(input.events),
                is_enabled: input.is_enabled,
            },
            config(),
        )
        .await
        .gql()?
        .into())
    }

    /// Update a webhook; the saving admin becomes its creator (whose
    /// visibility it follows).
    async fn update_webhook(
        &self,
        ctx: &Context<'_>,
        input: UpdateWebhookInput,
    ) -> async_graphql::Result<Webhook> {
        let viewer = ctx.viewer_id()?;
        Ok(webhooks::update(
            ctx.db(),
            &viewer,
            &input.id,
            WebhookInput {
                url: input.url,
                description: input.description,
                events: input.events,
                is_enabled: input.is_enabled,
            },
            config(),
        )
        .await
        .gql()?
        .into())
    }

    async fn delete_webhook(&self, ctx: &Context<'_>, id: ID) -> async_graphql::Result<ID> {
        let viewer = ctx.viewer_id()?;
        Ok(ID(webhooks::delete(ctx.db(), &viewer, &id).await.gql()?.id))
    }

    async fn rotate_webhook_secret(
        &self,
        ctx: &Context<'_>,
        id: ID,
    ) -> async_graphql::Result<WebhookWithSecret> {
        let viewer = ctx.viewer_id()?;
        Ok(webhooks::rotate_secret(ctx.db(), &viewer, &id)
            .await
            .gql()?
            .into())
    }

    /// Queue a `ping` event for the webhook.
    async fn send_test_webhook(
        &self,
        ctx: &Context<'_>,
        id: ID,
    ) -> async_graphql::Result<WebhookDelivery> {
        let viewer = ctx.viewer_id()?;
        Ok(webhooks::send_test(ctx.db(), &viewer, &id)
            .await
            .gql()?
            .into())
    }

    /// Queue a copy of a delivery (same event id and payload) to send now.
    async fn redeliver_webhook_delivery(
        &self,
        ctx: &Context<'_>,
        id: ID,
    ) -> async_graphql::Result<WebhookDelivery> {
        let viewer = ctx.viewer_id()?;
        Ok(webhooks::redeliver(ctx.db(), &viewer, &id)
            .await
            .gql()?
            .into())
    }
}
