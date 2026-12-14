//! Test fixture: a seeded temporary database (`planio_mcp_*`) and the MCP +
//! OAuth router served on a random local port.
//!
//! Needs Postgres: `PLANIO_TEST_DATABASE_URL` (a server URL whose user may
//! create databases). Without it the tests are skipped.

#![allow(dead_code)]

use std::{path::PathBuf, sync::Arc};

use planio_api::{PlanioSchema, Viewer, build_schema};
use planio_core::{
    auth::{self, AuthKeys},
    db::Db,
    events::EventBus,
    repo::{access, media::Media},
};
use serde_json::{Value, json};

pub const SECRET: &[u8] = b"test-secret-test-secret-test-secret-0123";

pub struct App {
    pub base: String,
    pub db: Db,
    pub schema: PlanioSchema,
    pub bus: EventBus,
    pub keys: Arc<AuthKeys>,
    pub demo: String,
    pub other: String,
    pub ws: String,
    pub http: reqwest::Client,
    admin: String,
    name: String,
    upload_dir: PathBuf,
    server: tokio::task::JoinHandle<()>,
}

pub fn session_cookie_viewer(keys: Arc<AuthKeys>) -> planio_mcp::SessionViewer {
    Arc::new(move |headers: &http::HeaderMap| {
        headers
            .get_all(http::header::COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .flat_map(|v| v.split(';'))
            .filter_map(|kv| kv.trim().split_once('='))
            .find(|(k, _)| *k == "planio_access")
            .and_then(|(_, v)| keys.verify_access_token(v).ok())
            .map(|c| c.sub)
    })
}

impl App {
    pub async fn start(allow_private_fetch: bool) -> Option<Self> {
        let admin = std::env::var("PLANIO_TEST_DATABASE_URL").ok()?;
        let _ = rustls::crypto::ring::default_provider().install_default();
        let name = format!("planio_mcp_{}", planio_core::id::new_id("").to_lowercase());
        let pool = sqlx::PgPool::connect(&admin).await.expect("connect admin");
        sqlx::query(sqlx::AssertSqlSafe(format!(r#"CREATE DATABASE "{name}""#)))
            .execute(&pool)
            .await
            .expect("create database");
        pool.close().await;
        let (root, _) = admin.rsplit_once('/').expect("database url");
        let db = planio_core::db::connect(&format!("{root}/{name}"))
            .await
            .expect("connect");
        planio_core::seed::run(&db).await.expect("seed");

        let demo: String = sqlx::query_scalar("SELECT id FROM teammates WHERE email = $1")
            .bind(planio_core::seed::teammate::DEMO_EMAIL)
            .fetch_one(&db)
            .await
            .unwrap();
        let ws: String = sqlx::query_scalar(
            "SELECT w.id FROM workspaces w JOIN workspace_teammates wt ON wt.workspace_id = w.id \
             WHERE wt.teammate_id = $1 AND w.name = $2",
        )
        .bind(&demo)
        .bind(planio_core::seed::workspace::MY_WORKSPACE)
        .fetch_one(&db)
        .await
        .unwrap();
        let other: String = sqlx::query_scalar(
            "SELECT t.id FROM teammates t JOIN workspace_teammates wt ON wt.teammate_id = t.id \
             WHERE wt.workspace_id = $1 AND t.id <> $2 ORDER BY t.email LIMIT 1",
        )
        .bind(&ws)
        .bind(&demo)
        .fetch_one(&db)
        .await
        .unwrap();

        let bus = EventBus::new();
        let schema = build_schema(db.clone(), bus.clone());
        let keys = Arc::new(AuthKeys::new(SECRET).unwrap());
        let upload_dir = std::env::temp_dir().join(&name);
        let state = planio_mcp::McpState {
            schema: schema.clone(),
            db: db.clone(),
            bus: bus.clone(),
            uploads: Arc::new(Media::local(&upload_dir).unwrap()),
            keys: keys.clone(),
            session_viewer: session_cookie_viewer(keys.clone()),
            fetch_allow_private: allow_private_fetch,
        };
        let router: axum::Router = planio_mcp::router(state);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, router).await;
        });
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap();
        Some(Self {
            base: format!("http://{addr}"),
            db,
            schema,
            bus,
            keys,
            demo,
            other,
            ws,
            http,
            admin,
            name,
            upload_dir,
            server,
        })
    }

    pub async fn stop(self) {
        self.server.abort();
        self.db.close().await;
        let _ = std::fs::remove_dir_all(&self.upload_dir);
        let pool = sqlx::PgPool::connect(&self.admin)
            .await
            .expect("connect admin");
        let _ = sqlx::query(sqlx::AssertSqlSafe(format!(
            r#"DROP DATABASE IF EXISTS "{}" WITH (FORCE)"#,
            self.name
        )))
        .execute(&pool)
        .await;
    }

    /// A personal access token of `teammate`.
    pub async fn token(&self, teammate: &str, scopes: &[&str]) -> String {
        let scopes: Vec<String> = scopes.iter().map(|s| (*s).to_owned()).collect();
        access::create_api_token(&self.db, teammate, "test", &scopes, None)
            .await
            .unwrap()
            .plaintext
    }

    /// A browser session cookie for `teammate`.
    pub async fn session_cookie(&self, teammate: &str) -> String {
        let tokens = auth::create_session(&self.db, &self.keys, teammate, None)
            .await
            .unwrap();
        format!("planio_access={}", tokens.access_token)
    }

    /// GraphQL as a session of `teammate` (what the web UI sees).
    pub async fn gql(&self, teammate: &str, doc: &str, vars: Value) -> Value {
        let res = self
            .schema
            .execute(
                async_graphql::Request::new(doc)
                    .variables(async_graphql::Variables::from_json(vars))
                    .data(Viewer {
                        teammate_id: Some(teammate.to_owned()),
                    }),
            )
            .await;
        assert!(res.errors.is_empty(), "{doc}: {:?}", res.errors);
        res.data.into_json().unwrap()
    }

    /// POST a JSON-RPC message to `/mcp`; returns status, headers and the
    /// JSON-RPC response (from JSON or an SSE stream).
    pub async fn rpc(
        &self,
        token: Option<&str>,
        method: &str,
        params: Value,
    ) -> (u16, reqwest::header::HeaderMap, Value) {
        let mut req = self
            .http
            .post(format!("{}/mcp", self.base))
            .header("Accept", "application/json, text/event-stream")
            .header("Content-Type", "application/json");
        if method != "initialize" {
            req = req.header("MCP-Protocol-Version", "2025-06-18");
        }
        if let Some(t) = token {
            req = req.header("Authorization", format!("Bearer {t}"));
        }
        let body = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
        let res = req.body(body.to_string()).send().await.unwrap();
        let status = res.status().as_u16();
        let headers = res.headers().clone();
        let text = res.text().await.unwrap();
        let value = serde_json::from_str::<Value>(&text).unwrap_or_else(|_| {
            // SSE: the last `data:` line carrying a JSON-RPC response.
            text.lines()
                .filter_map(|l| l.strip_prefix("data:"))
                .filter_map(|d| serde_json::from_str::<Value>(d.trim()).ok())
                .rfind(|v| v.get("id").is_some())
                .unwrap_or(Value::String(text.clone()))
        });
        (status, headers, value)
    }

    pub async fn initialize(&self, token: &str) -> Value {
        let (status, _, v) = self
            .rpc(
                Some(token),
                "initialize",
                json!({
                    "protocolVersion": "2025-06-18",
                    "capabilities": {},
                    "clientInfo": { "name": "planio-tests", "version": "1.0" }
                }),
            )
            .await;
        assert_eq!(status, 200, "{v}");
        v
    }

    /// `tools/call`: `(is_error, text, parsed JSON of the text if any)`.
    pub async fn call(&self, token: &str, tool: &str, args: Value) -> (bool, String, Value) {
        let (status, _, v) = self
            .rpc(
                Some(token),
                "tools/call",
                json!({ "name": tool, "arguments": args }),
            )
            .await;
        assert_eq!(status, 200, "{v}");
        let result = v.get("result").unwrap_or_else(|| panic!("{tool}: {v}"));
        let text = result["content"][0]["text"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        let is_error = result["isError"] == true;
        let parsed = serde_json::from_str(&text).unwrap_or(Value::Null);
        (is_error, text, parsed)
    }

    /// A tool call that must succeed.
    pub async fn ok(&self, token: &str, tool: &str, args: Value) -> Value {
        let (err, text, v) = self.call(token, tool, args).await;
        assert!(!err, "{tool} failed: {text}");
        v
    }
}
