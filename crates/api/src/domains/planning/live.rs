//! Planning subscriptions.

use async_graphql::{Context, ID, Subscription};
use futures::{Stream, StreamExt};
use planio_core::{db::Db, events::Event, repo::planning as repo};
use serde_json::Value;
use tokio::sync::broadcast::error::RecvError;

use super::types::{ProjectAccessChange, ProjectChange};
use crate::{
    context::{CtxExt, GqlResult},
    subscription::{Scope, subscribe},
};

/// Every string in a payload (a few levels deep), where ids live.
fn strings(v: &Value, depth: usize, out: &mut Vec<String>) {
    if out.len() > 500 {
        return;
    }
    match v {
        Value::String(s) => out.push(s.clone()),
        Value::Array(a) if depth > 0 => a.iter().for_each(|x| strings(x, depth - 1, out)),
        Value::Object(o) if depth > 0 => o.values().for_each(|x| strings(x, depth - 1, out)),
        _ => {}
    }
}

/// Whether an event is about the project: it names the project, or one of
/// the project's tasks.
async fn related(db: &Db, project_id: &str, ev: &Event) -> bool {
    if ev.scope == project_id {
        return true;
    }
    let mut ids = Vec::new();
    strings(&ev.payload, 4, &mut ids);
    if ids.iter().any(|s| s == project_id) {
        return true;
    }
    let tasks: Vec<String> = ids
        .into_iter()
        .filter(|s| s.starts_with(<planio_core::models::Task as planio_core::id::Prefixed>::PREFIX))
        .collect();
    if tasks.is_empty() {
        return false;
    }
    sqlx::query_scalar(
        r#"SELECT EXISTS (SELECT 1 FROM project_tasks WHERE project_id = $1 AND task_id = ANY($2))
              OR EXISTS (SELECT 1 FROM tasks c JOIN project_tasks pt ON pt.task_id = c.task_parent_id
                         WHERE pt.project_id = $1 AND c.id = ANY($2))"#,
    )
    .bind(project_id)
    .bind(&tasks)
    .fetch_one(db)
    .await
    .unwrap_or(false)
}

#[derive(Default)]
pub struct PlanningLiveSubscription;

#[Subscription]
impl PlanningLiveSubscription {
    /// Something in the project changed (its tasks, sections, members, status
    /// updates, key resources, dependencies…), by anyone but `requestId`.
    /// Views computed on the server (Timeline, Dashboard, Overview) re-read
    /// on it.
    async fn project_changed(
        &self,
        ctx: &Context<'_>,
        project_id: ID,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = ProjectChange> + use<>> {
        let viewer = ctx.viewer_id()?;
        let db = ctx.db().clone();
        let ws = repo::project_access(&db, &viewer, &project_id)
            .await
            .gql()?;
        let rx = ctx.bus().subscribe();
        let project_id = project_id.0;
        Ok(futures::stream::unfold(rx, |mut rx| async move {
            loop {
                match rx.recv().await {
                    Ok(ev) => return Some((ev, rx)),
                    Err(RecvError::Lagged(_)) => continue,
                    Err(RecvError::Closed) => return None,
                }
            }
        })
        .filter_map(move |ev| {
            let db = db.clone();
            let project_id = project_id.clone();
            let mine = ev.request_id == request_id || ev.workspace_id != ws;
            async move {
                if mine || ev.topic == "projectAccessChanged" {
                    return None;
                }
                let related = related(&db, &project_id, &ev).await;
                related.then_some(ProjectChange {
                    project_id: ID(project_id),
                    topic: ev.topic,
                })
            }
        }))
    }

    /// A project of the workspace was trashed, restored, archived,
    /// unarchived, made private or public, or lost a member: re-read it
    /// (`project(where: {id})` returns nothing when it is hidden now).
    async fn project_access_changed(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = ProjectAccessChange> + use<>> {
        let viewer = ctx.viewer_id()?;
        planio_core::repo::util::ensure_member(ctx.db(), &viewer, &workspace_id)
            .await
            .gql()?;
        Ok(subscribe::<ProjectAccessChange>(
            ctx.bus(),
            "projectAccessChanged",
            Scope::Workspace(&workspace_id),
            request_id,
        ))
    }
}
