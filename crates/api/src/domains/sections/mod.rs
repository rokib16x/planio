//! Sections and list settings: My Tasks / project sections (including the
//! delete/undelete flows), task sections, task columns, list statuses and the
//! My Tasks tab status. Business logic lives in `planio_core::repo::sections`.

use async_graphql::{Context, MergedObject, MergedSubscription};

use crate::context::{CtxExt, GqlResult};

pub mod project_task_section;
pub mod settings;
pub mod teammate_task_section;

#[derive(MergedObject, Default)]
pub struct SectionsQuery(project_task_section::ProjectTaskSectionQuery);

#[derive(MergedObject, Default)]
pub struct SectionsMutation(
    teammate_task_section::TeammateTaskSectionMutation,
    project_task_section::ProjectTaskSectionMutation,
    settings::SettingsMutation,
);

#[derive(MergedSubscription, Default)]
pub struct SectionsSubscription(
    teammate_task_section::TeammateTaskSectionSubscription,
    project_task_section::ProjectTaskSectionSubscription,
    settings::SettingsSubscription,
);

/// `Option<ID>` as `Option<&str>`.
pub(crate) fn opt(id: &Option<async_graphql::ID>) -> Option<&str> {
    id.as_ref().map(|i| i.as_str())
}

/// The signed-in teammate, who must belong to every given workspace.
pub(crate) async fn member_of(
    ctx: &Context<'_>,
    workspaces: &[&str],
) -> async_graphql::Result<String> {
    let viewer = ctx.viewer_id()?;
    for ws in workspaces {
        planio_core::repo::util::ensure_member(ctx.db(), &viewer, ws)
            .await
            .gql()?;
    }
    Ok(viewer)
}
