//! Hand-written GraphQL operations. Each group lives in its own folder and is
//! owned by one area of the app; `tag` is the reference implementation.

use async_graphql::{MergedObject, MergedSubscription};

pub mod access;
pub mod automation;
pub mod collab;
pub mod fields;
pub mod integrations;
pub mod media;
pub mod notify;
pub mod ops;
pub mod ordering;
pub mod planning;
pub mod preferences;
pub mod sections;
pub mod security;
pub mod social;
pub mod tag;
pub mod tasks;
pub mod workspace;

#[derive(MergedObject, Default)]
pub struct DomainQuery(
    tag::TagQuery,
    tasks::TasksQuery,
    sections::SectionsQuery,
    social::SocialQuery,
    workspace::WorkspaceQuery,
    ExtraQuery,
);

#[derive(MergedObject, Default)]
pub struct ExtraQuery(
    access::AccessQuery,
    preferences::PreferencesQuery,
    media::MediaQuery,
    planning::PlanningQuery,
    collab::CollabQuery,
    Extra2Query,
);

#[derive(MergedObject, Default)]
pub struct Extra2Query(
    notify::NotifyQuery,
    ops::OpsQuery,
    fields::FieldsQuery,
    automation::AutomationQuery,
    integrations::IntegrationsQuery,
    security::SecurityQuery,
);

#[derive(MergedObject, Default)]
pub struct DomainMutation(
    tag::TagMutation,
    tasks::TasksMutation,
    sections::SectionsMutation,
    social::SocialMutation,
    workspace::WorkspaceMutation,
    ordering::OrderingMutation,
    ExtraMutation,
);

#[derive(MergedObject, Default)]
pub struct ExtraMutation(
    access::AccessMutation,
    preferences::PreferencesMutation,
    media::MediaMutation,
    planning::PlanningMutation,
    collab::CollabMutation,
    Extra2Mutation,
);

#[derive(MergedObject, Default)]
pub struct Extra2Mutation(
    notify::NotifyMutation,
    ops::OpsMutation,
    fields::FieldsMutation,
    automation::AutomationMutation,
    integrations::IntegrationsMutation,
    security::SecurityMutation,
);

#[derive(MergedSubscription, Default)]
pub struct DomainSubscription(
    tag::TagSubscription,
    tasks::TasksSubscription,
    sections::SectionsSubscription,
    social::SocialSubscription,
    workspace::WorkspaceSubscription,
    ExtraSubscription,
);

#[derive(MergedSubscription, Default)]
pub struct ExtraSubscription(
    access::AccessSubscription,
    preferences::PreferencesSubscription,
    media::MediaSubscription,
    planning::PlanningSubscription,
    collab::CollabSubscription,
    Extra2Subscription,
);

#[derive(MergedSubscription, Default)]
pub struct Extra2Subscription(
    notify::NotifySubscription,
    ops::OpsSubscription,
    fields::FieldsSubscription,
    automation::AutomationSubscription,
    integrations::IntegrationsSubscription,
    security::SecuritySubscription,
);
