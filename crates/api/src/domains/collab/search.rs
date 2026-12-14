//! Advanced task search, saved searches and the workspace calendar
//! (`planio_core::repo::collab::search`).

use async_graphql::{Context, ID, InputObject, Object, Subscription};
use futures::{Stream, StreamExt};
use planio_core::repo::collab::{roles::Role, search as repo};

use super::{
    events::{SAVED_SEARCH_CHANGED, SavedSearchBus, saved_search_key},
    types::{SavedSearch, SavedSearchEvent},
};
use crate::{
    context::{CtxExt, GqlResult},
    generated::objects::Task,
    scalars::{Map, Time},
    subscription::{Scope, subscribe},
};

/// Task search filters; every field is optional and lists match any value.
/// Saved searches store this object as JSON.
#[derive(InputObject, Default)]
pub struct TaskSearchInput {
    /// Matches the task name or description (case-insensitive).
    pub text: Option<String>,
    #[graphql(default)]
    pub assignee_ids: Vec<ID>,
    /// Only unassigned tasks.
    #[graphql(default)]
    pub unassigned: bool,
    #[graphql(default)]
    pub project_ids: Vec<ID>,
    /// Project sections.
    #[graphql(default)]
    pub section_ids: Vec<ID>,
    #[graphql(default)]
    pub tag_ids: Vec<ID>,
    pub due_from: Option<Time>,
    pub due_to: Option<Time>,
    /// `true`: completed only, `false`: incomplete only, null: both.
    pub completed: Option<bool>,
    #[graphql(default)]
    pub created_by_ids: Vec<ID>,
    /// `LOW`, `MEDIUM`, `HIGH`.
    #[graphql(default)]
    pub priorities: Vec<String>,
    /// `DUE_DATE` (default), `CREATED_AT`, `UPDATED_AT`, `NAME`.
    pub sort: Option<String>,
    /// Custom field filters (all must match).
    #[graphql(default)]
    pub field_filters: Vec<crate::domains::fields::types::CustomFieldFilterInput>,
}

fn ids(v: Vec<ID>) -> Vec<String> {
    v.into_iter().map(|i| i.0).collect()
}

impl From<TaskSearchInput> for repo::TaskSearch {
    fn from(i: TaskSearchInput) -> Self {
        Self {
            text: i.text,
            assignee_ids: ids(i.assignee_ids),
            unassigned: i.unassigned,
            project_ids: ids(i.project_ids),
            section_ids: ids(i.section_ids),
            tag_ids: ids(i.tag_ids),
            due_from: i.due_from.map(|t| t.0),
            due_to: i.due_to.map(|t| t.0),
            completed: i.completed,
            created_by_ids: ids(i.created_by_ids),
            priorities: i.priorities,
            sort: i.sort,
            field_filters: i.field_filters.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(InputObject)]
pub struct CreateSavedSearchInput {
    pub workspace_id: ID,
    pub name: String,
    /// `TaskSearchInput` as JSON.
    pub filters: Map,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct UpdateSavedSearchInput {
    pub id: ID,
    pub name: Option<String>,
    pub filters: Option<Map>,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct DeleteSavedSearchInput {
    pub id: ID,
    pub request_id: String,
}

fn emit(ctx: &Context<'_>, request_id: &str, s: &repo::SavedSearch, deleted: bool) {
    ctx.bus().emit(
        SAVED_SEARCH_CHANGED,
        &s.workspace_id,
        request_id,
        &saved_search_key(&s.workspace_id, &s.teammate_id),
        &SavedSearchBus {
            id: s.id.clone(),
            deleted,
            saved_search: (!deleted).then(|| s.clone()),
        },
    );
}

#[derive(Default)]
pub struct SearchQuery;

#[Object]
impl SearchQuery {
    /// Tasks of the workspace matching the filters that the viewer can see
    /// (at most 200; `limit` defaults to 100).
    async fn search_tasks(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
        #[graphql(default)] filter: TaskSearchInput,
        limit: Option<i64>,
    ) -> async_graphql::Result<Vec<Task>> {
        let viewer = ctx.viewer_id()?;
        let rows = repo::search_tasks(
            ctx.db(),
            &viewer,
            &workspace_id,
            &filter.into(),
            limit.unwrap_or(100),
        )
        .await
        .gql()?;
        Ok(rows.into_iter().map(Task).collect())
    }

    /// Tasks due in `[from, to]` the viewer can see in the workspace (Calendar tab).
    async fn workspace_calendar_tasks(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
        from: Time,
        to: Time,
    ) -> async_graphql::Result<Vec<Task>> {
        let viewer = ctx.viewer_id()?;
        let rows = repo::calendar_tasks(ctx.db(), &viewer, &workspace_id, from.0, to.0)
            .await
            .gql()?;
        Ok(rows.into_iter().map(Task).collect())
    }

    /// The viewer's saved searches in the workspace.
    async fn saved_searches(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
    ) -> async_graphql::Result<Vec<SavedSearch>> {
        let viewer = ctx.viewer_id()?;
        let rows = repo::saved_searches(ctx.db(), &viewer, &workspace_id)
            .await
            .gql()?;
        Ok(rows.into_iter().map(Into::into).collect())
    }
}

#[derive(Default)]
pub struct SearchMutation;

#[Object]
impl SearchMutation {
    async fn create_saved_search(
        &self,
        ctx: &Context<'_>,
        input: CreateSavedSearchInput,
    ) -> async_graphql::Result<SavedSearch> {
        let viewer = ctx.viewer_id()?;
        let s = repo::create_saved_search(
            ctx.db(),
            &viewer,
            &input.workspace_id,
            &input.name,
            &input.filters.0,
        )
        .await
        .gql()?;
        emit(ctx, &input.request_id, &s, false);
        Ok(s.into())
    }

    /// Only your own.
    async fn update_saved_search(
        &self,
        ctx: &Context<'_>,
        input: UpdateSavedSearchInput,
    ) -> async_graphql::Result<SavedSearch> {
        let viewer = ctx.viewer_id()?;
        let s = repo::update_saved_search(
            ctx.db(),
            &viewer,
            &input.id,
            input.name.as_deref(),
            input.filters.as_ref().map(|f| &f.0),
        )
        .await
        .gql()?;
        emit(ctx, &input.request_id, &s, false);
        Ok(s.into())
    }

    async fn delete_saved_search(
        &self,
        ctx: &Context<'_>,
        input: DeleteSavedSearchInput,
    ) -> async_graphql::Result<ID> {
        let viewer = ctx.viewer_id()?;
        let s = repo::delete_saved_search(ctx.db(), &viewer, &input.id)
            .await
            .gql()?;
        emit(ctx, &input.request_id, &s, true);
        Ok(input.id)
    }
}

#[derive(Default)]
pub struct SearchSubscription;

#[Subscription]
impl SearchSubscription {
    /// The viewer's saved searches in the workspace changed (other tabs).
    async fn saved_search_changed(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = SavedSearchEvent> + use<>> {
        let viewer = ctx.viewer_id()?;
        planio_core::repo::collab::require_role(ctx.db(), &viewer, &workspace_id, Role::Guest)
            .await
            .gql()?;
        let key = saved_search_key(&workspace_id, &viewer);
        Ok(subscribe::<SavedSearchBus>(
            ctx.bus(),
            SAVED_SEARCH_CHANGED,
            Scope::Key(&key),
            request_id,
        )
        .map(Into::into))
    }
}
