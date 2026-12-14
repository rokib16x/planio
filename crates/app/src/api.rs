//! GraphQL client used by every page.
//!
//! - During server rendering, documents run in-process against the schema with
//!   the request's viewer (no HTTP hop).
//! - In the browser, they POST to `/api/graphql` with the session cookie, and
//!   transparently refresh the access token once on `UNAUTHENTICATED`.

use serde::{Deserialize, de::DeserializeOwned};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum ApiError {
    #[error("not signed in")]
    Unauthenticated,
    #[error("{0}")]
    GraphQL(String),
    #[error("network error: {0}")]
    Network(String),
    #[error("unexpected response: {0}")]
    Decode(String),
}

#[derive(Deserialize)]
struct GqlError {
    message: String,
    #[serde(default)]
    extensions: Option<Value>,
}

#[derive(Deserialize)]
struct GqlResponse {
    data: Option<Value>,
    #[serde(default)]
    errors: Vec<GqlError>,
}

fn decode<T: DeserializeOwned>(res: GqlResponse) -> Result<T, ApiError> {
    if let Some(e) = res.errors.first() {
        let code = e
            .extensions
            .as_ref()
            .and_then(|x| x.get("code"))
            .and_then(|c| c.as_str());
        return Err(if code == Some("UNAUTHENTICATED") {
            ApiError::Unauthenticated
        } else {
            ApiError::GraphQL(e.message.clone())
        });
    }
    serde_json::from_value(res.data.unwrap_or(Value::Null))
        .map_err(|e| ApiError::Decode(e.to_string()))
}

#[cfg(feature = "ssr")]
#[derive(Clone)]
pub struct ServerApi {
    schema: planio_api::PlanioSchema,
    viewer: planio_api::Viewer,
}

#[cfg(feature = "ssr")]
impl ServerApi {
    pub fn new(schema: planio_api::PlanioSchema, viewer: planio_api::Viewer) -> Self {
        Self { schema, viewer }
    }

    pub fn viewer_id(&self) -> Option<String> {
        self.viewer.teammate_id.clone()
    }
}

/// Run a GraphQL document and decode `data` into `T`.
pub async fn gql<T: DeserializeOwned>(query: &str, variables: Value) -> Result<T, ApiError> {
    #[cfg(feature = "ssr")]
    {
        let api = leptos::prelude::use_context::<ServerApi>()
            .ok_or_else(|| ApiError::Network("no server api in context".into()))?;
        let req = async_graphql::Request::new(query)
            .variables(async_graphql::Variables::from_json(variables))
            .data(api.viewer.clone());
        let res = api.schema.execute(req).await;
        let json = serde_json::to_value(&res).map_err(|e| ApiError::Decode(e.to_string()))?;
        let parsed: GqlResponse =
            serde_json::from_value(json).map_err(|e| ApiError::Decode(e.to_string()))?;
        decode(parsed)
    }
    #[cfg(not(feature = "ssr"))]
    {
        // Browser futures are !Send; wrap so `gql` can feed `Resource`s (single-threaded wasm).
        let query = query.to_owned();
        send_wrapper::SendWrapper::new(async move {
            match post(&query, &variables).await {
                Err(ApiError::Unauthenticated) if refresh().await => post(&query, &variables).await,
                other => other,
            }
        })
        .await
    }
}

#[cfg(not(feature = "ssr"))]
async fn post<T: DeserializeOwned>(query: &str, variables: &Value) -> Result<T, ApiError> {
    #[cfg(feature = "hydrate")]
    {
        let body = serde_json::json!({ "query": query, "variables": variables });
        let res = gloo_net::http::Request::post("/api/graphql")
            .json(&body)
            .map_err(|e| ApiError::Network(e.to_string()))?
            .send()
            .await
            .map_err(|e| ApiError::Network(e.to_string()))?;
        let parsed: GqlResponse = res
            .json()
            .await
            .map_err(|e| ApiError::Decode(e.to_string()))?;
        decode(parsed)
    }
    #[cfg(not(feature = "hydrate"))]
    {
        let _ = (query, variables);
        Err(ApiError::Network("no transport".into()))
    }
}

/// Exchange the refresh cookie for a new access cookie. True on success.
#[cfg(not(feature = "ssr"))]
pub async fn refresh() -> bool {
    #[cfg(feature = "hydrate")]
    {
        gloo_net::http::Request::post("/api/auth/refresh")
            .send()
            .await
            .is_ok_and(|r| r.ok())
    }
    #[cfg(not(feature = "hydrate"))]
    {
        false
    }
}

/// A relay connection (`{ edges: [{ node }] }`), as returned by list queries.
#[derive(Debug, Clone, Deserialize)]
pub struct Connection<T> {
    #[serde(default = "Vec::new")]
    pub edges: Vec<Edge<T>>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Edge<T> {
    pub node: T,
}

impl<T> Connection<T> {
    /// The nodes of a connection, in edge order.
    pub fn into_nodes(self) -> Vec<T> {
        self.edges.into_iter().map(|e| e.node).collect()
    }
}

impl ApiError {
    pub fn is_unauthenticated(&self) -> bool {
        matches!(self, ApiError::Unauthenticated)
    }
}

/// POST JSON to a REST endpoint (`/api/auth/*`). Error bodies `{"error": "..."}`
/// become `ApiError::GraphQL(message)`.
pub async fn post_json(path: &str, body: &Value) -> Result<Value, ApiError> {
    #[cfg(feature = "hydrate")]
    {
        let res = gloo_net::http::Request::post(path)
            .json(body)
            .map_err(|e| ApiError::Network(e.to_string()))?
            .send()
            .await
            .map_err(|e| ApiError::Network(e.to_string()))?;
        let status = res.status();
        let text = res.text().await.unwrap_or_default();
        let json: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        if res.ok() {
            return Ok(json);
        }
        let message = json
            .get("error")
            .and_then(|e| e.as_str())
            .map(str::to_owned)
            .unwrap_or_else(|| format!("request failed ({status})"));
        Err(ApiError::GraphQL(message))
    }
    #[cfg(not(feature = "hydrate"))]
    {
        let _ = (path, body);
        Err(ApiError::Network("no transport".into()))
    }
}

/// Send the browser to `/login?next=<current path>` (a full navigation, so the
/// server renders with fresh cookies). No-op outside the browser.
pub fn redirect_to_login() {
    #[cfg(feature = "hydrate")]
    {
        let loc = leptos::prelude::window().location();
        let here = format!(
            "{}{}",
            loc.pathname().unwrap_or_default(),
            loc.search().unwrap_or_default()
        );
        let target = if here.starts_with("/login") || here.starts_with("/signup") || here == "/" {
            "/login".to_owned()
        } else {
            format!(
                "/login?next={}",
                String::from(js_sys::encode_uri_component(&here))
            )
        };
        let _ = loc.set_href(&target);
    }
}

/// Client-side error policy: `Unauthenticated` → login page. Returns the error for further handling.
pub fn handle_error(err: ApiError) -> ApiError {
    if err.is_unauthenticated() {
        redirect_to_login();
    }
    err
}
