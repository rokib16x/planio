use async_graphql::{Context, ErrorExtensions};
use planio_core::{Error, db::Db, events::EventBus};

/// Shared state, attached to the schema.
#[derive(Clone)]
pub struct ApiState {
    pub db: Db,
    pub bus: EventBus,
}

/// The signed-in teammate, attached per request (or per WebSocket connection).
#[derive(Clone, Debug, Default)]
pub struct Viewer {
    pub teammate_id: Option<String>,
}

pub trait CtxExt {
    fn state(&self) -> &ApiState;
    fn db(&self) -> &Db {
        &self.state().db
    }
    fn bus(&self) -> &EventBus {
        &self.state().bus
    }
    /// The signed-in teammate's id, or an `UNAUTHENTICATED` error.
    fn viewer_id(&self) -> async_graphql::Result<String>;
}

impl CtxExt for Context<'_> {
    fn state(&self) -> &ApiState {
        self.data_unchecked::<ApiState>()
    }

    fn viewer_id(&self) -> async_graphql::Result<String> {
        self.data_opt::<Viewer>()
            .and_then(|v| v.teammate_id.clone())
            .ok_or_else(|| gql_error(Error::Unauthorized))
    }
}

/// Map domain errors to GraphQL errors with a stable `code` extension.
pub fn gql_error(e: Error) -> async_graphql::Error {
    let code = match &e {
        Error::NotFound(_) => "NOT_FOUND",
        Error::Unauthorized => "UNAUTHENTICATED",
        Error::Forbidden => "FORBIDDEN",
        Error::Invalid(_) => "BAD_USER_INPUT",
        Error::Conflict(_) => "CONFLICT",
        Error::Internal(_) => "INTERNAL_SERVER_ERROR",
    };
    async_graphql::Error::new(e.to_string()).extend_with(|_, ext| ext.set("code", code))
}

/// `?`-friendly conversion: `repo_call().await.gql()?`.
pub trait GqlResult<T> {
    fn gql(self) -> async_graphql::Result<T>;
}

impl<T> GqlResult<T> for planio_core::Result<T> {
    fn gql(self) -> async_graphql::Result<T> {
        self.map_err(gql_error)
    }
}

impl<T> GqlResult<T> for Result<T, sqlx::Error> {
    fn gql(self) -> async_graphql::Result<T> {
        self.map_err(|e| gql_error(e.into()))
    }
}
