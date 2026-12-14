//! HTTP tests for the operations endpoints and middleware: health, readiness
//! and metrics, the shared log-in throttle across two instances, immediate
//! session revocation (same and other instance) and the CSRF Origin check.
//! They need Postgres (`PLANIO_TEST_DATABASE_URL`) and create/drop their own
//! `planio_ops_*` database; skipped without it.

use std::{sync::Arc, time::Duration};

use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, StatusCode, header},
    middleware,
    response::Response,
    routing::post,
};
use leptos::prelude::LeptosOptions;
use planio_api::build_schema;
use planio_core::{
    auth::{AuthKeys, Revocations},
    db::Db,
    events::EventBus,
    repo::media::Media,
};
use serde_json::{Value, json};
use tower::ServiceExt;

use super::{Ops, metrics::Metrics, security::Security};
use crate::AppState;

const SECRET: &[u8] = b"an-auth-secret-for-the-ops-tests-0123456789";

struct TempDb {
    admin: String,
    name: String,
    url: String,
}

impl TempDb {
    async fn new() -> Option<(Self, Db)> {
        let admin = std::env::var("PLANIO_TEST_DATABASE_URL").ok()?;
        let name = format!(
            "planio_ops_http_{}",
            ulid::Ulid::new().to_string().to_lowercase()
        );
        let pool = sqlx::PgPool::connect(&admin).await.expect("connect admin");
        sqlx::query(sqlx::AssertSqlSafe(format!(r#"CREATE DATABASE "{name}""#)))
            .execute(&pool)
            .await
            .expect("create database");
        pool.close().await;
        let base = if admin.ends_with('/') {
            admin.trim_end_matches('/')
        } else {
            admin.rsplit_once('/').map_or(admin.as_str(), |(b, _)| b)
        };
        let url = format!("{base}/{name}");
        let db = planio_core::db::connect(&url).await.expect("connect");
        Some((Self { admin, name, url }, db))
    }

    async fn drop(self) {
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
}

/// One "instance": its own pool, bus (relayed through Postgres) and
/// revocation set.
fn instance(db: Db, revocations: Arc<Revocations>) -> AppState {
    let bus = EventBus::connect_with(&db, revocations.clone());
    let dir = std::env::temp_dir().join(format!("planio_ops_http_{}", ulid::Ulid::new()));
    AppState {
        schema: build_schema(db.clone(), bus.clone()),
        db,
        bus,
        keys: Arc::new(AuthKeys::with_revocations(SECRET, revocations).unwrap()),
        secure_cookies: false,
        media: Arc::new(Media::local(dir).unwrap()),
        leptos_options: LeptosOptions::builder().output_name("planio").build(),
        ops: Arc::new(Ops {
            metrics: Arc::new(Metrics::new()),
            security: Security::new(true, &[], vec!["https://planio.example.com".into()]),
            metrics_token: Some("metrics-secret".into()),
        }),
    }
}

fn app(state: AppState) -> Router {
    Router::new()
        .route("/api/graphql", post(crate::graphql))
        .nest("/api/auth", crate::auth_routes::router())
        .merge(super::router())
        .layer(middleware::from_fn_with_state(
            state.clone(),
            super::request_context,
        ))
        .with_state(state)
}

async fn send(app: &Router, req: Request<Body>) -> Response {
    app.clone().oneshot(req).await.unwrap()
}

async fn body_json(res: Response) -> Value {
    let bytes = to_bytes(res.into_body(), 1 << 20).await.unwrap();
    serde_json::from_slice(&bytes).unwrap_or(Value::Null)
}

async fn body_text(res: Response) -> String {
    let bytes = to_bytes(res.into_body(), 1 << 22).await.unwrap();
    String::from_utf8_lossy(&bytes).into_owned()
}

fn get(uri: &str) -> Request<Body> {
    Request::get(uri).body(Body::empty()).unwrap()
}

fn post_json(uri: &str, body: Value) -> Request<Body> {
    Request::post(uri)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_string()))
        .unwrap()
}

/// `name=value` pairs of the response's cookies.
fn cookies(res: &Response) -> String {
    res.headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .filter_map(|v| v.split(';').next())
        .collect::<Vec<_>>()
        .join("; ")
}

async fn me(app: &Router, cookie: &str) -> Value {
    let req = Request::post("/api/graphql")
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::COOKIE, cookie)
        .header(header::HOST, "app.test")
        .header(header::ORIGIN, "http://app.test")
        .body(Body::from(
            json!({ "query": "{ me { id email } }" }).to_string(),
        ))
        .unwrap();
    let res = send(app, req).await;
    assert_eq!(res.status(), StatusCode::OK);
    body_json(res).await["data"]["me"].clone()
}

#[tokio::test]
async fn health_readiness_and_metrics() {
    let Some((t, db)) = TempDb::new().await else {
        eprintln!("PLANIO_TEST_DATABASE_URL not set; skipped");
        return;
    };
    let state = instance(db.clone(), Revocations::new());
    let app = app(state);

    let res = send(&app, get("/healthz")).await;
    assert_eq!(res.status(), StatusCode::OK);
    // Every response carries a request id and the security headers.
    assert_eq!(res.headers()["x-request-id"].len(), 26);
    assert_eq!(res.headers()[header::X_FRAME_OPTIONS], "DENY");
    assert!(
        res.headers()[header::CONTENT_SECURITY_POLICY]
            .to_str()
            .unwrap()
            .contains("frame-ancestors 'none'")
    );
    assert!(
        res.headers()
            .contains_key(header::STRICT_TRANSPORT_SECURITY)
    );
    assert_eq!(
        res.headers()[header::REFERRER_POLICY],
        "strict-origin-when-cross-origin"
    );
    assert!(res.headers().contains_key("permissions-policy"));
    // An incoming request id is kept.
    let res = send(
        &app,
        Request::get("/healthz")
            .header("x-request-id", "abc-123")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(res.headers()["x-request-id"], "abc-123");

    let res = send(&app, get("/readyz")).await;
    assert_eq!(res.status(), StatusCode::OK);
    let body = body_json(res).await;
    assert_eq!(body["status"], "ready");
    assert_eq!(body["migrations"], "ok");

    // A missing migration makes the instance unready.
    sqlx::query("UPDATE _sqlx_migrations SET success = false WHERE version = 12")
        .execute(&db)
        .await
        .unwrap();
    let res = send(&app, get("/readyz")).await;
    assert_eq!(res.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert!(
        body_json(res).await["migrations"]
            .as_str()
            .unwrap()
            .contains("pending")
    );
    sqlx::query("UPDATE _sqlx_migrations SET success = true WHERE version = 12")
        .execute(&db)
        .await
        .unwrap();

    // GraphQL timings by operation.
    let res = send(
        &app,
        post_json(
            "/api/graphql",
            json!({ "query": "query Probe { __typename }", "operationName": "Probe" }),
        ),
    )
    .await;
    assert_eq!(res.status(), StatusCode::OK);

    // Metrics need the token.
    let res = send(&app, get("/metrics")).await;
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    let res = send(
        &app,
        Request::get("/metrics")
            .header(header::AUTHORIZATION, "Bearer wrong")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    let res = send(
        &app,
        Request::get("/metrics")
            .header(header::AUTHORIZATION, "Bearer metrics-secret")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(res.status(), StatusCode::OK);
    assert!(
        res.headers()[header::CONTENT_TYPE]
            .to_str()
            .unwrap()
            .starts_with("text/plain; version=0.0.4")
    );
    let text = body_text(res).await;
    for series in [
        "planio_http_request_duration_seconds_count{method=\"GET\",route=\"health\",status=\"200\"}",
        "planio_http_request_duration_seconds_count{method=\"GET\",route=\"health\",status=\"503\"} 1",
        "planio_graphql_operation_duration_seconds_count{operation=\"Probe\",status=\"ok\"} 1",
        "planio_db_pool_connections{state=\"max\"}",
        "planio_websocket_connections 0",
        "planio_events_total{direction=\"published\"}",
        "planio_build_info{version=",
    ] {
        assert!(text.contains(series), "missing {series} in\n{text}");
    }
    db.close().await;
    t.drop().await;
}

#[tokio::test]
async fn login_throttle_and_revocation_across_instances() {
    let Some((t, db_a)) = TempDb::new().await else {
        eprintln!("PLANIO_TEST_DATABASE_URL not set; skipped");
        return;
    };
    let db_b = sqlx::PgPool::connect(&t.url).await.unwrap();
    // A checks the process-wide set like a real server; B has its own.
    let a = instance(db_a.clone(), Revocations::global().clone());
    let b_state = instance(db_b.clone(), Revocations::new());
    let b_revocations = b_state.keys.revocations().clone();
    let (app_a, app_b) = (app(a.clone()), app(b_state.clone()));
    planio_core::seed::lookups(&db_a).await.unwrap();

    let res = send(
        &app_a,
        post_json(
            "/api/auth/signup",
            json!({ "name": "Ops", "email": "ops@example.com", "password": "a-good-password" }),
        ),
    )
    .await;
    assert_eq!(res.status(), StatusCode::OK, "{}", body_text(res).await);

    // Wrong passwords alternate between the two instances: the limit is shared.
    for i in 0..10 {
        let app = if i % 2 == 0 { &app_a } else { &app_b };
        let res = send(
            app,
            post_json(
                "/api/auth/login",
                json!({ "email": "ops@example.com", "password": format!("wrong-{i}") }),
            ),
        )
        .await;
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    }
    for app in [&app_a, &app_b] {
        let res = send(
            app,
            post_json(
                "/api/auth/login",
                json!({ "email": "OPS@example.com", "password": "a-good-password" }),
            ),
        )
        .await;
        assert_eq!(res.status(), StatusCode::TOO_MANY_REQUESTS);
    }
    sqlx::query("DELETE FROM rate_limit_hits")
        .execute(&db_a)
        .await
        .unwrap();

    // Log in on A; the access token works on both instances.
    let res = send(
        &app_a,
        post_json(
            "/api/auth/login",
            json!({ "email": "ops@example.com", "password": "a-good-password" }),
        ),
    )
    .await;
    assert_eq!(res.status(), StatusCode::OK);
    let cookie = cookies(&res);
    assert_eq!(me(&app_a, &cookie).await["email"], "ops@example.com");
    assert_eq!(me(&app_b, &cookie).await["email"], "ops@example.com");

    // A cookie-authenticated POST from another origin is refused.
    let res = send(
        &app_a,
        Request::post("/api/graphql")
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::COOKIE, &cookie)
            .header(header::HOST, "app.test")
            .header(header::ORIGIN, "https://evil.test")
            .body(Body::from(json!({ "query": "{ me { id } }" }).to_string()))
            .unwrap(),
    )
    .await;
    assert_eq!(res.status(), StatusCode::FORBIDDEN);

    // Log out on A: the (unexpired) access token stops working right away on
    // A, and on B as soon as the NOTIFY arrives.
    let res = send(
        &app_a,
        Request::post("/api/auth/logout")
            .header(header::COOKIE, &cookie)
            .header(header::HOST, "app.test")
            .header(header::ORIGIN, "http://app.test")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(res.status(), StatusCode::NO_CONTENT);
    assert!(me(&app_a, &cookie).await.is_null(), "revoked on A at once");
    let mut revoked_on_b = false;
    for _ in 0..100 {
        if me(&app_b, &cookie).await.is_null() {
            revoked_on_b = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(revoked_on_b, "revoked on B");
    assert!(!b_revocations.is_empty());

    drop((a, b_state, app_a, app_b));
    db_a.close().await;
    db_b.close().await;
    t.drop().await;
}
