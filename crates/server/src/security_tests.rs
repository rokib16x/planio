//! HTTP tests of the log-in flow with two-factor authentication, the
//! required-2FA setup, SSO against a local mock OpenID provider, and export
//! downloads. They need Postgres (`PLANIO_TEST_DATABASE_URL`); each test
//! creates a `planio_sec_*` database with the demo data.

use std::{
    io::Read,
    sync::{Arc, OnceLock},
};

use axum::{
    Json, Router,
    body::Body,
    extract::Form,
    http::{HeaderMap, Request, StatusCode, header},
    routing::{get, post},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use planio_core::{
    auth::{self, AuthKeys},
    db::Db,
    events::EventBus,
    onboarding,
    repo::{
        media::Media,
        security::{crypto, exports, sso, two_factor},
    },
    seed,
};
use serde_json::{Value, json};
use tower::ServiceExt;

use crate::{AppState, auth_routes, security_routes};

const SECRET: &[u8] = b"server-test-secret-server-test-secret!!";
const PASSWORD: &str = "correct horse battery";
const CLIENT_ID: &str = "planio-test-client";

// ---------------------------------------------------------------------------
// Mock OpenID provider (one per test process, on its own thread)
// ---------------------------------------------------------------------------

const KEY_PEM: &str = include_str!("testdata/oidc_test_key.pem");
const KEY_N: &str = include_str!("testdata/oidc_test_key.n");

fn mock_issuer() -> &'static str {
    static ISSUER: OnceLock<String> = OnceLock::new();
    ISSUER.get_or_init(|| {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            rt.block_on(async move {
                let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
                let issuer = format!("http://{}", listener.local_addr().unwrap());
                let i2 = issuer.clone();
                let app = Router::new()
                    .route(
                        "/.well-known/openid-configuration",
                        get(move || {
                            let i = i2.clone();
                            async move {
                                Json(json!({
                                    "issuer": i,
                                    "authorization_endpoint": format!("{i}/authorize"),
                                    "token_endpoint": format!("{i}/token"),
                                    "jwks_uri": format!("{i}/jwks"),
                                }))
                            }
                        }),
                    )
                    .route(
                        "/jwks",
                        get(|| async {
                            Json(json!({ "keys": [{ "kty": "RSA", "kid": "k1", "alg": "RS256", "use": "sig", "n": KEY_N.trim(), "e": "AQAB" }] }))
                        }),
                    )
                    .route("/token", post(mock_token));
                tx.send(issuer).unwrap();
                axum::serve(listener, app).await.unwrap();
            });
        });
        rx.recv().unwrap()
    })
}

/// The "authorization code" carries the claims the test wants (JSON,
/// base64url) and the PKCE challenge, which the token endpoint checks.
async fn mock_token(
    Form(form): Form<std::collections::HashMap<String, String>>,
) -> (StatusCode, Json<Value>) {
    let Some(code) = form
        .get("code")
        .and_then(|c| URL_SAFE_NO_PAD.decode(c).ok())
    else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "invalid_grant" })),
        );
    };
    let spec: Value = serde_json::from_slice(&code).unwrap();
    let verifier = form.get("code_verifier").cloned().unwrap_or_default();
    if planio_core::repo::access::oauth::pkce_s256(&verifier)
        != spec["challenge"].as_str().unwrap_or("")
        || form.get("client_id").map(String::as_str) != Some(CLIENT_ID)
    {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "invalid_grant" })),
        );
    }
    let now = chrono::Utc::now().timestamp();
    let mut claims = json!({
        "iss": mock_issuer(),
        "aud": CLIENT_ID,
        "iat": now,
        "exp": now + 300,
    });
    for (k, v) in spec["claims"].as_object().unwrap() {
        claims[k] = v.clone();
    }
    let mut h = jsonwebtoken::Header::new(jsonwebtoken::Algorithm::RS256);
    h.kid = Some("k1".into());
    let key = jsonwebtoken::EncodingKey::from_rsa_pem(KEY_PEM.as_bytes()).unwrap();
    let id_token = jsonwebtoken::encode(&h, &claims, &key).unwrap();
    (
        StatusCode::OK,
        Json(json!({ "access_token": "x", "token_type": "Bearer", "id_token": id_token })),
    )
}

fn install_globals() {
    crypto::install_secret(SECRET);
    sso::SsoConfig::install(sso::SsoConfig {
        providers: vec![sso::ProviderConfig {
            id: "oidc".into(),
            display_name: "Test IdP".into(),
            issuer: mock_issuer().to_owned(),
            client_id: CLIENT_ID.into(),
            client_secret: "s3cret".into(),
            scopes: "openid email profile".into(),
        }],
    });
}

// ---------------------------------------------------------------------------
// Harness
// ---------------------------------------------------------------------------

struct T {
    app: Router,
    db: Db,
    name: String,
    admin: String,
    media_dir: std::path::PathBuf,
    state: AppState,
}

async fn setup() -> Option<T> {
    let admin = std::env::var("PLANIO_TEST_DATABASE_URL").ok()?;
    install_globals();
    let admin = admin.trim_end_matches('/').to_owned();
    let admin_db = format!("{admin}/postgres");
    let name = format!("planio_sec_{}", planio_core::id::new_id("").to_lowercase());
    let pool = sqlx::PgPool::connect(&admin_db).await.unwrap();
    sqlx::query(sqlx::AssertSqlSafe(format!(r#"CREATE DATABASE "{name}""#)))
        .execute(&pool)
        .await
        .unwrap();
    pool.close().await;
    let db = planio_core::db::connect(&format!("{admin}/{name}"))
        .await
        .unwrap();
    seed::run(&db).await.unwrap();
    let bus = EventBus::new();
    let media_dir = std::env::temp_dir().join(format!("planio_sec_media_{name}"));
    let state = AppState {
        db: db.clone(),
        schema: planio_api::build_schema(db.clone(), bus.clone()),
        bus,
        keys: Arc::new(AuthKeys::new(SECRET).unwrap()),
        secure_cookies: false,
        media: Arc::new(Media::local(&media_dir).unwrap()),
        leptos_options: leptos::prelude::LeptosOptions::builder()
            .output_name("planio")
            .build(),
        ops: Arc::new(crate::ops::Ops::from_env(false)),
    };
    let app = Router::new()
        .nest(
            "/api/auth",
            auth_routes::router().merge(security_routes::auth_router()),
        )
        .merge(security_routes::router())
        .with_state(state.clone());
    Some(T {
        app,
        db,
        name,
        admin: admin_db,
        media_dir,
        state,
    })
}

impl T {
    async fn teardown(self) {
        self.db.close().await;
        let pool = sqlx::PgPool::connect(&self.admin).await.unwrap();
        let _ = sqlx::query(sqlx::AssertSqlSafe(format!(
            r#"DROP DATABASE IF EXISTS "{}" WITH (FORCE)"#,
            self.name
        )))
        .execute(&pool)
        .await;
        let _ = std::fs::remove_dir_all(&self.media_dir);
    }

    async fn call(
        &self,
        method: &str,
        uri: &str,
        cookies: &[(String, String)],
        body: Option<(&str, String)>,
    ) -> (StatusCode, HeaderMap, Vec<u8>) {
        let mut b = Request::builder().method(method).uri(uri);
        if !cookies.is_empty() {
            b = b.header(
                header::COOKIE,
                cookies
                    .iter()
                    .map(|(k, v)| format!("{k}={v}"))
                    .collect::<Vec<_>>()
                    .join("; "),
            );
        }
        let req = match body {
            Some((ct, body)) => b.header(header::CONTENT_TYPE, ct).body(Body::from(body)),
            None => b.body(Body::empty()),
        }
        .unwrap();
        let res = self.app.clone().oneshot(req).await.unwrap();
        let status = res.status();
        let headers = res.headers().clone();
        let bytes = axum::body::to_bytes(res.into_body(), 1 << 30)
            .await
            .unwrap();
        (status, headers, bytes.to_vec())
    }

    async fn json(
        &self,
        uri: &str,
        cookies: &[(String, String)],
        body: Value,
    ) -> (StatusCode, HeaderMap, Value) {
        let (s, h, b) = self
            .call(
                "POST",
                uri,
                cookies,
                Some(("application/json", body.to_string())),
            )
            .await;
        (s, h, serde_json::from_slice(&b).unwrap_or(Value::Null))
    }

    async fn user(&self, email: &str) -> String {
        let id = planio_core::id::new_id("0AC");
        sqlx::query("INSERT INTO teammates (id, name, email, image, password_hash) VALUES ($1, 'User', $2, '', $3)")
            .bind(&id)
            .bind(email)
            .bind(auth::hash_password(PASSWORD).unwrap())
            .execute(&self.db)
            .await
            .unwrap();
        onboarding::provision_teammate(&self.db, &id, "User")
            .await
            .unwrap();
        id
    }

    async fn enable_2fa(&self, teammate: &str) -> (Vec<u8>, Vec<String>) {
        let e = two_factor::begin_enrollment(&self.db, teammate)
            .await
            .unwrap();
        let secret = two_factor::decode_base32(&e.secret).unwrap();
        let now = chrono::Utc::now().timestamp() as u64;
        let codes =
            two_factor::confirm_enrollment(&self.db, teammate, &two_factor::code_at(&secret, now))
                .await
                .unwrap();
        (secret, codes)
    }

    async fn audit_count(&self, action: &str) -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM audit_events WHERE action = $1")
            .bind(action)
            .fetch_one(&self.db)
            .await
            .unwrap()
    }
}

/// `name=value` pairs of the `Set-Cookie` headers (empty values = cleared).
fn set_cookies(h: &HeaderMap) -> Vec<(String, String)> {
    h.get_all(header::SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .filter_map(|v| v.split(';').next())
        .filter_map(|kv| kv.split_once('='))
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect()
}

fn cookie(h: &HeaderMap, name: &str) -> Option<String> {
    set_cookies(h)
        .into_iter()
        .find(|(k, v)| k == name && !v.is_empty())
        .map(|(_, v)| v)
}

fn location(h: &HeaderMap) -> String {
    h.get(header::LOCATION)
        .unwrap()
        .to_str()
        .unwrap()
        .to_owned()
}

fn login_body(email: &str) -> Value {
    json!({ "email": email, "password": PASSWORD })
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[tokio::test]
async fn two_factor_login_flow() {
    let Some(t) = setup().await else { return };
    let email = "twofa@example.com";
    let me = t.user(email).await;

    // Without 2FA: a session right away.
    let (s, h, b) = t.json("/api/auth/login", &[], login_body(email)).await;
    assert_eq!(s, StatusCode::OK);
    assert!(b["accessToken"].is_string());
    assert!(cookie(&h, auth_routes::ACCESS_COOKIE).is_some());

    let (secret, codes) = t.enable_2fa(&me).await;
    let now = chrono::Utc::now().timestamp() as u64;

    // With 2FA: a pending state, no session.
    let (s, h, b) = t.json("/api/auth/login", &[], login_body(email)).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(b["twoFactorRequired"], true);
    assert_eq!(b["purpose"], "two_factor");
    assert!(b.get("accessToken").is_none());
    assert!(cookie(&h, auth_routes::ACCESS_COOKIE).is_none());
    let pending = cookie(&h, security_routes::PENDING_COOKIE).unwrap();
    let challenge = b["challenge"].as_str().unwrap().to_owned();
    assert_eq!(pending, challenge);
    // The pending state is not an access token.
    assert!(t.state.keys.verify_access_token(&pending).is_err());

    let jar = vec![(security_routes::PENDING_COOKIE.to_owned(), pending.clone())];
    // Wrong code; the enrollment's code (same time step, replay); no state.
    let (s, _, _) = t
        .json("/api/auth/login/2fa", &jar, json!({ "code": "000000" }))
        .await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    let (s, _, _) = t
        .json(
            "/api/auth/login/2fa",
            &jar,
            json!({ "code": two_factor::code_at(&secret, now) }),
        )
        .await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "a code can't be used twice");
    let (s, _, _) = t
        .json(
            "/api/auth/login/2fa",
            &[],
            json!({ "code": two_factor::code_at(&secret, now + 30) }),
        )
        .await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    // The next step's code works (via the JSON `challenge` too).
    let (s, h, b) = t
        .json(
            "/api/auth/login/2fa",
            &[],
            json!({ "code": two_factor::code_at(&secret, now + 30), "challenge": challenge }),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{b}");
    assert!(b["accessToken"].is_string());
    assert!(cookie(&h, auth_routes::REFRESH_COOKIE).is_some());
    assert!(
        set_cookies(&h)
            .iter()
            .any(|(k, v)| k == security_routes::PENDING_COOKIE && v.is_empty())
    );
    assert!(cookie(&h, security_routes::TRUSTED_DEVICE_COOKIE).is_none());

    // A recovery code, remembering the device (form post, no JS).
    let (s, h, _) = t
        .call(
            "POST",
            "/api/auth/login?next=/inbox",
            &[],
            Some((
                "application/x-www-form-urlencoded",
                format!("email={email}&password=correct+horse+battery"),
            )),
        )
        .await;
    assert_eq!(s, StatusCode::SEE_OTHER);
    assert_eq!(location(&h), "/login/2fa?next=/inbox");
    let jar = vec![(
        security_routes::PENDING_COOKIE.to_owned(),
        cookie(&h, security_routes::PENDING_COOKIE).unwrap(),
    )];
    let (s, h, _) = t
        .call(
            "POST",
            "/api/auth/login/2fa?next=/inbox",
            &jar,
            Some((
                "application/x-www-form-urlencoded",
                format!("code={}&remember=on", codes[0]),
            )),
        )
        .await;
    assert_eq!(s, StatusCode::SEE_OTHER);
    assert_eq!(location(&h), "/inbox");
    assert!(cookie(&h, auth_routes::ACCESS_COOKIE).is_some());
    let device = cookie(&h, security_routes::TRUSTED_DEVICE_COOKIE).unwrap();
    assert_eq!(t.audit_count("two_factor.recovery_code_used").await, 1);

    // The remembered device skips the second step.
    let jar = vec![(
        security_routes::TRUSTED_DEVICE_COOKIE.to_owned(),
        device.clone(),
    )];
    let (s, _, b) = t.json("/api/auth/login", &jar, login_body(email)).await;
    assert_eq!(s, StatusCode::OK);
    assert!(b["accessToken"].is_string(), "{b}");
    // ...but not for someone else.
    let other = t.user("other2fa@example.com").await;
    t.enable_2fa(&other).await;
    let (_, _, b) = t
        .json("/api/auth/login", &jar, login_body("other2fa@example.com"))
        .await;
    assert_eq!(b["twoFactorRequired"], true);

    // A used recovery code doesn't work again; wrong codes are rate limited.
    let (_, h, _) = t.json("/api/auth/login", &[], login_body(email)).await;
    let jar = vec![(
        security_routes::PENDING_COOKIE.to_owned(),
        cookie(&h, security_routes::PENDING_COOKIE).unwrap(),
    )];
    let (s, _, _) = t
        .json("/api/auth/login/2fa", &jar, json!({ "code": codes[0] }))
        .await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    for _ in 0..4 {
        t.json("/api/auth/login/2fa", &jar, json!({ "code": "999999" }))
            .await;
    }
    let (s, _, _) = t
        .json("/api/auth/login/2fa", &jar, json!({ "code": codes[1] }))
        .await;
    assert_eq!(s, StatusCode::TOO_MANY_REQUESTS);

    // Audited: log-ins with their method, failed codes, failed passwords.
    assert!(t.audit_count("auth.login").await >= 4);
    assert!(t.audit_count("auth.two_factor_failed").await >= 3);
    t.json(
        "/api/auth/login",
        &[],
        json!({ "email": email, "password": "wrong password" }),
    )
    .await;
    assert_eq!(t.audit_count("auth.login_failed").await, 1);
    t.teardown().await;
}

#[tokio::test]
async fn required_two_factor_setup() {
    let Some(t) = setup().await else { return };
    let email = "member@example.com";
    let me = t.user(email).await;
    let ws: String = sqlx::query_scalar("SELECT id FROM workspaces WHERE name = $1")
        .bind(seed::workspace::MY_WORKSPACE)
        .fetch_one(&t.db)
        .await
        .unwrap();
    onboarding::join_workspace(&t.db, &me, &ws).await.unwrap();
    let demo: String = sqlx::query_scalar("SELECT id FROM teammates WHERE email = $1")
        .bind(seed::teammate::DEMO_EMAIL)
        .fetch_one(&t.db)
        .await
        .unwrap();
    // A session from before the policy.
    let (_, h, _) = t.json("/api/auth/login", &[], login_body(email)).await;
    let refresh = cookie(&h, auth_routes::REFRESH_COOKIE).unwrap();

    planio_core::repo::security::policy::update(
        &t.db,
        &demo,
        &ws,
        planio_core::repo::security::policy::PolicyInput {
            require_two_factor: Some(true),
            two_factor_grace_days: Some(7),
            sso_domains: None,
        },
    )
    .await
    .unwrap();
    // During the grace period: setup offered, can be skipped.
    let (_, h, b) = t.json("/api/auth/login", &[], login_body(email)).await;
    assert_eq!(b["purpose"], "two_factor_setup");
    assert_eq!(b["canSkip"], true);
    let jar = vec![(
        security_routes::PENDING_COOKIE.to_owned(),
        cookie(&h, security_routes::PENDING_COOKIE).unwrap(),
    )];
    let (s, h, _) = t
        .call(
            "POST",
            "/api/auth/login/2fa/skip",
            &jar,
            Some(("application/json", "{}".into())),
        )
        .await;
    assert_eq!(s, StatusCode::OK);
    assert!(cookie(&h, auth_routes::ACCESS_COOKIE).is_some());
    // Refresh still works in the grace period.
    let rjar = vec![(auth_routes::REFRESH_COOKIE.to_owned(), refresh.clone())];
    let (s, _, _) = t.call("POST", "/api/auth/refresh", &rjar, None).await;
    assert_eq!(s, StatusCode::OK);

    // Grace over: no skipping, no refresh; setting it up signs in.
    sqlx::query("UPDATE workspace_security_policies SET two_factor_grace_days = 0")
        .execute(&t.db)
        .await
        .unwrap();
    let (s, _, _) = t.call("POST", "/api/auth/refresh", &rjar, None).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    let (_, h, b) = t.json("/api/auth/login", &[], login_body(email)).await;
    assert_eq!(b["canSkip"], false);
    let jar = vec![(
        security_routes::PENDING_COOKIE.to_owned(),
        cookie(&h, security_routes::PENDING_COOKIE).unwrap(),
    )];
    let (s, _, _) = t
        .call(
            "POST",
            "/api/auth/login/2fa/skip",
            &jar,
            Some(("application/json", "{}".into())),
        )
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, _, b) = t.call("GET", "/api/auth/login/2fa/setup", &jar, None).await;
    assert_eq!(s, StatusCode::OK);
    let info: Value = serde_json::from_slice(&b).unwrap();
    assert!(info["qrSvg"].as_str().unwrap().contains("<svg"));
    // Reloading the page keeps the same secret.
    let (_, _, b2) = t.call("GET", "/api/auth/login/2fa/setup", &jar, None).await;
    let info2: Value = serde_json::from_slice(&b2).unwrap();
    assert_eq!(info["secret"], info2["secret"]);
    let secret = two_factor::decode_base32(info["secret"].as_str().unwrap()).unwrap();
    let code = two_factor::code_at(&secret, chrono::Utc::now().timestamp() as u64);
    let (s, h, b) = t
        .json("/api/auth/login/2fa", &jar, json!({ "code": code }))
        .await;
    assert_eq!(s, StatusCode::OK, "{b}");
    assert_eq!(b["recoveryCodes"].as_array().unwrap().len(), 10);
    assert!(cookie(&h, auth_routes::ACCESS_COOKIE).is_some());
    assert!(two_factor::is_enabled(&t.db, &me).await.unwrap());
    t.teardown().await;
}

/// Start an SSO sign-in; returns (state, nonce, code_challenge, browser cookie).
async fn sso_start(
    t: &T,
    jar: &[(String, String)],
    link: bool,
) -> (String, String, String, String) {
    let (s, h, _) = if link {
        t.call(
            "POST",
            "/auth/sso/oidc/start",
            jar,
            Some(("application/x-www-form-urlencoded", "link=1".into())),
        )
        .await
    } else {
        t.call("GET", "/auth/sso/oidc/start?next=/inbox", jar, None)
            .await
    };
    assert_eq!(s, StatusCode::SEE_OTHER);
    let url = url::Url::parse(&location(&h)).unwrap();
    assert!(
        url.as_str()
            .starts_with(&format!("{}/authorize?", mock_issuer()))
    );
    let q: std::collections::HashMap<String, String> = url.query_pairs().into_owned().collect();
    assert_eq!(q["code_challenge_method"], "S256");
    assert_eq!(q["client_id"], CLIENT_ID);
    assert!(q["redirect_uri"].ends_with("/auth/sso/oidc/callback"));
    (
        q["state"].clone(),
        q["nonce"].clone(),
        q["code_challenge"].clone(),
        cookie(&h, security_routes::SSO_STATE_COOKIE).unwrap(),
    )
}

fn mock_code(challenge: &str, claims: Value) -> String {
    URL_SAFE_NO_PAD.encode(json!({ "challenge": challenge, "claims": claims }).to_string())
}

async fn sso_finish(
    t: &T,
    state: &str,
    code: &str,
    browser: Option<&str>,
) -> (StatusCode, HeaderMap) {
    let jar: Vec<(String, String)> = browser
        .map(|b| vec![(security_routes::SSO_STATE_COOKIE.to_owned(), b.to_owned())])
        .unwrap_or_default();
    let (s, h, _) = t
        .call(
            "GET",
            &format!("/auth/sso/oidc/callback?state={state}&code={code}"),
            &jar,
            None,
        )
        .await;
    (s, h)
}

#[tokio::test]
async fn sso_sign_in_linking_and_policy() {
    let Some(t) = setup().await else { return };
    sso::clear_cache();

    // A new account: created, signed in, sent to `next`.
    let (st, nonce, ch, b) = sso_start(&t, &[], false).await;
    let code = mock_code(
        &ch,
        json!({ "sub": "sub-new", "email": "New.Person@corp.test", "email_verified": true, "name": "New Person", "nonce": nonce }),
    );
    let (s, h) = sso_finish(&t, &st, &code, Some(&b)).await;
    assert_eq!(s, StatusCode::SEE_OTHER);
    assert_eq!(location(&h), "/inbox");
    assert!(cookie(&h, auth_routes::ACCESS_COOKIE).is_some());
    let (id, pw): (String, Option<String>) = sqlx::query_as(
        "SELECT id, password_hash FROM teammates WHERE email = 'new.person@corp.test'",
    )
    .fetch_one(&t.db)
    .await
    .unwrap();
    assert!(pw.is_none());
    let ws: i64 =
        sqlx::query_scalar("SELECT count(*) FROM workspace_teammates WHERE teammate_id = $1")
            .bind(&id)
            .fetch_one(&t.db)
            .await
            .unwrap();
    assert_eq!(ws, 1, "onboarding ran");
    // The state is single-use.
    let (_, h) = sso_finish(&t, &st, &code, Some(&b)).await;
    assert!(location(&h).starts_with("/login?error="));

    // Signing in again finds the identity.
    let (st, nonce, ch, b) = sso_start(&t, &[], false).await;
    let code = mock_code(
        &ch,
        json!({ "sub": "sub-new", "email": "new.person@corp.test", "email_verified": true, "nonce": nonce }),
    );
    let (_, h) = sso_finish(&t, &st, &code, Some(&b)).await;
    assert_eq!(location(&h), "/inbox");

    // Refused: unknown state, other browser, wrong nonce, unverified email,
    // existing password account (must log in and link).
    let (_, nonce, ch, b) = sso_start(&t, &[], false).await;
    let ok = json!({ "sub": "s2", "email": "x@corp.test", "email_verified": true, "nonce": nonce });
    let (_, h) = sso_finish(&t, "bogus", &mock_code(&ch, ok.clone()), Some(&b)).await;
    assert!(location(&h).starts_with("/login?error="));
    let (st, nonce, ch, _b) = sso_start(&t, &[], false).await;
    let (_, h) = sso_finish(
        &t,
        &st,
        &mock_code(
            &ch,
            json!({ "sub": "s2", "email": "x@corp.test", "email_verified": true, "nonce": nonce }),
        ),
        None,
    )
    .await;
    assert!(
        location(&h).contains("another+browser") || location(&h).contains("another%20browser"),
        "{}",
        location(&h)
    );
    let (st, _, ch, b) = sso_start(&t, &[], false).await;
    let (_, h) = sso_finish(&t, &st, &mock_code(&ch, json!({ "sub": "s2", "email": "x@corp.test", "email_verified": true, "nonce": "forged" })), Some(&b)).await;
    assert!(location(&h).starts_with("/login?error="));
    assert!(cookie(&h, auth_routes::ACCESS_COOKIE).is_none());
    let (st, nonce, ch, b) = sso_start(&t, &[], false).await;
    let (_, h) = sso_finish(
        &t,
        &st,
        &mock_code(
            &ch,
            json!({ "sub": "s3", "email": "y@corp.test", "email_verified": false, "nonce": nonce }),
        ),
        Some(&b),
    )
    .await;
    assert!(location(&h).contains("confirm"), "{}", location(&h));
    let pw_user = t.user("pw@corp.test").await;
    let (st, nonce, ch, b) = sso_start(&t, &[], false).await;
    let (_, h) = sso_finish(
        &t,
        &st,
        &mock_code(
            &ch,
            json!({ "sub": "s4", "email": "pw@corp.test", "email_verified": true, "nonce": nonce }),
        ),
        Some(&b),
    )
    .await;
    assert!(location(&h).contains("password"), "{}", location(&h));
    let linked: i64 =
        sqlx::query_scalar("SELECT count(*) FROM sso_identities WHERE teammate_id = $1")
            .bind(&pw_user)
            .fetch_one(&t.db)
            .await
            .unwrap();
    assert_eq!(linked, 0);
    assert!(t.audit_count("sso.login_failed").await >= 5);

    // Linking from Settings (signed in, POST): then SSO signs in that account.
    let (_, h, _) = t
        .json("/api/auth/login", &[], login_body("pw@corp.test"))
        .await;
    let access = cookie(&h, auth_routes::ACCESS_COOKIE).unwrap();
    let (s, h, _) = t
        .call(
            "POST",
            "/auth/sso/oidc/start",
            &[],
            Some(("application/x-www-form-urlencoded", "link=1".into())),
        )
        .await;
    assert!(
        location(&h).starts_with("/login?error="),
        "linking needs a session ({s})"
    );
    let (st, nonce, ch, b) =
        sso_start(&t, &[(auth_routes::ACCESS_COOKIE.to_owned(), access)], true).await;
    let (_, h) = sso_finish(
        &t,
        &st,
        &mock_code(
            &ch,
            json!({ "sub": "s4", "email": "pw@corp.test", "email_verified": true, "nonce": nonce }),
        ),
        Some(&b),
    )
    .await;
    assert_eq!(location(&h), "/settings/account?linked=oidc");
    assert_eq!(t.audit_count("sso.linked").await, 2);
    let (st, nonce, ch, b) = sso_start(&t, &[], false).await;
    let (_, h) = sso_finish(
        &t,
        &st,
        &mock_code(
            &ch,
            json!({ "sub": "s4", "email": "pw@corp.test", "email_verified": true, "nonce": nonce }),
        ),
        Some(&b),
    )
    .await;
    assert_eq!(location(&h), "/inbox");

    // Domain policy: an admin with a corp.test address requires SSO for it;
    // password log-in is refused for members with that domain.
    let corp_ws = onboarding::provision_teammate(&t.db, &pw_user, "Corp")
        .await
        .unwrap();
    let member = t.user("member@corp.test").await;
    onboarding::join_workspace(&t.db, &member, &corp_ws)
        .await
        .unwrap();
    let outsider_domain = planio_core::repo::security::policy::update(
        &t.db,
        &pw_user,
        &corp_ws,
        planio_core::repo::security::policy::PolicyInput {
            sso_domains: Some(vec!["gmail.com".into()]),
            ..Default::default()
        },
    )
    .await;
    assert!(outsider_domain.is_err(), "only the admin's own domain");
    planio_core::repo::security::policy::update(
        &t.db,
        &pw_user,
        &corp_ws,
        planio_core::repo::security::policy::PolicyInput {
            sso_domains: Some(vec!["@Corp.Test".into()]),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let (s, _, b) = t
        .json("/api/auth/login", &[], login_body("member@corp.test"))
        .await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    assert!(
        b["error"].as_str().unwrap().contains("single sign-on"),
        "{b}"
    );
    // Other domains are unaffected.
    let plain = t.user("plain@example.com").await;
    onboarding::join_workspace(&t.db, &plain, &corp_ws)
        .await
        .unwrap();
    let (s, _, _) = t
        .json("/api/auth/login", &[], login_body("plain@example.com"))
        .await;
    assert_eq!(s, StatusCode::OK);
    t.teardown().await;
}

#[tokio::test]
async fn export_download_route() {
    let Some(t) = setup().await else { return };
    let demo: String = sqlx::query_scalar("SELECT id FROM teammates WHERE email = $1")
        .bind(seed::teammate::DEMO_EMAIL)
        .fetch_one(&t.db)
        .await
        .unwrap();
    let ws: String = sqlx::query_scalar("SELECT id FROM workspaces WHERE name = $1")
        .bind(seed::workspace::MY_WORKSPACE)
        .fetch_one(&t.db)
        .await
        .unwrap();
    let e = exports::request_workspace_export(&t.db, &demo, &ws)
        .await
        .unwrap();
    exports::run_pending(&t.db, &t.state.media).await.unwrap();
    let uri = format!("/api/exports/{}/download", e.id);
    let (s, _, _) = t.call("GET", &uri, &[], None).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    let tokens = auth::create_session(&t.db, &t.state.keys, &demo, None)
        .await
        .unwrap();
    let jar = vec![(auth_routes::ACCESS_COOKIE.to_owned(), tokens.access_token)];
    let (s, h, body) = t.call("GET", &uri, &jar, None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(h[header::CONTENT_TYPE].to_str().unwrap(), "application/zip");
    assert!(
        h[header::CONTENT_DISPOSITION]
            .to_str()
            .unwrap()
            .starts_with("attachment; filename=\"planio-my-workspace-")
    );
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(body)).unwrap();
    let mut manifest = String::new();
    z.by_name("manifest.json")
        .unwrap()
        .read_to_string(&mut manifest)
        .unwrap();
    assert!(manifest.contains("planio-export"));
    assert_eq!(t.audit_count("export.downloaded").await, 1);
    // Someone else: not found.
    let other = t.user("someone@example.com").await;
    let tokens = auth::create_session(&t.db, &t.state.keys, &other, None)
        .await
        .unwrap();
    let jar = vec![(auth_routes::ACCESS_COOKIE.to_owned(), tokens.access_token)];
    let (s, _, _) = t.call("GET", &uri, &jar, None).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    t.teardown().await;
}
