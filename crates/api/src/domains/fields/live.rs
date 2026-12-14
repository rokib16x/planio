//! Subscriptions of the fields domain. Payloads are filtered (or re-read)
//! for each subscriber, so a batch that touches hidden tasks still reaches
//! everyone with the part they may see.

use async_graphql::{Context, ID, Subscription};
use futures::{Stream, StreamExt};
use planio_core::{events::Event, repo::util::ensure_member};
use tokio::sync::broadcast::error::RecvError;

use super::{
    CUSTOM_FIELDS_CHANGED, SAVED_VIEWS_CHANGED, TASK_FIELD_VALUES_CHANGED, TASKS_BULK_CHANGED,
    bulk::{BulkEvent, BulkTasksChange, resolve},
    types::{CustomFieldsChange, SavedViewsChange},
    values::TaskFieldValuesChange,
    views::ViewEvent,
};
use crate::context::{CtxExt, GqlResult};

/// Events of `topic` in `workspace_id` from other requests.
fn events(
    ctx: &Context<'_>,
    topic: &'static str,
    workspace_id: String,
    request_id: String,
) -> impl Stream<Item = Event> + Send + 'static + use<> {
    let rx = ctx.bus().subscribe();
    futures::stream::unfold(rx, |mut rx| async move {
        loop {
            match rx.recv().await {
                Ok(ev) => return Some((ev, rx)),
                Err(RecvError::Lagged(_)) => continue,
                Err(RecvError::Closed) => return None,
            }
        }
    })
    .filter(move |ev| {
        let ok =
            ev.topic == topic && ev.request_id != request_id && ev.workspace_id == workspace_id;
        async move { ok }
    })
}

#[derive(Default)]
pub struct FieldsLiveSubscription;

#[Subscription]
impl FieldsLiveSubscription {
    /// Field definitions, options, a project's field list or its column
    /// settings changed: re-read them. Changes of a hidden project's fields
    /// are dropped (visibility filter on `projectId`).
    async fn custom_fields_changed(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = CustomFieldsChange> + use<>> {
        let viewer = ctx.viewer_id()?;
        ensure_member(ctx.db(), &viewer, &workspace_id)
            .await
            .gql()?;
        Ok(
            events(ctx, CUSTOM_FIELDS_CHANGED, workspace_id.0, request_id)
                .filter_map(|ev| async move { serde_json::from_value(ev.payload).ok() }),
        )
    }

    /// Values set or cleared by others (one event per change or batch), only
    /// for tasks and fields the subscriber may see.
    async fn task_field_values_changed(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = TaskFieldValuesChange> + use<>> {
        let viewer = ctx.viewer_id()?;
        let db = ctx.db().clone();
        ensure_member(&db, &viewer, &workspace_id).await.gql()?;
        Ok(
            events(ctx, TASK_FIELD_VALUES_CHANGED, workspace_id.0, request_id).filter_map(
                move |ev| {
                    let db = db.clone();
                    let viewer = viewer.clone();
                    async move {
                        let c: TaskFieldValuesChange = serde_json::from_value(ev.payload).ok()?;
                        let mut tasks: Vec<String> = c
                            .values
                            .iter()
                            .map(|v| v.task_id.0.clone())
                            .chain(c.cleared.iter().map(|r| r.task_id.0.clone()))
                            .collect();
                        let mut fields: Vec<String> = c
                            .values
                            .iter()
                            .map(|v| v.field_id.0.clone())
                            .chain(c.cleared.iter().map(|r| r.field_id.0.clone()))
                            .collect();
                        tasks.sort();
                        tasks.dedup();
                        fields.sort();
                        fields.dedup();
                        let visible_tasks: Vec<String> = sqlx::query_scalar(
                            "SELECT id FROM tasks WHERE id = ANY($1) AND planio_task_visible(id, $2)",
                        )
                        .bind(&tasks)
                        .bind(&viewer)
                        .fetch_all(&db)
                        .await
                        .ok()?;
                        let visible_fields: Vec<String> = sqlx::query_scalar(
                            r#"SELECT id FROM custom_fields WHERE id = ANY($1)
                                 AND (project_id IS NULL OR planio_project_visible(project_id, $2))"#,
                        )
                        .bind(&fields)
                        .bind(&viewer)
                        .fetch_all(&db)
                        .await
                        .ok()?;
                        let ok = |t: &ID, f: &ID| {
                            visible_tasks.contains(&t.0) && visible_fields.contains(&f.0)
                        };
                        let out = TaskFieldValuesChange {
                            values: c
                                .values
                                .into_iter()
                                .filter(|v| ok(&v.task_id, &v.field_id))
                                .collect(),
                            cleared: c
                                .cleared
                                .into_iter()
                                .filter(|r| ok(&r.task_id, &r.field_id))
                                .collect(),
                        };
                        (!out.values.is_empty() || !out.cleared.is_empty()).then_some(out)
                    }
                },
            ),
        )
    }

    /// Saved views changed: re-read the views of `projectId` (or My Tasks).
    /// Personal views only notify their owner.
    async fn saved_views_changed(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = SavedViewsChange> + use<>> {
        let viewer = ctx.viewer_id()?;
        ensure_member(ctx.db(), &viewer, &workspace_id)
            .await
            .gql()?;
        Ok(
            events(ctx, SAVED_VIEWS_CHANGED, workspace_id.0, request_id).filter_map(move |ev| {
                let viewer = viewer.clone();
                async move {
                    let e: ViewEvent = serde_json::from_value(ev.payload).ok()?;
                    (e.owner_id == viewer || (e.shared && e.change.project_id.is_some()))
                        .then_some(e.change)
                }
            }),
        )
    }

    /// One event per bulk action by others, re-read for the subscriber
    /// (tasks, My Tasks and project rows, values they may see).
    async fn tasks_bulk_changed(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = BulkTasksChange> + use<>> {
        let viewer = ctx.viewer_id()?;
        let db = ctx.db().clone();
        ensure_member(&db, &viewer, &workspace_id).await.gql()?;
        Ok(
            events(ctx, TASKS_BULK_CHANGED, workspace_id.0, request_id).filter_map(move |ev| {
                let db = db.clone();
                let viewer = viewer.clone();
                async move {
                    let e: BulkEvent = serde_json::from_value(ev.payload).ok()?;
                    let out = resolve(&db, &viewer, &e.result).await.ok()?;
                    (!out.task_ids.is_empty()
                        || !out.removed_project_task_ids.is_empty()
                        || !out.removed_teammate_task_ids.is_empty())
                    .then_some(out)
                }
            }),
        )
    }
}
