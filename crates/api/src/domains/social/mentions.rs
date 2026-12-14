//! `mentions(where:)`: search teammates, the workspace, projects and tasks.

use async_graphql::{Context, ID, InputObject, Object};
use planio_core::repo::social::mentions as repo;

use super::workspace_viewer;
use crate::context::{CtxExt, GqlResult};

#[derive(InputObject)]
pub struct MentionWhereInput {
    pub workspace_id: ID,
    pub query: String,
    pub limit: Option<i32>,
}

pub struct Mention(pub repo::Mention);

#[Object]
impl Mention {
    async fn id(&self) -> ID {
        ID(self.0.id.clone())
    }
    async fn project_id(&self) -> ID {
        ID(self.0.project_id.clone())
    }
    #[graphql(name = "type")]
    async fn kind(&self) -> i32 {
        self.0.kind
    }
    async fn text(&self) -> &str {
        &self.0.text
    }
    async fn title(&self) -> &str {
        &self.0.title
    }
    async fn subtitle(&self) -> &str {
        &self.0.subtitle
    }
    async fn href(&self) -> &str {
        &self.0.href
    }
    async fn image(&self) -> &str {
        &self.0.image
    }
    async fn completed(&self) -> bool {
        self.0.completed
    }
}

#[derive(Default)]
pub struct MentionQuery;

#[Object]
impl MentionQuery {
    async fn mentions(
        &self,
        ctx: &Context<'_>,
        r#where: MentionWhereInput,
    ) -> async_graphql::Result<Vec<Mention>> {
        let viewer = workspace_viewer(ctx, &r#where.workspace_id).await?;
        let rows = repo::search(
            ctx.db(),
            &viewer,
            &r#where.workspace_id,
            &r#where.query,
            r#where.limit.map(i64::from),
        )
        .await
        .gql()?;
        Ok(rows.into_iter().map(Mention).collect())
    }
}
