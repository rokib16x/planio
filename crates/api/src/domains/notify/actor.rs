//! Runs every GraphQL operation on behalf of its viewer
//! ([`planio_core::db::with_actor`]), so the database triggers know who made a
//! change (notification actors, task history).

use std::sync::Arc;

use async_graphql::{
    Response,
    extensions::{Extension, ExtensionContext, ExtensionFactory, NextExecute},
};

use crate::Viewer;

/// Schema extension (registered by `crate::build_schema`).
pub struct ActorScope;

impl ExtensionFactory for ActorScope {
    fn create(&self) -> Arc<dyn Extension> {
        Arc::new(ActorScopeExtension)
    }
}

struct ActorScopeExtension;

#[async_graphql::async_trait::async_trait]
impl Extension for ActorScopeExtension {
    async fn execute(
        &self,
        ctx: &ExtensionContext<'_>,
        operation_name: Option<&str>,
        next: NextExecute<'_>,
    ) -> Response {
        match ctx.data_opt::<Viewer>().and_then(|v| v.teammate_id.clone()) {
            Some(actor) => planio_core::db::with_actor(actor, next.run(ctx, operation_name)).await,
            None => next.run(ctx, operation_name).await,
        }
    }
}
