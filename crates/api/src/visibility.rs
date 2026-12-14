//! Project privacy for subscriptions.
//!
//! Queries and edges filter rows through the generated loaders and fetch
//! helpers (`EntityRow::push_visible`, see migrations/0008_planning.sql). Events
//! are published once per workspace, so a private project's changes would still
//! reach every subscriber of the workspace; [`VisibilityFilter`] drops a
//! subscription response when its root object is, or belongs to, a project or
//! task the subscriber may not see (its `id`, `projectId` or `taskId`).

use std::sync::Arc;

use async_graphql::{
    Response, Value,
    extensions::{Extension, ExtensionContext, ExtensionFactory, NextSubscribe},
};
use futures::{StreamExt, stream::BoxStream};
use planio_core::db::Db;

use crate::{ApiState, Viewer, generated::loaders::row_hidden};

/// Schema extension (registered by `crate::build_schema`).
pub struct VisibilityFilter;

impl ExtensionFactory for VisibilityFilter {
    fn create(&self) -> Arc<dyn Extension> {
        Arc::new(VisibilityFilterExtension::default())
    }
}

/// `request_viewer` is the viewer attached to the request itself (rather
/// than to the WebSocket connection), captured in `prepare_request`: the
/// `subscribe` hook runs before it and only sees connection data. Every
/// check needs the real viewer since visibility includes workspace
/// membership (migration 0016).
#[derive(Default)]
struct VisibilityFilterExtension {
    request_viewer: Arc<std::sync::Mutex<Option<String>>>,
}

#[async_graphql::async_trait::async_trait]
impl Extension for VisibilityFilterExtension {
    async fn prepare_request(
        &self,
        ctx: &ExtensionContext<'_>,
        request: async_graphql::Request,
        next: async_graphql::extensions::NextPrepareRequest<'_>,
    ) -> async_graphql::ServerResult<async_graphql::Request> {
        if let Some(v) = request
            .data
            .get(&std::any::TypeId::of::<Viewer>())
            .and_then(|d| d.downcast_ref::<Viewer>())
            .and_then(|v| v.teammate_id.clone())
        {
            *self
                .request_viewer
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = Some(v);
        }
        next.run(ctx, request).await
    }

    fn subscribe<'s>(
        &self,
        ctx: &ExtensionContext<'_>,
        stream: BoxStream<'s, Response>,
        next: NextSubscribe<'_>,
    ) -> BoxStream<'s, Response> {
        let db = ctx.data_opt::<ApiState>().map(|s| s.db.clone());
        let connection_viewer = ctx.data_opt::<Viewer>().and_then(|v| v.teammate_id.clone());
        let request_viewer = self.request_viewer.clone();
        let stream = next.run(ctx, stream);
        let Some(db) = db else {
            return stream;
        };
        stream
            .filter_map(move |resp| {
                let db = db.clone();
                let viewer = request_viewer
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone()
                    .or_else(|| connection_viewer.clone())
                    .unwrap_or_default();
                async move {
                    if hidden(&db, &viewer, &resp).await {
                        None
                    } else {
                        Some(resp)
                    }
                }
            })
            .boxed()
    }
}

/// The ids a subscription payload is about: the root objects' `id`,
/// `projectId` and `taskId`.
pub fn subject_ids(data: &Value) -> Vec<String> {
    let mut out = Vec::new();
    let Value::Object(root) = data else {
        return out;
    };
    for field in root.values() {
        let items: Vec<&Value> = match field {
            Value::List(l) => l.iter().collect(),
            v => vec![v],
        };
        for item in items {
            if let Value::Object(o) = item {
                for key in ["id", "projectId", "taskId"] {
                    if let Some(Value::String(s)) = o.get(key)
                        && !s.is_empty()
                    {
                        out.push(s.clone());
                    }
                }
            }
        }
    }
    out
}

async fn hidden(db: &Db, viewer: &str, resp: &Response) -> bool {
    for id in subject_ids(&resp.data) {
        match row_hidden(db, &id, viewer).await {
            Ok(true) => return true,
            Ok(false) => {}
            Err(e) => {
                tracing::error!(error = %e, "visibility check failed");
                return true;
            }
        }
    }
    false
}
