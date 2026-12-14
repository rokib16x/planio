//! Command palette: `paletteSearch`, `paletteRecent`, `recordPaletteVisit`.

use async_graphql::{Context, ID, InputObject, Object};
use planio_core::repo::integrations::palette;

use super::types::PaletteResult;
use crate::context::{CtxExt, GqlResult};

#[derive(InputObject)]
pub struct RecordPaletteVisitInput {
    pub workspace_id: ID,
    /// `task`, `project`, `person`, `portfolio`, `goal`, `saved_search`, `doc`.
    pub kind: String,
    pub target_id: ID,
}

#[derive(Default)]
pub struct PaletteQuery;

#[Object]
impl PaletteQuery {
    /// Fuzzy search for the command palette: tasks, projects, people,
    /// portfolios, goals, the viewer's saved searches and docs, best match
    /// first. Only what the viewer may see (private projects of others and
    /// the trash never show up).
    async fn palette_search(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
        query: String,
        kinds: Option<Vec<String>>,
        limit: Option<i32>,
    ) -> async_graphql::Result<Vec<PaletteResult>> {
        let viewer = ctx.viewer_id()?;
        let rows = palette::search(
            ctx.db(),
            &viewer,
            &workspace_id,
            &query,
            &kinds.unwrap_or_default(),
            usize::try_from(limit.unwrap_or(30)).unwrap_or(30),
        )
        .await
        .gql()?;
        Ok(rows.into_iter().map(Into::into).collect())
    }

    /// The viewer's recently opened items (still visible ones), newest first.
    async fn palette_recent(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
        limit: Option<i32>,
    ) -> async_graphql::Result<Vec<PaletteResult>> {
        let viewer = ctx.viewer_id()?;
        let rows = palette::recent(
            ctx.db(),
            &viewer,
            &workspace_id,
            usize::try_from(limit.unwrap_or(8).clamp(1, 50)).unwrap_or(8),
        )
        .await
        .gql()?;
        Ok(rows.into_iter().map(Into::into).collect())
    }
}

#[derive(Default)]
pub struct PaletteMutation;

#[Object]
impl PaletteMutation {
    /// Remember an item the viewer opened from the palette (recent items).
    async fn record_palette_visit(
        &self,
        ctx: &Context<'_>,
        input: RecordPaletteVisitInput,
    ) -> async_graphql::Result<bool> {
        let viewer = ctx.viewer_id()?;
        palette::record_recent(
            ctx.db(),
            &viewer,
            &input.workspace_id,
            &input.kind,
            &input.target_id,
        )
        .await
        .gql()?;
        Ok(true)
    }
}
