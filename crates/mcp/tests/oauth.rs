//! OAuth 2.1 authorization server over HTTP: metadata, dynamic client
//! registration, authorization code + PKCE (success and failures), redirect
//! URI checks, refresh token rotation and reuse detection, revocation, and
//! using the issued access token at `/mcp`.

mod common;

use common::App;
use planio_core::repo::access::pkce_s256;
use serde_json::{Value, json};

const REDIRECT: &str = "https://claude.ai/api/mcp/auth_callback";
const VERIFIER: &str = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk-planio-test";

impl App {
    async fn register(&self, body: Value) -> (u16, Value) {
        let res = self
            .http
            .post(format!("{}/oauth/register", self.base))
            .header("Content-Type", "application/json")
            .body(body.to_string())
            .send()
            .await
            .unwrap();
        (
            res.status().as_u16(),
            res.json().await.unwrap_or(Value::Null),
        )
    }

    /// Post the consent form as a signed-in browser; returns status and Location.
    async fn decide(
        &self,
        cookie: Option<&str>,
        form: &[(&str, &str)],
        origin: Option<&str>,
    ) -> (u16, String) {
        let mut req = self
            .http
            .post(format!("{}/oauth/authorize/decision", self.base))
            .header("Content-Type", "application/x-www-form-urlencoded")
            .body(serde_urlencoded::to_string(form).unwrap());
        if let Some(c) = cookie {
            req = req.header("Cookie", c);
        }
        if let Some(o) = origin {
            req = req.header("Origin", o);
        }
        let res = req.send().await.unwrap();
        let location = res
            .headers()
            .get("location")
            .map(|v| v.to_str().unwrap().to_owned())
            .unwrap_or_default();
        (res.status().as_u16(), location)
    }

    async fn token_request(&self, form: &[(&str, &str)]) -> (u16, Value) {
        let res = self
            .http
            .post(format!("{}/oauth/token", self.base))
            .header("Content-Type", "application/x-www-form-urlencoded")
            .body(serde_urlencoded::to_string(form).unwrap())
            .send()
            .await
            .unwrap();
        let status = res.status().as_u16();
        assert_eq!(res.headers()["cache-control"], "no-store");
        (status, res.json().await.unwrap())
    }

    async fn public_client(&self) -> String {
        let (status, body) = self
            .register(json!({
                "client_name": "Claude",
                "redirect_uris": [REDIRECT],
                "token_endpoint_auth_method": "none",
                "grant_types": ["authorization_code", "refresh_token"],
                "response_types": ["code"],
            }))
            .await;
        assert_eq!(status, 201, "{body}");
        assert!(body.get("client_secret").is_none());
        body["client_id"].as_str().unwrap().to_owned()
    }

    /// Approve a request for `client_id` and return the code.
    async fn authorize(&self, client_id: &str, cookie: &str, scope: &str) -> String {
        let challenge = pkce_s256(VERIFIER);
        let (status, location) = self
            .decide(
                Some(cookie),
                &[
                    ("client_id", client_id),
                    ("redirect_uri", REDIRECT),
                    ("response_type", "code"),
                    ("scope", scope),
                    ("state", "xyz"),
                    ("code_challenge", &challenge),
                    ("code_challenge_method", "S256"),
                    ("resource", &format!("{}/mcp", self.base)),
                    ("decision", "allow"),
                ],
                Some(&self.base),
            )
            .await;
        assert_eq!(status, 303, "{location}");
        assert!(
            location.starts_with(&format!("{REDIRECT}?code=plnio_oac_")),
            "{location}"
        );
        assert!(location.contains("&state=xyz"), "{location}");
        assert!(location.contains("&iss="), "{location}");
        let query = location.split_once('?').unwrap().1;
        let params: Vec<(String, String)> = serde_urlencoded::from_str(query).unwrap();
        params.into_iter().find(|(k, _)| k == "code").unwrap().1
    }

    async fn exchange(
        &self,
        client_id: &str,
        code: &str,
        verifier: &str,
        redirect: &str,
    ) -> (u16, Value) {
        self.token_request(&[
            ("grant_type", "authorization_code"),
            ("client_id", client_id),
            ("code", code),
            ("code_verifier", verifier),
            ("redirect_uri", redirect),
        ])
        .await
    }
}

#[tokio::test]
async fn metadata_and_registration() {
    let Some(app) = App::start(false).await else {
        return;
    };
    let meta: Value = app
        .http
        .get(format!(
            "{}/.well-known/oauth-authorization-server",
            app.base
        ))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(meta["issuer"], app.base);
    assert_eq!(
        meta["authorization_endpoint"],
        format!("{}/oauth/authorize", app.base)
    );
    assert_eq!(meta["token_endpoint"], format!("{}/oauth/token", app.base));
    assert_eq!(
        meta["registration_endpoint"],
        format!("{}/oauth/register", app.base)
    );
    assert_eq!(
        meta["revocation_endpoint"],
        format!("{}/oauth/revoke", app.base)
    );
    assert_eq!(meta["code_challenge_methods_supported"], json!(["S256"]));
    let prm: Value = app
        .http
        .get(format!(
            "{}/.well-known/oauth-protected-resource/mcp",
            app.base
        ))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(prm["resource"], format!("{}/mcp", app.base));

    app.public_client().await;
    // Confidential clients get a secret.
    let (status, body) = app
        .register(json!({ "redirect_uris": [REDIRECT], "token_endpoint_auth_method": "client_secret_post" }))
        .await;
    assert_eq!(status, 201);
    assert!(
        body["client_secret"]
            .as_str()
            .unwrap()
            .starts_with("plnio_ocs_")
    );
    // Bad redirect URIs and metadata are refused.
    for (body, error) in [
        (
            json!({ "redirect_uris": ["http://evil.test/cb"] }),
            "invalid_redirect_uri",
        ),
        (
            json!({ "redirect_uris": ["https://x.test/cb#f"] }),
            "invalid_redirect_uri",
        ),
        (json!({ "redirect_uris": [] }), "invalid_redirect_uri"),
        (
            json!({ "redirect_uris": [REDIRECT], "grant_types": ["password"] }),
            "invalid_client_metadata",
        ),
        (
            json!({ "redirect_uris": [REDIRECT], "token_endpoint_auth_method": "private_key_jwt" }),
            "invalid_client_metadata",
        ),
    ] {
        let (status, res) = app.register(body.clone()).await;
        assert_eq!(status, 400, "{body}");
        assert_eq!(res["error"], error, "{body}");
    }
    // Loopback http redirects (native apps) are fine.
    let (status, _) = app
        .register(json!({ "redirect_uris": ["http://localhost:33418/callback"] }))
        .await;
    assert_eq!(status, 201);
    app.stop().await;
}

#[tokio::test]
async fn pkce_flow_refresh_rotation_and_revocation() {
    let Some(app) = App::start(false).await else {
        return;
    };
    let client = app.public_client().await;
    let cookie = app.session_cookie(&app.demo).await;

    let code = app.authorize(&client, &cookie, "read write").await;
    // Wrong verifier → invalid_grant, and the code is still unused after a failed check.
    let (status, err) = app
        .exchange(&client, &code, &format!("{VERIFIER}-wrong"), REDIRECT)
        .await;
    assert_eq!(
        (status, err["error"].as_str()),
        (400, Some("invalid_grant"))
    );
    // Wrong redirect_uri → invalid_grant.
    let (status, err) = app
        .exchange(&client, &code, VERIFIER, "https://claude.ai/other")
        .await;
    assert_eq!(
        (status, err["error"].as_str()),
        (400, Some("invalid_grant"))
    );
    // Another client can't redeem it.
    let other = app.public_client().await;
    let (status, _) = app.exchange(&other, &code, VERIFIER, REDIRECT).await;
    assert_eq!(status, 400);

    let (status, tokens) = app.exchange(&client, &code, VERIFIER, REDIRECT).await;
    assert_eq!(status, 200, "{tokens}");
    assert_eq!(tokens["token_type"], "Bearer");
    assert_eq!(tokens["scope"], "read write");
    let access = tokens["access_token"].as_str().unwrap().to_owned();
    let refresh = tokens["refresh_token"].as_str().unwrap().to_owned();
    assert!(access.starts_with("plnio_oat_") && refresh.starts_with("plnio_ort_"));

    // Codes are single use: a replay fails and revokes what it issued.
    let (status, _) = app.exchange(&client, &code, VERIFIER, REDIRECT).await;
    assert_eq!(status, 400);
    let (status, _, _) = app.rpc(Some(&access), "tools/list", json!({})).await;
    assert_eq!(status, 401, "replayed code revokes the grant");

    // Start over: a fresh authorization.
    let code = app.authorize(&client, &cookie, "read write").await;
    let (_, tokens) = app.exchange(&client, &code, VERIFIER, REDIRECT).await;
    let access = tokens["access_token"].as_str().unwrap().to_owned();
    let refresh = tokens["refresh_token"].as_str().unwrap().to_owned();

    // The access token works at /mcp and acts as the teammate.
    let me = app.ok(&access, "whoami", json!({})).await;
    assert_eq!(me["teammate"]["id"], app.demo);
    let created = app
        .ok(
            &access,
            "create_task",
            json!({ "workspace_id": app.ws, "name": "via OAuth" }),
        )
        .await;
    assert_eq!(created["createdBy"]["id"], app.demo);

    // Refresh rotates the refresh token.
    let (status, rotated) = app
        .token_request(&[
            ("grant_type", "refresh_token"),
            ("client_id", &client),
            ("refresh_token", &refresh),
        ])
        .await;
    assert_eq!(status, 200, "{rotated}");
    let refresh2 = rotated["refresh_token"].as_str().unwrap().to_owned();
    let access2 = rotated["access_token"].as_str().unwrap().to_owned();
    assert_ne!(refresh2, refresh);
    let (status, _, _) = app.rpc(Some(&access2), "tools/list", json!({})).await;
    assert_eq!(status, 200);
    // Narrowing the scope on refresh works; widening doesn't.
    let (status, narrowed) = app
        .token_request(&[
            ("grant_type", "refresh_token"),
            ("client_id", &client),
            ("refresh_token", &refresh2),
            ("scope", "read"),
        ])
        .await;
    assert_eq!(status, 200, "{narrowed}");
    assert_eq!(narrowed["scope"], "read");
    let refresh3 = narrowed["refresh_token"].as_str().unwrap().to_owned();
    let (_, _, listed) = app
        .rpc(
            Some(narrowed["access_token"].as_str().unwrap()),
            "tools/list",
            json!({}),
        )
        .await;
    assert!(
        !listed.to_string().contains("\"create_task\""),
        "read scope hides write tools"
    );
    let (status, err) = app
        .token_request(&[
            ("grant_type", "refresh_token"),
            ("client_id", &client),
            ("refresh_token", &refresh3),
            ("scope", "read write"),
        ])
        .await;
    assert_eq!(
        (status, err["error"].as_str()),
        (400, Some("invalid_scope"))
    );

    // Reusing a rotated refresh token revokes the whole grant.
    let (status, err) = app
        .token_request(&[
            ("grant_type", "refresh_token"),
            ("client_id", &client),
            ("refresh_token", &refresh),
        ])
        .await;
    assert_eq!(
        (status, err["error"].as_str()),
        (400, Some("invalid_grant"))
    );
    let (status, _) = app
        .token_request(&[
            ("grant_type", "refresh_token"),
            ("client_id", &client),
            ("refresh_token", &refresh3),
        ])
        .await;
    assert_eq!(status, 400, "the grant is revoked");
    let (status, _, _) = app.rpc(Some(&access2), "tools/list", json!({})).await;
    assert_eq!(status, 401);

    // Revocation endpoint: revoking an access token stops it at once.
    let code = app.authorize(&client, &cookie, "read").await;
    let (_, tokens) = app.exchange(&client, &code, VERIFIER, REDIRECT).await;
    let access = tokens["access_token"].as_str().unwrap().to_owned();
    let refresh = tokens["refresh_token"].as_str().unwrap().to_owned();
    let revoke = |token: String, client: String| {
        let http = app.http.clone();
        let url = format!("{}/oauth/revoke", app.base);
        async move {
            http.post(url)
                .header("Content-Type", "application/x-www-form-urlencoded")
                .body(
                    serde_urlencoded::to_string([
                        ("token", token.as_str()),
                        ("client_id", client.as_str()),
                    ])
                    .unwrap(),
                )
                .send()
                .await
                .unwrap()
                .status()
                .as_u16()
        }
    };
    assert_eq!(revoke(access.clone(), client.clone()).await, 200);
    let (status, _, _) = app.rpc(Some(&access), "tools/list", json!({})).await;
    assert_eq!(status, 401);
    // Revoking the refresh token ends the grant (refresh fails); unknown tokens are a 200 no-op.
    assert_eq!(revoke(refresh.clone(), client.clone()).await, 200);
    let (status, _) = app
        .token_request(&[
            ("grant_type", "refresh_token"),
            ("client_id", &client),
            ("refresh_token", &refresh),
        ])
        .await;
    assert_eq!(status, 400);
    assert_eq!(revoke("plnio_oat_nope".into(), client.clone()).await, 200);
    assert_eq!(revoke("x".into(), "0XCunknown".into()).await, 401);
    app.stop().await;
}

#[tokio::test]
async fn consent_decision_checks() {
    let Some(app) = App::start(false).await else {
        return;
    };
    let client = app.public_client().await;
    let cookie = app.session_cookie(&app.demo).await;
    let challenge = pkce_s256(VERIFIER);
    let form = |redirect: &'static str, method: &'static str, decision: &'static str| {
        vec![
            ("client_id", client.clone()),
            ("redirect_uri", redirect.to_owned()),
            ("response_type", "code".to_owned()),
            ("scope", "read".to_owned()),
            ("state", "s1".to_owned()),
            ("code_challenge", challenge.clone()),
            ("code_challenge_method", method.to_owned()),
            ("decision", decision.to_owned()),
        ]
    };
    let a = &app;
    let send = |f: Vec<(&'static str, String)>, cookie: Option<String>, origin: Option<String>| async move {
        let pairs: Vec<(&str, &str)> = f.iter().map(|(k, v)| (*k, v.as_str())).collect();
        a.decide(cookie.as_deref(), &pairs, origin.as_deref()).await
    };

    // Unregistered redirect URI: an error page, never a redirect.
    let (status, location) = send(
        form("https://evil.test/cb", "S256", "allow"),
        Some(cookie.clone()),
        None,
    )
    .await;
    assert_eq!(status, 400);
    assert!(location.is_empty());
    // Signed out: refused.
    let (status, _) = send(form(REDIRECT, "S256", "allow"), None, None).await;
    assert_eq!(status, 401);
    // Cross-site posts are refused.
    let (status, _) = send(
        form(REDIRECT, "S256", "allow"),
        Some(cookie.clone()),
        Some("https://evil.test".into()),
    )
    .await;
    assert_eq!(status, 403);
    // `plain` PKCE: redirected back with an error.
    let (status, location) =
        send(form(REDIRECT, "plain", "allow"), Some(cookie.clone()), None).await;
    assert_eq!(status, 303);
    assert!(
        location.starts_with(&format!("{REDIRECT}?error=invalid_request")),
        "{location}"
    );
    assert!(location.contains("state=s1"));
    // Deny.
    let (status, location) = send(form(REDIRECT, "S256", "deny"), Some(cookie.clone()), None).await;
    assert_eq!(status, 303);
    assert!(
        location.starts_with(&format!("{REDIRECT}?error=access_denied")),
        "{location}"
    );
    let grants: i64 = sqlx::query_scalar("SELECT count(*) FROM oauth_grants")
        .fetch_one(&app.db)
        .await
        .unwrap();
    assert_eq!(grants, 0, "nothing granted");

    // Expired codes fail.
    let code = app.authorize(&client, &cookie, "read").await;
    sqlx::query("UPDATE oauth_codes SET expires_at = now() - interval '1 second'")
        .execute(&app.db)
        .await
        .unwrap();
    let (status, err) = app.exchange(&client, &code, VERIFIER, REDIRECT).await;
    assert_eq!(
        (status, err["error"].as_str()),
        (400, Some("invalid_grant"))
    );

    // Repeated failures on the token endpoint are rate limited.
    let mut limited = false;
    for _ in 0..25 {
        let (status, _) = app
            .exchange(&client, "plnio_oac_x_y", VERIFIER, REDIRECT)
            .await;
        if status == 429 {
            limited = true;
            break;
        }
    }
    assert!(limited, "token endpoint failures are rate limited");
    app.stop().await;
}
