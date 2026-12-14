//! Portfolios (`planio_core::repo::collab::portfolios`).

use async_graphql::{Context, ID, InputObject, MaybeUndefined, Object, Subscription};
use futures::{Stream, StreamExt};
use planio_core::repo::collab::{portfolios as repo, roles::Role};

use super::{
    events::{PORTFOLIO_CHANGED, PortfolioBus},
    types::{Portfolio, PortfolioEvent},
};
use crate::{
    context::{CtxExt, GqlResult},
    scalars::Time,
    subscription::{Scope, subscribe},
};

#[derive(InputObject)]
pub struct CreatePortfolioInput {
    pub workspace_id: ID,
    pub name: String,
    pub description: Option<String>,
    pub color: Option<String>,
    /// Defaults to the creator.
    pub owner_id: Option<ID>,
    pub due_date: Option<Time>,
    #[graphql(default)]
    pub project_ids: Vec<ID>,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct UpdatePortfolioInput {
    pub id: ID,
    pub name: Option<String>,
    pub description: Option<String>,
    pub color: Option<String>,
    /// `null` clears the owner.
    pub owner_id: MaybeUndefined<ID>,
    /// `null` clears the due date.
    pub due_date: MaybeUndefined<Time>,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct DeletePortfolioInput {
    pub id: ID,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct PortfolioProjectInput {
    pub portfolio_id: ID,
    pub project_id: ID,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct PortfolioMemberInput {
    pub portfolio_id: ID,
    pub teammate_id: ID,
    pub request_id: String,
}

pub(super) fn maybe<T, U>(v: MaybeUndefined<T>, f: impl FnOnce(T) -> U) -> Option<Option<U>> {
    match v {
        MaybeUndefined::Undefined => None,
        MaybeUndefined::Null => Some(None),
        MaybeUndefined::Value(x) => Some(Some(f(x))),
    }
}

fn emit(ctx: &Context<'_>, request_id: &str, p: &repo::Portfolio) {
    ctx.bus().emit(
        PORTFOLIO_CHANGED,
        &p.row.workspace_id,
        request_id,
        "",
        &PortfolioBus {
            id: p.row.id.clone(),
            deleted: false,
            portfolio: Some(p.clone()),
        },
    );
}

#[derive(Default)]
pub struct PortfolioQuery;

#[Object]
impl PortfolioQuery {
    /// The workspace's portfolios with status and progress (members only).
    async fn portfolios(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
    ) -> async_graphql::Result<Vec<Portfolio>> {
        let viewer = ctx.viewer_id()?;
        let rows = repo::list(ctx.db(), &viewer, &workspace_id).await.gql()?;
        Ok(rows.into_iter().map(Into::into).collect())
    }

    async fn portfolio(&self, ctx: &Context<'_>, id: ID) -> async_graphql::Result<Portfolio> {
        let viewer = ctx.viewer_id()?;
        Ok(repo::get(ctx.db(), &viewer, &id).await.gql()?.into())
    }
}

#[derive(Default)]
pub struct PortfolioMutation;

#[Object]
impl PortfolioMutation {
    /// Members and up; the creator is the default owner and first member.
    async fn create_portfolio(
        &self,
        ctx: &Context<'_>,
        input: CreatePortfolioInput,
    ) -> async_graphql::Result<Portfolio> {
        let viewer = ctx.viewer_id()?;
        let projects: Vec<String> = input.project_ids.into_iter().map(|i| i.0).collect();
        let p = repo::create(
            ctx.db(),
            &viewer,
            &input.workspace_id,
            repo::PortfolioInput {
                name: Some(input.name),
                description: input.description,
                color: input.color,
                owner_id: input.owner_id.map(|o| Some(o.0)),
                due_date: input.due_date.map(|d| Some(d.0)),
            },
            &projects,
        )
        .await
        .gql()?;
        emit(ctx, &input.request_id, &p);
        Ok(p.into())
    }

    /// Admins, the portfolio's owner or its creator.
    async fn update_portfolio(
        &self,
        ctx: &Context<'_>,
        input: UpdatePortfolioInput,
    ) -> async_graphql::Result<Portfolio> {
        let viewer = ctx.viewer_id()?;
        let p = repo::update(
            ctx.db(),
            &viewer,
            &input.id,
            repo::PortfolioInput {
                name: input.name,
                description: input.description,
                color: input.color,
                owner_id: maybe(input.owner_id, |o| o.0),
                due_date: maybe(input.due_date, |d| d.0),
            },
        )
        .await
        .gql()?;
        emit(ctx, &input.request_id, &p);
        Ok(p.into())
    }

    async fn delete_portfolio(
        &self,
        ctx: &Context<'_>,
        input: DeletePortfolioInput,
    ) -> async_graphql::Result<ID> {
        let viewer = ctx.viewer_id()?;
        let ws = repo::delete(ctx.db(), &viewer, &input.id).await.gql()?;
        ctx.bus().emit(
            PORTFOLIO_CHANGED,
            &ws,
            &input.request_id,
            "",
            &PortfolioBus {
                id: input.id.to_string(),
                deleted: true,
                portfolio: None,
            },
        );
        Ok(input.id)
    }

    async fn add_portfolio_project(
        &self,
        ctx: &Context<'_>,
        input: PortfolioProjectInput,
    ) -> async_graphql::Result<Portfolio> {
        let viewer = ctx.viewer_id()?;
        let p = repo::set_project(
            ctx.db(),
            &viewer,
            &input.portfolio_id,
            &input.project_id,
            true,
        )
        .await
        .gql()?;
        emit(ctx, &input.request_id, &p);
        Ok(p.into())
    }

    async fn remove_portfolio_project(
        &self,
        ctx: &Context<'_>,
        input: PortfolioProjectInput,
    ) -> async_graphql::Result<Portfolio> {
        let viewer = ctx.viewer_id()?;
        let p = repo::set_project(
            ctx.db(),
            &viewer,
            &input.portfolio_id,
            &input.project_id,
            false,
        )
        .await
        .gql()?;
        emit(ctx, &input.request_id, &p);
        Ok(p.into())
    }

    async fn add_portfolio_member(
        &self,
        ctx: &Context<'_>,
        input: PortfolioMemberInput,
    ) -> async_graphql::Result<Portfolio> {
        let viewer = ctx.viewer_id()?;
        let p = repo::set_member(
            ctx.db(),
            &viewer,
            &input.portfolio_id,
            &input.teammate_id,
            true,
        )
        .await
        .gql()?;
        emit(ctx, &input.request_id, &p);
        Ok(p.into())
    }

    async fn remove_portfolio_member(
        &self,
        ctx: &Context<'_>,
        input: PortfolioMemberInput,
    ) -> async_graphql::Result<Portfolio> {
        let viewer = ctx.viewer_id()?;
        let p = repo::set_member(
            ctx.db(),
            &viewer,
            &input.portfolio_id,
            &input.teammate_id,
            false,
        )
        .await
        .gql()?;
        emit(ctx, &input.request_id, &p);
        Ok(p.into())
    }
}

#[derive(Default)]
pub struct PortfolioSubscription;

#[Subscription]
impl PortfolioSubscription {
    /// A portfolio of the workspace was created, changed or deleted (members only).
    async fn portfolio_changed(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = PortfolioEvent> + use<>> {
        let viewer = ctx.viewer_id()?;
        planio_core::repo::collab::require_role(ctx.db(), &viewer, &workspace_id, Role::Guest)
            .await
            .gql()?;
        // Recomputed for each subscriber: projects they may not see are left
        // out of the portfolio's list, status and progress.
        let db = ctx.db().clone();
        Ok(subscribe::<PortfolioBus>(
            ctx.bus(),
            PORTFOLIO_CHANGED,
            Scope::Workspace(&workspace_id),
            request_id,
        )
        .then(move |mut ev| {
            let (db, viewer) = (db.clone(), viewer.clone());
            async move {
                if ev.portfolio.is_some() && !ev.deleted {
                    ev.portfolio = repo::get(&db, &viewer, &ev.id).await.ok();
                }
                ev
            }
        })
        .map(Into::into))
    }
}
