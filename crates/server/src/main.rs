#![recursion_limit = "256"]
//! Planio server: Leptos app + GraphQL API + auth, on one port.

mod access;
mod auth_routes;
mod files;
mod integrations;
mod notify;
mod ops;
mod planning;
mod security_routes;
#[cfg(test)]
mod security_tests;

use std::sync::Arc;

use async_graphql::http::{ALL_WEBSOCKET_PROTOCOLS, GraphiQLSource};
use async_graphql_axum::{GraphQLProtocol, GraphQLRequest, GraphQLResponse, GraphQLWebSocket};
use axum::{
    Router,
    extract::{Request, State, WebSocketUpgrade},
    http::{HeaderMap, HeaderValue, header},
    middleware::{self, Next},
    response::{Html, IntoResponse, Response},
    routing::get,
};
use leptos::prelude::*;
use leptos_axum::{LeptosRoutes, generate_route_list};
use planio_api::{PlanioSchema, Viewer, build_schema, domains::preferences::ViewerSession};
use planio_core::{
    auth::{self, AuthKeys},
    db,
    events::EventBus,
    repo::media::{self, Media},
};
use tower_http::{catch_panic::CatchPanicLayer, compression::CompressionLayer, trace::TraceLayer};

#[derive(Clone)]
pub struct AppState {
    pub db: db::Db,
    pub schema: PlanioSchema,
    /// The schema's event bus (for events raised outside GraphQL, e.g. uploads).
    pub bus: EventBus,
    pub keys: Arc<AuthKeys>,
    pub secure_cookies: bool,
    /// Storage backend and limits for uploads (`planio_core::repo::media`).
    pub media: Arc<Media>,
    pub leptos_options: LeptosOptions,
    /// Metrics, security headers / CSRF settings (`ops`).
    pub ops: Arc<ops::Ops>,
}

impl axum::extract::FromRef<AppState> for LeptosOptions {
    fn from_ref(s: &AppState) -> Self {
        s.leptos_options.clone()
    }
}

/// The signed-in teammate from `Authorization: Bearer` or the access cookie.
pub fn viewer_from_headers(state: &AppState, headers: &HeaderMap) -> Viewer {
    let bearer = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "));
    let token = bearer.or_else(|| auth_routes::cookie(headers, auth_routes::ACCESS_COOKIE));
    Viewer {
        teammate_id: token
            .and_then(|t| state.keys.verify_access_token(t).ok())
            .map(|c| c.sub),
    }
}

/// The refresh session behind an access token (JWT `sid`), for the settings
/// page's sessions list.
fn session_from_token(state: &AppState, token: Option<&str>) -> Option<ViewerSession> {
    token
        .and_then(|t| state.keys.verify_access_token(t).ok())
        .map(|c| ViewerSession(c.sid))
}

fn session_from_headers(state: &AppState, headers: &HeaderMap) -> Option<ViewerSession> {
    let bearer = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "));
    session_from_token(
        state,
        bearer.or_else(|| auth_routes::cookie(headers, auth_routes::ACCESS_COOKIE)),
    )
}

async fn graphql(
    State(state): State<AppState>,
    ext: axum::http::Extensions,
    headers: HeaderMap,
    req: GraphQLRequest,
) -> GraphQLResponse {
    let auth = access::authenticate(&state, &headers).await;
    let mut req = auth
        .apply(req.into_inner())
        // IP and user agent for audit events.
        .data(security_routes::request_meta(&ext, &headers));
    // Browser sessions also carry their session id (API tokens have none).
    if let Some(session) = session_from_headers(&state, &headers) {
        req = req.data(session);
    }
    let operation = req.operation_name.clone();
    let started = std::time::Instant::now();
    let res = state.schema.execute(req).await;
    state.ops.metrics.graphql(
        operation.as_deref(),
        res.errors.is_empty(),
        started.elapsed(),
    );
    res.into()
}

async fn subscription(
    State(state): State<AppState>,
    headers: HeaderMap,
    protocol: GraphQLProtocol,
    upgrade: WebSocketUpgrade,
) -> impl IntoResponse {
    let header_auth = access::authenticate(&state, &headers).await;
    let header_session = session_from_headers(&state, &headers);
    let schema = state.schema.clone();
    // The socket's browser session, so the socket closes when it is revoked.
    let socket_session = Arc::new(std::sync::Mutex::new(
        header_session.as_ref().map(|s| s.0.clone()),
    ));
    let (metrics, keys) = (state.ops.metrics.clone(), state.keys.clone());
    upgrade
        .protocols(ALL_WEBSOCKET_PROTOCOLS)
        .on_upgrade(move |socket| async move {
            metrics.ws_opened();
            let init_session = socket_session.clone();
            let serve = GraphQLWebSocket::new(socket, schema, protocol)
                .on_connection_init(move |payload| async move {
                    // Prefer an explicit token in `connection_init`, else the cookie.
                    let token = payload
                        .get("authorization")
                        .or_else(|| payload.get("Authorization"))
                        .and_then(|v| v.as_str())
                        .map(|v| v.trim_start_matches("Bearer ").to_owned());
                    let (auth, session) = match token {
                        Some(t) if planio_core::repo::access::is_api_token(&t) => {
                            (access::token_auth(&state, &t).await, None)
                        }
                        Some(t) => (
                            access::Auth {
                                viewer: Viewer {
                                    teammate_id: state
                                        .keys
                                        .verify_access_token(&t)
                                        .ok()
                                        .map(|c| c.sub),
                                },
                                token: None,
                            },
                            session_from_token(&state, Some(&t)),
                        ),
                        None => (header_auth, header_session),
                    };
                    *init_session.lock().unwrap_or_else(|e| e.into_inner()) =
                        session.as_ref().map(|s| s.0.clone());
                    let mut data = async_graphql::Data::default();
                    data.insert(auth.viewer);
                    if let Some(identity) = auth.token {
                        data.insert(identity);
                    }
                    if let Some(session) = session {
                        data.insert(session);
                    }
                    Ok(data)
                })
                .serve();
            let revoked = async {
                loop {
                    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                    let sid = socket_session
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .clone();
                    if sid.is_some_and(|s| keys.revocations().contains(&s)) {
                        break;
                    }
                }
            };
            tokio::select! {
                _ = serve => {}
                _ = revoked => tracing::info!("closed the socket of a revoked session"),
            }
            metrics.ws_closed();
        })
}

/// Page-request middleware:
/// - with an expired access token but a valid refresh cookie, refresh during
///   server rendering instead of flashing the login page;
/// - turn Leptos `<Redirect>`s (a `Location` header on a 200) into real 302s.
async fn page_middleware(State(state): State<AppState>, req: Request, next: Next) -> Response {
    let path = req.uri().path();
    if path.starts_with("/api/")
        || path.starts_with("/pkg/")
        || path.starts_with("/uploads/")
        || path.starts_with("/auth/sso/")
    {
        return next.run(req).await;
    }
    // MCP and OAuth endpoints (but not the consent page) are API routes too.
    let consent_page = path == "/oauth/authorize";
    if path == "/mcp"
        || path.starts_with("/.well-known/")
        || (path.starts_with("/oauth/") && !consent_page)
    {
        return next.run(req).await;
    }
    let mut res = refresh_for_pages(state, req, next).await;
    if consent_page {
        // The consent page must never be framed (clickjacking).
        let h = res.headers_mut();
        h.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
        h.insert(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static("frame-ancestors 'none'"),
        );
    }
    if res.status().is_success() && res.headers().contains_key(header::LOCATION) {
        *res.status_mut() = axum::http::StatusCode::FOUND;
        *res.body_mut() = axum::body::Body::empty();
    }
    res
}

async fn refresh_for_pages(state: AppState, mut req: Request, next: Next) -> Response {
    use auth_routes::{ACCESS_COOKIE, REFRESH_COOKIE, cookie};
    let headers = req.headers();
    let access_valid =
        cookie(headers, ACCESS_COOKIE).is_some_and(|t| state.keys.verify_access_token(t).is_ok());
    let refresh_token = cookie(headers, REFRESH_COOKIE).map(str::to_owned);
    let (false, Some(refresh_token)) = (access_valid, refresh_token) else {
        return next.run(req).await;
    };
    let Ok(tokens) = auth::refresh_session(&state.db, &state.keys, &refresh_token).await else {
        return next.run(req).await;
    };
    let request_cookie = format!(
        "{ACCESS_COOKIE}={}; {REFRESH_COOKIE}={}",
        tokens.access_token, tokens.refresh_token
    );
    if let Ok(v) = HeaderValue::from_str(&request_cookie) {
        req.headers_mut().insert(header::COOKIE, v);
    }
    let mut res = next.run(req).await;
    for c in auth_routes::cookie_values(&state, &tokens) {
        if let Ok(v) = HeaderValue::from_str(&c) {
            res.headers_mut().append(header::SET_COOKIE, v);
        }
    }
    res
}

async fn playground() -> impl IntoResponse {
    Html(
        GraphiQLSource::build()
            .endpoint("/api/graphql")
            .subscription_endpoint("/api/subscription")
            .finish(),
    )
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    dotenvy::dotenv().ok();
    // Subcommands for containers (no shell or curl in the image):
    // `planio-server healthcheck` probes /healthz, `planio-server seed` loads
    // the demo data (like the `planio-seed` binary).
    match std::env::args().nth(1).as_deref() {
        Some("healthcheck") => std::process::exit(ops::healthcheck()),
        Some("seed") => {
            let db = db::connect(&std::env::var("DATABASE_URL")?).await?;
            planio_core::seed::run(&db).await?;
            println!(
                "Seed complete. Demo login: {}",
                planio_core::seed::teammate::DEMO_EMAIL
            );
            return Ok(());
        }
        _ => {}
    }
    ops::telemetry::init();

    let database_url = std::env::var("DATABASE_URL")?;
    let secret = std::env::var("AUTH_SECRET")?;
    let db = db::connect(&database_url).await?;
    // Encryption key for secrets at rest (TOTP) and the SSO providers.
    planio_core::repo::security::crypto::install_secret(secret.as_bytes());
    let sso = planio_core::repo::security::sso::SsoConfig::install(
        planio_core::repo::security::sso::SsoConfig::from_env(),
    );
    tracing::info!(providers = sso.providers.len(), "single sign-on providers");
    // Shared by every instance on this database (LISTEN/NOTIFY).
    let bus = EventBus::connect(&db);
    let schema = build_schema(db.clone(), bus.clone());
    let production = std::env::var("APP_ENV").is_ok_and(|v| v == "production");

    let conf = get_configuration(None)?;
    let leptos_options = conf.leptos_options;
    let addr = leptos_options.site_addr;
    let routes = generate_route_list(planio_app::App);

    let state = AppState {
        db,
        schema: schema.clone(),
        bus,
        keys: Arc::new(AuthKeys::new(secret.as_bytes())?),
        secure_cookies: production,
        leptos_options: leptos_options.clone(),
        // GraphQL resolvers use the same instance (`media::global()`).
        media: media::install(Media::from_env()?),
        ops: Arc::new(ops::Ops::from_env(production)),
    };
    tracing::info!(storage = ?state.media.storage.kind(), instance = state.bus.instance_id(), "media storage ready");

    // Sweeps, purges and cleanup (advisory-locked: safe with several instances).
    ops::jobs::spawn_all(
        state.db.clone(),
        state.media.clone(),
        state.ops.metrics.clone(),
    );
    // Rules, repeating tasks and due-date triggers (safe with several instances).
    planio_core::repo::automation::worker::spawn(state.db.clone(), state.bus.clone());
    // Intake form answers mapped to custom fields.
    planio_core::repo::fields::forms::install_form_hook();
    // Webhook deliveries and the import job sweeper.
    integrations::spawn_jobs(state.db.clone(), state.bus.clone());
    notify::spawn(&state, secret.as_bytes());
    security_routes::spawn_jobs(state.db.clone(), state.media.clone());

    // MCP (`/mcp`) and its OAuth authorization server (`/.well-known/*`, `/oauth/*`).
    let mcp = planio_mcp::router(planio_mcp::McpState {
        schema: state.schema.clone(),
        db: state.db.clone(),
        bus: state.bus.clone(),
        uploads: state.media.clone(),
        keys: state.keys.clone(),
        session_viewer: {
            let st = state.clone();
            Arc::new(move |headers: &HeaderMap| viewer_from_headers(&st, headers).teammate_id)
        },
        fetch_allow_private: false,
    });

    let ssr_state = state.clone();
    let app = Router::new()
        .route("/api/graphql", get(playground).post(graphql))
        .route("/api/subscription", get(subscription))
        .route("/playground", get(playground))
        .route("/readiness_check", get(|| async { "ok" }))
        .merge(ops::router())
        .nest(
            "/api/auth",
            auth_routes::router().merge(security_routes::auth_router()),
        )
        .merge(security_routes::router())
        .merge(files::router(&state.media))
        .merge(planning::router())
        .merge(integrations::router(state.media.cfg.max_bytes))
        .merge(notify::router(secret.as_bytes()))
        .merge(mcp)
        .leptos_routes_with_context(
            &state,
            routes,
            move || {
                // Lets the app run GraphQL in-process during server rendering.
                let parts = use_context::<axum::http::request::Parts>();
                let viewer = parts
                    .map(|p| viewer_from_headers(&ssr_state, &p.headers))
                    .unwrap_or_default();
                provide_context(planio_app::api::ServerApi::new(
                    ssr_state.schema.clone(),
                    viewer,
                ));
            },
            {
                let options = leptos_options.clone();
                move || planio_app::shell(options.clone())
            },
        )
        .fallback(leptos_axum::file_and_error_handler::<AppState, _>(
            planio_app::shell,
        ))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            page_middleware,
        ))
        // gzip/brotli for HTML, CSS, JS and the wasm bundle (~6.6 MB raw).
        .layer(CompressionLayer::new())
        .layer(TraceLayer::new_for_http())
        // A panicking handler answers 500 (and is reported) instead of
        // dropping the connection.
        .layer(CatchPanicLayer::new())
        // Outermost: request id, CSRF Origin check, security headers, metrics.
        .layer(middleware::from_fn_with_state(
            state.clone(),
            ops::request_context,
        ))
        .with_state(state);

    tracing::info!("Planio listening on http://{addr}");
    let listener = tokio::net::TcpListener::bind(&addr).await?;
    axum::serve(
        listener,
        // The client address: intake forms' rate limit and audit events.
        app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown_signal())
    .await?;
    Ok(())
}

/// Ctrl-C or SIGTERM (`docker stop`, rolling deploys): stop accepting
/// connections and let in-flight requests finish.
async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut s) => {
                s.recv().await;
            }
            Err(_) => std::future::pending::<()>().await,
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! {
        _ = ctrl_c => {}
        _ = terminate => {}
    }
    tracing::info!("shutting down");
}
