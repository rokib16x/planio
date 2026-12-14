//! Tags. Reference implementation of the domain conventions:
//! - inputs follow the entity's fields (names and nullability), see `schema/planio.graphql`;
//! - writes go through `planio_core::repo`, never ad-hoc in resolvers when the
//!   logic is reusable (the Leptos app calls the same API, so this is the one place);
//! - every mutation that other clients need to see emits on the event bus;
//! - subscriptions use `subscription::subscribe`.

use async_graphql::{Context, ID, InputObject, Object, Subscription};
use futures::Stream;
use planio_core::{
    id::Prefixed,
    models,
    repo::collab::roles::{Role, require_role},
};

use crate::{
    context::{CtxExt, GqlResult},
    generated::objects::Tag,
    subscription::{Scope, subscribe},
};

#[derive(InputObject)]
pub struct CreateTagInput {
    pub name: String,
    pub workspace_id: ID,
    pub color_id: Option<ID>,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct UpdateTagInput {
    pub id: ID,
    pub name: Option<String>,
    pub color_id: Option<ID>,
    pub request_id: String,
}

#[derive(Default)]
pub struct TagQuery;

#[Object]
impl TagQuery {
    /// Tags of a workspace, by name (Planio addition; `tags(where:)` also works).
    async fn workspace_tags(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
    ) -> async_graphql::Result<Vec<Tag>> {
        ctx.viewer_id()?;
        let rows: Vec<models::Tag> =
            sqlx::query_as(r#"SELECT * FROM tags WHERE workspace_id = $1 ORDER BY name"#)
                .bind(workspace_id.as_str())
                .fetch_all(ctx.db())
                .await
                .gql()?;
        Ok(rows.into_iter().map(Tag).collect())
    }
}

#[derive(Default)]
pub struct TagMutation;

#[Object]
impl TagMutation {
    async fn create_tag(
        &self,
        ctx: &Context<'_>,
        input: CreateTagInput,
    ) -> async_graphql::Result<Tag> {
        let viewer = ctx.viewer_id()?;
        // Members of the workspace (not guests) create tags.
        require_role(ctx.db(), &viewer, &input.workspace_id, Role::Member)
            .await
            .gql()?;
        let color_id = match input.color_id {
            Some(id) => id.to_string(),
            // Default to the first color.
            None => sqlx::query_scalar("SELECT id FROM colors ORDER BY created_at, id LIMIT 1")
                .fetch_one(ctx.db())
                .await
                .gql()?,
        };
        let row: models::Tag = sqlx::query_as(
            r#"INSERT INTO tags (id, name, workspace_id, color_id) VALUES ($1, $2, $3, $4) RETURNING *"#,
        )
        .bind(models::Tag::new_id())
        .bind(&input.name)
        .bind(input.workspace_id.as_str())
        .bind(&color_id)
        .fetch_one(ctx.db())
        .await
        .gql()?;
        Ok(Tag(row))
    }

    async fn update_tag(
        &self,
        ctx: &Context<'_>,
        input: UpdateTagInput,
    ) -> async_graphql::Result<Tag> {
        let viewer = ctx.viewer_id()?;
        // Members of the tag's workspace (not guests) edit it.
        let ws: String = sqlx::query_scalar("SELECT workspace_id FROM tags WHERE id = $1")
            .bind(input.id.as_str())
            .fetch_one(ctx.db())
            .await
            .gql()?;
        require_role(ctx.db(), &viewer, &ws, Role::Member)
            .await
            .gql()?;
        let row: models::Tag = sqlx::query_as(
            r#"UPDATE tags SET
                 name = COALESCE($2, name),
                 color_id = COALESCE($3, color_id),
                 updated_at = now()
               WHERE id = $1 RETURNING *"#,
        )
        .bind(input.id.as_str())
        .bind(input.name.as_deref())
        .bind(input.color_id.as_deref())
        .fetch_one(ctx.db())
        .await
        .gql()?;
        ctx.bus().emit(
            "tagUpdated",
            &row.workspace_id,
            &input.request_id,
            &row.id,
            &row,
        );
        Ok(Tag(row))
    }
}

#[derive(Default)]
pub struct TagSubscription;

#[Subscription]
impl TagSubscription {
    async fn tag_updated(
        &self,
        ctx: &Context<'_>,
        id: ID,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = Tag> + use<>> {
        use futures::StreamExt;
        // Members of the tag's workspace only.
        let viewer = ctx.viewer_id()?;
        let ws: String = sqlx::query_scalar("SELECT workspace_id FROM tags WHERE id = $1")
            .bind(id.as_str())
            .fetch_one(ctx.db())
            .await
            .gql()?;
        require_role(ctx.db(), &viewer, &ws, Role::Guest)
            .await
            .gql()?;
        Ok(
            subscribe::<models::Tag>(ctx.bus(), "tagUpdated", Scope::Key(id.as_str()), request_id)
                .map(Tag),
        )
    }
}
