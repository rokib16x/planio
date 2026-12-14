//! Integrations & productivity group (business logic in
//! `planio_core::repo::integrations`):
//!
//! - [`palette`]: command palette search and recent items;
//! - [`forms`]: intake forms (management, public view, submissions);
//! - [`webhooks`]: outgoing webhooks and their delivery log (admins);
//! - [`importers`]: Trello / Jira / Asana / Monday imports as background jobs;
//! - [`docs`]: project and workspace docs with version history.

use async_graphql::{MergedObject, MergedSubscription};

pub mod docs;
pub mod forms;
pub mod importers;
pub mod palette;
pub mod types;
pub mod webhooks;

#[derive(MergedObject, Default)]
pub struct IntegrationsQuery(
    palette::PaletteQuery,
    forms::FormsQuery,
    webhooks::WebhooksQuery,
    importers::ImportersQuery,
    docs::DocsQuery,
);

#[derive(MergedObject, Default)]
pub struct IntegrationsMutation(
    palette::PaletteMutation,
    forms::FormsMutation,
    webhooks::WebhooksMutation,
    importers::ImportersMutation,
    docs::DocsMutation,
);

#[derive(MergedSubscription, Default)]
pub struct IntegrationsSubscription(
    forms::FormsSubscription,
    importers::ImportersSubscription,
    docs::DocsSubscription,
);
