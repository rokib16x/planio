//! Workspace domain group: workspaces, workspace members, teammates,
//! projects, project members, favorites, lookup tables and the Inbox
//! (activities). Business logic lives in `planio_core::repo::workspace`.

use async_graphql::{MergedObject, MergedSubscription};

pub mod activities;
pub mod favorites;
pub mod features;
pub mod lookups;
pub mod projects;
pub mod workspaces;

#[derive(MergedObject, Default)]
pub struct WorkspaceQuery(
    favorites::FavoritesQuery,
    activities::ActivitiesQuery,
    features::FeaturesQuery,
);

#[derive(MergedObject, Default)]
pub struct WorkspaceMutation(
    workspaces::WorkspacesMutation,
    projects::ProjectsMutation,
    favorites::FavoritesMutation,
    lookups::LookupsMutation,
    activities::ActivitiesMutation,
    features::FeaturesMutation,
);

#[derive(MergedSubscription, Default)]
pub struct WorkspaceSubscription(
    workspaces::WorkspacesSubscription,
    projects::ProjectsSubscription,
    favorites::FavoritesSubscription,
    lookups::LookupsSubscription,
);
