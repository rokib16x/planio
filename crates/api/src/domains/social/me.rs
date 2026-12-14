//! `me`, `updateMe`, `meUpdated`. `me` is the signed-in viewer. `updateMe`
//! notifies `meUpdated(id:)` and `teammateUpdated(id:)` subscribers of that
//! teammate (with no `requestId` filter, so the sender gets its own echo too).

use async_graphql::{Context, ID, InputObject, Object, Subscription};
use futures::{Stream, StreamExt};
use planio_core::{Error, models, repo::social::me as repo};

use crate::{
    context::{CtxExt, GqlResult, gql_error},
    scalars::fmt_time,
    subscription::{Scope, subscribe},
};

/// The usual `requestId` filter does not apply to these events: they are
/// published with an empty request id, and `meUpdated` subscribes with one no
/// client can send.
const NO_REQUEST_ID: &str = "";
const ME_SUBSCRIBER: &str = "\u{0}meUpdated";

pub struct Me(pub models::Teammate);

#[Object]
impl Me {
    async fn id(&self) -> ID {
        ID(self.0.id.clone())
    }
    async fn name(&self) -> &str {
        &self.0.name
    }
    async fn image(&self) -> &str {
        &self.0.image
    }
    async fn email(&self) -> &str {
        &self.0.email
    }
    async fn created_at(&self) -> String {
        fmt_time(&self.0.created_at)
    }
    async fn updated_at(&self) -> String {
        fmt_time(&self.0.updated_at)
    }
}

#[derive(InputObject)]
pub struct UpdateMeInput {
    pub id: ID,
    pub name: Option<String>,
    pub image: Option<String>,
    pub email: Option<String>,
}

#[derive(Default)]
pub struct MeQuery;

#[Object]
impl MeQuery {
    /// The signed-in teammate, or null when signed out.
    async fn me(&self, ctx: &Context<'_>) -> async_graphql::Result<Option<Me>> {
        let Ok(viewer) = ctx.viewer_id() else {
            return Ok(None);
        };
        match repo::get(ctx.db(), &viewer).await {
            Ok(t) => Ok(Some(Me(t))),
            Err(Error::NotFound(_)) => Ok(None),
            Err(e) => Err(gql_error(e)),
        }
    }
}

#[derive(Default)]
pub struct MeMutation;

#[Object]
impl MeMutation {
    async fn update_me(
        &self,
        ctx: &Context<'_>,
        input: UpdateMeInput,
    ) -> async_graphql::Result<Me> {
        let viewer = ctx.viewer_id()?;
        let row = repo::update(
            ctx.db(),
            &viewer,
            repo::UpdateMe {
                id: input.id.0,
                name: input.name,
                image: input.image,
                email: input.email,
            },
        )
        .await
        .gql()?;
        ctx.bus()
            .emit("meUpdated", "", NO_REQUEST_ID, &row.id, &row);
        ctx.bus()
            .emit("teammateUpdated", "", NO_REQUEST_ID, &row.id, &row);
        Ok(Me(row))
    }
}

#[derive(Default)]
pub struct MeSubscription;

#[Subscription]
impl MeSubscription {
    /// Only for the viewer's own id.
    async fn me_updated(
        &self,
        ctx: &Context<'_>,
        id: ID,
    ) -> async_graphql::Result<impl Stream<Item = Me> + use<>> {
        let viewer = ctx.viewer_id()?;
        if viewer != id.as_str() {
            return Err(gql_error(Error::Forbidden));
        }
        Ok(subscribe::<models::Teammate>(
            ctx.bus(),
            "meUpdated",
            Scope::Key(&id),
            ME_SUBSCRIBER.into(),
        )
        .map(Me))
    }
}
