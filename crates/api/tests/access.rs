//! Integration tests for API access: personal access tokens through GraphQL
//! (create / list / revoke / scopes / expiry), token authentication, the
//! read-only scope guard on mutations, and that tokens can't manage tokens.
//!
//! Needs Postgres (`PLANIO_TEST_DATABASE_URL`); each test creates and drops
//! its own `planio_mcp_*` database. Without the variable the tests are skipped.

use async_graphql::{Request, Variables};
use planio_api::{PlanioSchema, Viewer, build_schema};
use planio_core::{
    db::Db,
    events::EventBus,
    repo::access::{self, TokenIdentity},
};
use serde_json::{Value, json};

struct TempDb {
    admin: String,
    name: String,
    db: Db,
}

impl TempDb {
    async fn new() -> Option<Self> {
        let admin = std::env::var("PLANIO_TEST_DATABASE_URL").ok()?;
        let name = format!(
            "planio_mcp_api_{}",
            planio_core::id::new_id("").to_lowercase()
        );
        let pool = sqlx::PgPool::connect(&admin).await.expect("connect admin");
        sqlx::query(sqlx::AssertSqlSafe(format!(r#"CREATE DATABASE "{name}""#)))
            .execute(&pool)
            .await
            .expect("create database");
        pool.close().await;
        let (base, _) = admin.rsplit_once('/').expect("database url");
        let db = planio_core::db::connect(&format!("{base}/{name}"))
            .await
            .expect("connect");
        planio_core::seed::run(&db).await.expect("seed");
        Some(Self { admin, name, db })
    }

    async fn drop(self) {
        self.db.close().await;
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

struct Ctx {
    t: TempDb,
    schema: PlanioSchema,
    demo: String,
    other: String,
    ws: String,
}

async fn setup() -> Option<Ctx> {
    let t = TempDb::new().await?;
    let demo: String = sqlx::query_scalar("SELECT id FROM teammates WHERE email = $1")
        .bind(planio_core::seed::teammate::DEMO_EMAIL)
        .fetch_one(&t.db)
        .await
        .unwrap();
    let ws: String = sqlx::query_scalar(
        "SELECT workspace_id FROM workspace_teammates WHERE teammate_id = $1 ORDER BY workspace_id LIMIT 1",
    )
    .bind(&demo)
    .fetch_one(&t.db)
    .await
    .unwrap();
    let other: String =
        sqlx::query_scalar("SELECT id FROM teammates WHERE id <> $1 ORDER BY email LIMIT 1")
            .bind(&demo)
            .fetch_one(&t.db)
            .await
            .unwrap();
    let schema = build_schema(t.db.clone(), EventBus::new());
    Some(Ctx {
        t,
        schema,
        demo,
        other,
        ws,
    })
}

impl Ctx {
    /// Run as a browser session of `who`.
    async fn session(&self, who: &str, doc: &str, vars: Value) -> async_graphql::Response {
        self.schema
            .execute(
                Request::new(doc)
                    .variables(Variables::from_json(vars))
                    .data(Viewer {
                        teammate_id: Some(who.to_owned()),
                    }),
            )
            .await
    }

    /// Run as an API token (what the server does for `Authorization: Bearer plnio_…`).
    async fn with_token(&self, token: &str, doc: &str, vars: Value) -> async_graphql::Response {
        let identity = access::authenticate_token(&self.t.db, token)
            .await
            .unwrap()
            .expect("valid token");
        self.as_identity(identity, doc, vars).await
    }

    async fn as_identity(
        &self,
        identity: TokenIdentity,
        doc: &str,
        vars: Value,
    ) -> async_graphql::Response {
        self.schema
            .execute(
                Request::new(doc)
                    .variables(Variables::from_json(vars))
                    .data(Viewer {
                        teammate_id: Some(identity.teammate_id.clone()),
                    })
                    .data(identity),
            )
            .await
    }

    async fn ok(&self, who: &str, doc: &str, vars: Value) -> Value {
        let res = self.session(who, doc, vars).await;
        assert!(res.errors.is_empty(), "{doc}: {:?}", res.errors);
        res.data.into_json().unwrap()
    }

    async fn create(&self, name: &str, scopes: &[&str], days: Option<i32>) -> (String, String) {
        let d = self
            .ok(
                &self.demo,
                CREATE,
                json!({ "input": { "name": name, "scopes": scopes, "expiresInDays": days } }),
            )
            .await;
        (
            d["createApiToken"]["apiToken"]["id"]
                .as_str()
                .unwrap()
                .to_owned(),
            d["createApiToken"]["plaintext"]
                .as_str()
                .unwrap()
                .to_owned(),
        )
    }
}

const CREATE: &str = "mutation($input: CreateApiTokenInput!) { createApiToken(input: $input) { apiToken { id name hint scopes expiresAt lastUsedAt expired } plaintext } }";
const LIST: &str = "{ apiTokens { id name hint scopes expiresAt lastUsedAt expired } }";
const REVOKE: &str =
    "mutation($input: RevokeApiTokenInput!) { revokeApiToken(input: $input) { id } }";
const CREATE_TAG: &str =
    "mutation($input: CreateTagInput!) { createTag(input: $input) { id name } }";

fn code(res: &async_graphql::Response) -> Option<String> {
    res.errors.first().and_then(|e| {
        e.extensions
            .as_ref()
            .and_then(|x| x.get("code"))
            .map(|c| c.to_string().trim_matches('"').to_owned())
    })
}

#[tokio::test]
async fn create_list_and_authenticate() {
    let Some(ctx) = setup().await else { return };
    let (id, plaintext) = ctx.create("CLI", &["write"], Some(30)).await;
    assert!(plaintext.starts_with("plnio_pat_"), "{plaintext}");
    assert!(plaintext.contains(&id));

    // Only the hash is stored.
    let stored: String = sqlx::query_scalar("SELECT secret_hash FROM api_tokens WHERE id = $1")
        .bind(&id)
        .fetch_one(&ctx.t.db)
        .await
        .unwrap();
    assert!(!plaintext.contains(&stored));
    assert_eq!(stored.len(), 64);

    let list = ctx.ok(&ctx.demo, LIST, json!({})).await;
    let tokens = list["apiTokens"].as_array().unwrap();
    assert_eq!(tokens.len(), 1);
    assert_eq!(tokens[0]["name"], "CLI");
    assert_eq!(tokens[0]["scopes"], json!(["read", "write"]));
    assert!(plaintext.ends_with(tokens[0]["hint"].as_str().unwrap()));
    assert_eq!(tokens[0]["lastUsedAt"], Value::Null);
    assert!(!list.to_string().contains(&plaintext));
    // Other teammates don't see it.
    let theirs = ctx.ok(&ctx.other, LIST, json!({})).await;
    assert_eq!(theirs["apiTokens"], json!([]));

    let identity = access::authenticate_token(&ctx.t.db, &plaintext)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(identity.teammate_id, ctx.demo);
    assert!(identity.can_write());
    let list = ctx.ok(&ctx.demo, LIST, json!({})).await;
    assert!(
        list["apiTokens"][0]["lastUsedAt"].is_string(),
        "last_used updated"
    );

    // A tampered secret or a made-up token fails.
    let mut bad = plaintext.clone();
    let last = bad.pop().unwrap();
    bad.push(if last == '0' { '1' } else { '0' });
    assert!(
        access::authenticate_token(&ctx.t.db, &bad)
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        access::authenticate_token(&ctx.t.db, "plnio_pat_nope_x")
            .await
            .unwrap()
            .is_none()
    );
    ctx.t.drop().await;
}

#[tokio::test]
async fn validation_and_expiry() {
    let Some(ctx) = setup().await else { return };
    for (input, why) in [
        (json!({ "name": "", "scopes": ["read"] }), "empty name"),
        (json!({ "name": "x", "scopes": [] }), "no scopes"),
        (json!({ "name": "x", "scopes": ["admin"] }), "unknown scope"),
        (
            json!({ "name": "x", "scopes": ["read"], "expiresInDays": 0 }),
            "zero days",
        ),
        (
            json!({ "name": "x", "scopes": ["read"], "expiresInDays": 400 }),
            "too long",
        ),
    ] {
        let res = ctx
            .session(&ctx.demo, CREATE, json!({ "input": input }))
            .await;
        assert_eq!(code(&res).as_deref(), Some("BAD_USER_INPUT"), "{why}");
    }
    // Without a session.
    let res = ctx.schema.execute(Request::new(LIST)).await;
    assert_eq!(code(&res).as_deref(), Some("UNAUTHENTICATED"));

    let (id, plaintext) = ctx.create("short", &["read"], Some(1)).await;
    assert!(
        access::authenticate_token(&ctx.t.db, &plaintext)
            .await
            .unwrap()
            .is_some()
    );
    sqlx::query("UPDATE api_tokens SET expires_at = now() - interval '1 minute' WHERE id = $1")
        .bind(&id)
        .execute(&ctx.t.db)
        .await
        .unwrap();
    assert!(
        access::authenticate_token(&ctx.t.db, &plaintext)
            .await
            .unwrap()
            .is_none(),
        "expired tokens are refused"
    );
    let list = ctx.ok(&ctx.demo, LIST, json!({})).await;
    assert_eq!(list["apiTokens"][0]["expired"], true);

    // Never-expiring token.
    let (_, forever) = ctx.create("forever", &["read"], None).await;
    let list = ctx.ok(&ctx.demo, LIST, json!({})).await;
    assert_eq!(list["apiTokens"][0]["expiresAt"], Value::Null);
    assert!(
        access::authenticate_token(&ctx.t.db, &forever)
            .await
            .unwrap()
            .is_some()
    );
    ctx.t.drop().await;
}

#[tokio::test]
async fn revoke() {
    let Some(ctx) = setup().await else { return };
    let (id, plaintext) = ctx.create("to revoke", &["read"], None).await;
    // Someone else can't revoke it.
    let res = ctx
        .session(&ctx.other, REVOKE, json!({ "input": { "id": id } }))
        .await;
    assert_eq!(code(&res).as_deref(), Some("NOT_FOUND"));
    assert!(
        access::authenticate_token(&ctx.t.db, &plaintext)
            .await
            .unwrap()
            .is_some()
    );

    ctx.ok(&ctx.demo, REVOKE, json!({ "input": { "id": id } }))
        .await;
    assert!(
        access::authenticate_token(&ctx.t.db, &plaintext)
            .await
            .unwrap()
            .is_none()
    );
    let list = ctx.ok(&ctx.demo, LIST, json!({})).await;
    assert_eq!(list["apiTokens"], json!([]));
    // Idempotent.
    ctx.ok(&ctx.demo, REVOKE, json!({ "input": { "id": id } }))
        .await;
    ctx.t.drop().await;
}

#[tokio::test]
async fn scopes_are_enforced() {
    let Some(ctx) = setup().await else { return };
    let (_, read_only) = ctx.create("ro", &["read"], None).await;
    let (_, read_write) = ctx.create("rw", &["read", "write"], None).await;

    // Queries work with either.
    for token in [&read_only, &read_write] {
        let res = ctx.with_token(token, "{ me { id } }", json!({})).await;
        assert!(res.errors.is_empty(), "{:?}", res.errors);
        assert_eq!(res.data.into_json().unwrap()["me"]["id"], ctx.demo);
    }

    // Mutations need `write`.
    let input =
        json!({ "input": { "name": "from-token", "workspaceId": ctx.ws, "requestId": "t" } });
    let res = ctx.with_token(&read_only, CREATE_TAG, input.clone()).await;
    assert_eq!(code(&res).as_deref(), Some("FORBIDDEN"), "{:?}", res.errors);
    assert!(res.errors[0].message.contains("read-only"));
    let tags: i64 = sqlx::query_scalar("SELECT count(*) FROM tags WHERE name = 'from-token'")
        .fetch_one(&ctx.t.db)
        .await
        .unwrap();
    assert_eq!(tags, 0, "nothing was written");
    // Hiding the mutation next to a query doesn't help.
    let sneaky = format!(
        "query Q {{ me {{ id }} }} {}",
        CREATE_TAG.replacen("mutation(", "mutation M(", 1)
    );
    let res = ctx
        .schema
        .execute(
            Request::new(sneaky)
                .operation_name("Q")
                .variables(Variables::from_json(input.clone()))
                .data(Viewer {
                    teammate_id: Some(ctx.demo.clone()),
                })
                .data(
                    access::authenticate_token(&ctx.t.db, &read_only)
                        .await
                        .unwrap()
                        .unwrap(),
                ),
        )
        .await;
    assert_eq!(code(&res).as_deref(), Some("FORBIDDEN"));

    let res = ctx.with_token(&read_write, CREATE_TAG, input).await;
    assert!(res.errors.is_empty(), "{:?}", res.errors);

    // Tokens can't manage API access, even with `write`.
    for doc in [LIST, "{ authorizedApps { id } }"] {
        let res = ctx.with_token(&read_write, doc, json!({})).await;
        assert_eq!(code(&res).as_deref(), Some("FORBIDDEN"), "{doc}");
    }
    let res = ctx
        .with_token(
            &read_write,
            CREATE,
            json!({ "input": { "name": "minted", "scopes": ["write"] } }),
        )
        .await;
    assert_eq!(code(&res).as_deref(), Some("FORBIDDEN"));
    ctx.t.drop().await;
}

#[tokio::test]
async fn authorized_apps_and_consent_request() {
    let Some(ctx) = setup().await else { return };
    let registered = access::register_client(
        &ctx.t.db,
        access::ClientRegistration {
            redirect_uris: vec!["https://claude.ai/api/mcp/auth_callback".into()],
            client_name: Some("Claude".into()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let client_id = registered.client.id.clone();
    let consent = "query($input: OAuthAuthorizationRequestInput!) { oauthAuthorizationRequest(input: $input) { clientName redirectHost scopes error } }";
    let challenge = access::pkce_s256("verifier-verifier-verifier-verifier-verifier-1");
    let good = json!({ "input": {
        "clientId": client_id, "redirectUri": "https://claude.ai/api/mcp/auth_callback",
        "responseType": "code", "codeChallenge": challenge, "codeChallengeMethod": "S256", "scope": "read write",
    } });
    let d = ctx.ok(&ctx.demo, consent, good.clone()).await;
    assert_eq!(d["oauthAuthorizationRequest"]["clientName"], "Claude");
    assert_eq!(d["oauthAuthorizationRequest"]["redirectHost"], "claude.ai");
    assert_eq!(
        d["oauthAuthorizationRequest"]["scopes"],
        json!(["read", "write"])
    );
    assert_eq!(d["oauthAuthorizationRequest"]["error"], Value::Null);

    let mut bad = good.clone();
    bad["input"]["redirectUri"] = json!("https://evil.test/cb");
    let d = ctx.ok(&ctx.demo, consent, bad).await;
    assert!(d["oauthAuthorizationRequest"]["error"].is_string());
    let mut plain = good.clone();
    plain["input"]["codeChallengeMethod"] = json!("plain");
    let d = ctx.ok(&ctx.demo, consent, plain).await;
    assert!(
        d["oauthAuthorizationRequest"]["error"]
            .as_str()
            .unwrap()
            .contains("S256")
    );

    // Authorize, then list and revoke the app.
    access::create_authorization_code(
        &ctx.t.db,
        &ctx.demo,
        &access::AuthorizationRequest {
            client_id: client_id.clone(),
            redirect_uri: "https://claude.ai/api/mcp/auth_callback".into(),
            scopes: vec!["read".into()],
            code_challenge: challenge,
            resource: None,
        },
    )
    .await
    .unwrap();
    let d = ctx
        .ok(
            &ctx.demo,
            "{ authorizedApps { id clientName scopes } }",
            json!({}),
        )
        .await;
    let apps = d["authorizedApps"].as_array().unwrap();
    assert_eq!(apps.len(), 1);
    assert_eq!(apps[0]["clientName"], "Claude");
    let grant = apps[0]["id"].clone();
    let res = ctx
        .session(
            &ctx.other,
            "mutation($input: RevokeAuthorizedAppInput!) { revokeAuthorizedApp(input: $input) { id } }",
            json!({ "input": { "id": grant } }),
        )
        .await;
    assert_eq!(code(&res).as_deref(), Some("NOT_FOUND"));
    ctx.ok(
        &ctx.demo,
        "mutation($input: RevokeAuthorizedAppInput!) { revokeAuthorizedApp(input: $input) { id } }",
        json!({ "input": { "id": grant } }),
    )
    .await;
    let d = ctx
        .ok(&ctx.demo, "{ authorizedApps { id } }", json!({}))
        .await;
    assert_eq!(d["authorizedApps"], json!([]));
    ctx.t.drop().await;
}
