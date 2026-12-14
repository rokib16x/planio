//! Integration tests for the security group: two-factor settings, the audit
//! log (recorded for actions of every domain, admin-only reads, CSV,
//! append-only, retention), workspace and personal exports (shape and
//! privacy), guest expiry and what guests see, sign-in email changes, tenant
//! isolation of generated reads, and IDOR samples from several domains.
//!
//! They need Postgres: set `PLANIO_TEST_DATABASE_URL`. Each test creates a
//! `planio_sec_*` database with the demo data and drops it afterwards.

use std::{future::Future, io::Read, panic::AssertUnwindSafe};

use async_graphql::{Request, Response, Variables};
use futures::FutureExt;
use planio_api::{PlanioSchema, Viewer, build_schema};
use planio_core::{
    auth,
    db::Db,
    events::EventBus,
    onboarding,
    repo::{
        access::TokenIdentity,
        media::Media,
        security::{audit, crypto, exports, guests, two_factor},
    },
    seed,
};
use serde_json::{Value, json};

struct Env {
    schema: PlanioSchema,
    db: Db,
    /// Owner of "My Workspace".
    demo: String,
    /// Members of "My Workspace".
    alex: String,
    ws: String,
    /// A teammate with only their own workspace.
    outsider: String,
    outsider_ws: String,
}

fn server_urls() -> Option<(String, String)> {
    let url = std::env::var("PLANIO_TEST_DATABASE_URL").ok()?;
    let url = url.trim_end_matches('/');
    let scheme_end = url.find("://").map(|i| i + 3).unwrap_or(0);
    match url[scheme_end..].find('/') {
        Some(i) => Some((url.to_owned(), url[..scheme_end + i].to_owned())),
        None => Some((format!("{url}/postgres"), url.to_owned())),
    }
}

async fn with_env<F, Fut>(f: F)
where
    F: FnOnce(Env) -> Fut,
    Fut: Future<Output = ()>,
{
    let Some((admin, base)) = server_urls() else {
        eprintln!("PLANIO_TEST_DATABASE_URL not set; skipped");
        return;
    };
    crypto::install_secret(b"test-secret-test-secret-test-secret!");
    let name = format!("planio_sec_{}", planio_core::id::new_id("").to_lowercase());
    let pool = sqlx::PgPool::connect(&admin).await.expect("connect admin");
    sqlx::query(sqlx::AssertSqlSafe(format!(r#"CREATE DATABASE "{name}""#)))
        .execute(&pool)
        .await
        .expect("create database");
    let db = planio_core::db::connect(&format!("{base}/{name}"))
        .await
        .expect("connect");
    let result = AssertUnwindSafe(async {
        seed::run(&db).await.expect("seed");
        let by_email = async |email: &str| -> String {
            sqlx::query_scalar("SELECT id FROM teammates WHERE email = $1")
                .bind(email)
                .fetch_one(&db)
                .await
                .unwrap()
        };
        let alex_email = seed::teammate::TEAMMATES
            .iter()
            .find(|t| t.0 == seed::teammate::ALEX)
            .unwrap()
            .3;
        let demo = by_email(seed::teammate::DEMO_EMAIL).await;
        let alex = by_email(alex_email).await;
        let ws: String = sqlx::query_scalar("SELECT id FROM workspaces WHERE name = $1")
            .bind(seed::workspace::MY_WORKSPACE)
            .fetch_one(&db)
            .await
            .unwrap();
        let (outsider, outsider_ws) = new_teammate(&db, "outsider@example.com", "Outsider").await;
        f(Env {
            schema: build_schema(db.clone(), EventBus::new()),
            db: db.clone(),
            demo,
            alex,
            ws,
            outsider,
            outsider_ws,
        })
        .await;
    })
    .catch_unwind()
    .await;
    db.close().await;
    let _ = sqlx::query(sqlx::AssertSqlSafe(format!(
        r#"DROP DATABASE IF EXISTS "{name}" WITH (FORCE)"#
    )))
    .execute(&pool)
    .await;
    pool.close().await;
    if let Err(panic) = result {
        std::panic::resume_unwind(panic);
    }
}

/// A teammate with a password and a personal workspace (like sign-up).
async fn new_teammate(db: &Db, email: &str, name: &str) -> (String, String) {
    let id = planio_core::id::new_id("0AC");
    sqlx::query(
        "INSERT INTO teammates (id, name, email, image, password_hash) VALUES ($1, $2, $3, '', $4)",
    )
    .bind(&id)
    .bind(name)
    .bind(email)
    .bind(auth::hash_password("correct horse battery").unwrap())
    .execute(db)
    .await
    .unwrap();
    let ws = onboarding::provision_teammate(db, &id, name).await.unwrap();
    (id, ws)
}

fn code(resp: &Response) -> String {
    let e = resp
        .errors
        .first()
        .unwrap_or_else(|| panic!("expected an error, got {:?}", resp.data));
    match e.extensions.as_ref().and_then(|x| x.get("code")) {
        Some(async_graphql::Value::String(s)) => s.clone(),
        other => panic!("error without code: {} ({other:?})", e.message),
    }
}

fn s(v: &Value) -> String {
    v.as_str()
        .unwrap_or_else(|| panic!("not a string: {v}"))
        .to_owned()
}

impl Env {
    fn req(&self, viewer: &str, query: &str, vars: Value) -> Request {
        Request::new(query)
            .variables(Variables::from_json(vars))
            .data(Viewer {
                teammate_id: Some(viewer.to_owned()),
            })
    }

    async fn run(&self, viewer: &str, query: &str, vars: Value) -> Value {
        let resp = self.schema.execute(self.req(viewer, query, vars)).await;
        assert!(resp.errors.is_empty(), "{query}\n=> {:?}", resp.errors);
        resp.data.into_json().unwrap()
    }

    /// Refused: `FORBIDDEN`, or `NOT_FOUND` for rows hidden from the viewer.
    async fn denied(&self, viewer: &str, query: &str, vars: Value) {
        let c = self.err(viewer, query, vars).await;
        assert!(c == "FORBIDDEN" || c == "NOT_FOUND", "{query}: {c}");
    }

    async fn err(&self, viewer: &str, query: &str, vars: Value) -> String {
        code(&self.schema.execute(self.req(viewer, query, vars)).await)
    }

    async fn count(&self, sql: &str, binds: &[&str]) -> i64 {
        let mut q = sqlx::query_scalar::<_, i64>(sqlx::AssertSqlSafe(sql.to_owned()));
        for b in binds {
            q = q.bind(*b);
        }
        q.fetch_one(&self.db).await.unwrap()
    }

    async fn one(&self, sql: &str, binds: &[&str]) -> String {
        let mut q = sqlx::query_scalar::<_, String>(sqlx::AssertSqlSafe(sql.to_owned()));
        for b in binds {
            q = q.bind(*b);
        }
        q.fetch_one(&self.db).await.unwrap()
    }

    async fn events(&self, action: &str) -> Vec<audit::AuditEvent> {
        sqlx::query_as("SELECT * FROM audit_events WHERE action = $1 ORDER BY id")
            .bind(action)
            .fetch_all(&self.db)
            .await
            .unwrap()
    }

    async fn project(&self, viewer: &str, ws: &str, name: &str, private: bool) -> String {
        let d = self
            .run(
                viewer,
                "mutation($input: CreateProjectInput!) { createProject(input: $input) { id } }",
                json!({ "input": { "workspaceId": ws, "createdBy": viewer, "name": name, "isPrivate": private, "requestId": "r" } }),
            )
            .await;
        s(&d["createProject"]["id"])
    }
}

const STATUS: &str = "{ myTwoFactor { enabled pending recoveryCodesRemaining requiredBy } }";
const BEGIN: &str = "mutation { beginTwoFactorEnrollment { secret otpauthUrl qrSvg } }";
const CONFIRM: &str =
    "mutation($code: String!) { confirmTwoFactorEnrollment(code: $code) { codes } }";
const DISABLE: &str =
    "mutation($input: DisableTwoFactorInput!) { disableTwoFactor(input: $input) }";
const REGEN: &str = "mutation($code: String!) { regenerateRecoveryCodes(code: $code) { codes } }";

#[tokio::test]
async fn two_factor_settings() {
    with_env(async |e| {
        let me = &e.outsider;
        assert_eq!(
            e.run(me, STATUS, json!({})).await["myTwoFactor"]["enabled"],
            false
        );
        let d = e.run(me, BEGIN, json!({})).await;
        let en = &d["beginTwoFactorEnrollment"];
        assert!(
            s(&en["otpauthUrl"])
                .starts_with("otpauth://totp/Planio:outsider%40example.com?secret=")
        );
        assert!(s(&en["qrSvg"]).contains("<svg"));
        // The secret is stored encrypted, not in base32.
        let stored = e
            .one(
                "SELECT secret FROM two_factor_totp WHERE teammate_id = $1",
                &[me],
            )
            .await;
        assert!(stored.starts_with("v1:") && !stored.contains(&s(&en["secret"])));
        assert_eq!(
            e.run(me, STATUS, json!({})).await["myTwoFactor"]["pending"],
            true
        );

        // A wrong code, then the right one.
        assert_eq!(
            e.err(me, CONFIRM, json!({ "code": "000000" })).await,
            "BAD_USER_INPUT"
        );
        let secret = two_factor::decode_base32(&s(&en["secret"])).unwrap();
        let now = chrono::Utc::now().timestamp() as u64;
        let d = e
            .run(
                me,
                CONFIRM,
                json!({ "code": two_factor::code_at(&secret, now) }),
            )
            .await;
        let codes: Vec<String> =
            serde_json::from_value(d["confirmTwoFactorEnrollment"]["codes"].clone()).unwrap();
        assert_eq!(codes.len(), 10);
        let st = e.run(me, STATUS, json!({})).await;
        assert_eq!(st["myTwoFactor"]["enabled"], true);
        assert_eq!(st["myTwoFactor"]["recoveryCodesRemaining"], 10);
        // Already on: can't restart enrollment.
        assert_eq!(e.err(me, BEGIN, json!({})).await, "CONFLICT");

        // Login-time checks (core): replay of the confirm step, next step ok
        // once, recovery codes single use.
        let same = two_factor::code_at(&secret, now);
        assert_eq!(
            two_factor::verify(&e.db, me, &same).await.unwrap(),
            two_factor::Outcome::Wrong
        );
        let next = two_factor::code_at(&secret, now + 30);
        assert_eq!(
            two_factor::verify(&e.db, me, &next).await.unwrap(),
            two_factor::Outcome::Ok(two_factor::Method::Totp)
        );
        assert_eq!(
            two_factor::verify(&e.db, me, &next).await.unwrap(),
            two_factor::Outcome::Wrong
        );
        assert_eq!(
            two_factor::verify(&e.db, me, &codes[0].to_uppercase())
                .await
                .unwrap(),
            two_factor::Outcome::Ok(two_factor::Method::RecoveryCode)
        );
        assert_eq!(
            two_factor::verify(&e.db, me, &codes[0]).await.unwrap(),
            two_factor::Outcome::Wrong
        );
        assert_eq!(
            e.run(me, STATUS, json!({})).await["myTwoFactor"]["recoveryCodesRemaining"],
            9
        );

        // Regenerate needs a code; old codes stop working.
        assert_eq!(
            e.err(me, REGEN, json!({ "code": "123456" })).await,
            "BAD_USER_INPUT"
        );
        let d = e.run(me, REGEN, json!({ "code": codes[1] })).await;
        let fresh: Vec<String> =
            serde_json::from_value(d["regenerateRecoveryCodes"]["codes"].clone()).unwrap();
        assert_eq!(fresh.len(), 10);
        assert_eq!(
            two_factor::verify(&e.db, me, &codes[2]).await.unwrap(),
            two_factor::Outcome::Wrong
        );

        // Too many wrong codes lock the step.
        for _ in 0..5 {
            two_factor::verify(&e.db, me, "000000").await.unwrap();
        }
        assert_eq!(
            two_factor::verify(&e.db, me, &fresh[0]).await.unwrap(),
            two_factor::Outcome::TooManyAttempts
        );
        sqlx::query("DELETE FROM two_factor_failures")
            .execute(&e.db)
            .await
            .unwrap();

        // Disable: password and code required.
        let bad = json!({ "input": { "password": "wrong password", "code": fresh[0] } });
        assert_eq!(e.err(me, DISABLE, bad).await, "BAD_USER_INPUT");
        let ok = json!({ "input": { "password": "correct horse battery", "code": fresh[1] } });
        assert_eq!(e.run(me, DISABLE, ok).await["disableTwoFactor"], true);
        assert_eq!(
            e.run(me, STATUS, json!({})).await["myTwoFactor"]["enabled"],
            false
        );
        assert_eq!(
            e.count(
                "SELECT count(*) FROM two_factor_recovery_codes WHERE teammate_id = $1",
                &[me]
            )
            .await,
            0
        );

        // Audited.
        for a in [
            audit::action::TWO_FACTOR_ENABLED,
            audit::action::RECOVERY_CODES_REGENERATED,
            audit::action::TWO_FACTOR_DISABLED,
        ] {
            assert_eq!(e.events(a).await.len(), 1, "{a}");
        }

        // API tokens can't manage 2FA.
        let req = e.req(me, BEGIN, json!({})).data(TokenIdentity {
            token_id: "x".into(),
            kind: planio_core::repo::access::TokenKind::Personal,
            teammate_id: me.clone(),
            scopes: vec!["read".into(), "write".into()],
            client_id: None,
        });
        assert_eq!(code(&e.schema.execute(req).await), "FORBIDDEN");
    })
    .await;
}

#[tokio::test]
async fn audit_log_records_and_admin_access() {
    with_env(async |e| {
        // Members, invites, roles.
        e.run(&e.demo, "mutation($input: SetWorkspaceMemberRoleInput!) { setWorkspaceMemberRole(input: $input) { id } }",
            json!({ "input": { "workspaceId": e.ws, "teammateId": e.alex, "role": "ADMIN", "requestId": "r" } })).await;
        e.run(&e.demo, "mutation($input: CreateWorkspaceInviteInput!) { createWorkspaceInvite(input: $input) { invite { id } token } }",
            json!({ "input": { "workspaceId": e.ws, "email": "new@example.com", "role": "GUEST", "requestId": "r" } })).await;
        // Tokens and password.
        let d = e.run(&e.demo, "mutation($input: CreateApiTokenInput!) { createApiToken(input: $input) { apiToken { id } plaintext } }",
            json!({ "input": { "name": "CI", "scopes": ["read"] } })).await;
        let token_id = s(&d["createApiToken"]["apiToken"]["id"]);
        e.run(&e.demo, "mutation($input: RevokeApiTokenInput!) { revokeApiToken(input: $input) { id } }",
            json!({ "input": { "id": token_id } })).await;
        sqlx::query("UPDATE teammates SET password_hash = $2 WHERE id = $1")
            .bind(&e.demo)
            .bind(auth::hash_password("old password!").unwrap())
            .execute(&e.db)
            .await
            .unwrap();
        e.run(&e.demo, "mutation($input: ChangeMyPasswordInput!) { changeMyPassword(input: $input) { revokedSessions } }",
            json!({ "input": { "currentPassword": "old password!", "newPassword": "new password!" } })).await;
        {
            let keys = auth::AuthKeys::new(&[9u8; 32]).unwrap();
            let t = auth::create_session(&e.db, &keys, &e.demo, None).await.unwrap();
            let sid = t.refresh_token.split('.').next().unwrap().to_owned();
            let req = e
                .req(&e.demo, "mutation { revokeMyOtherSessions }", json!({}))
                .data(planio_api::domains::preferences::ViewerSession(sid));
            let resp = e.schema.execute(req).await;
            assert!(resp.errors.is_empty(), "{:?}", resp.errors);
        }
        // Projects: privacy, archive, delete, export.
        let p = e.project(&e.demo, &e.ws, "Audited", false).await;
        e.run(&e.demo, "mutation($input: SetProjectPrivacyInput!) { setProjectPrivacy(input: $input) { id } }",
            json!({ "input": { "id": p, "isPrivate": true, "requestId": "r" } })).await;
        e.run(&e.demo, "mutation($input: ProjectActionInput!) { archiveProject(input: $input) { id } }",
            json!({ "input": { "id": p, "requestId": "r" } })).await;
        e.run(&e.demo, "query($p: ID!) { exportProject(projectId: $p, format: CSV) { filename } }", json!({ "p": p })).await;
        e.run(&e.demo, "mutation($input: ProjectActionInput!) { deleteProject(input: $input) { id } }",
            json!({ "input": { "id": p, "requestId": "r" } })).await;
        // Workspaces.
        let d = e.run(&e.outsider, "mutation($input: CreateWorkspaceInput!) { createWorkspace(input: $input) { id } }",
            json!({ "input": { "name": "Side", "createdBy": e.outsider, "requestId": "r" } })).await;
        let side = s(&d["createWorkspace"]["id"]);
        e.run(&e.outsider, "mutation($input: DeleteWorkspaceInput!) { deleteWorkspace(input: $input) { id } }",
            json!({ "input": { "workspaceId": side, "confirmName": "Side", "requestId": "r" } })).await;
        e.run(&e.outsider, "mutation($input: RestoreWorkspaceInput!) { restoreWorkspace(input: $input) { id } }",
            json!({ "input": { "workspaceId": side, "requestId": "r" } })).await;
        // Policy changes and member removal.
        e.run(&e.demo, "mutation($input: UpdateWorkspaceSecurityPolicyInput!) { updateWorkspaceSecurityPolicy(input: $input) { requireTwoFactor } }",
            json!({ "input": { "workspaceId": e.ws, "requireTwoFactor": true } })).await;
        e.run(&e.demo, "mutation($input: RemoveWorkspaceMemberInput!) { removeWorkspaceMember(input: $input) { teammateId } }",
            json!({ "input": { "workspaceId": e.ws, "teammateId": e.alex, "requestId": "r" } })).await;

        for (action, ws) in [
            ("member.role_changed", Some(&e.ws)),
            ("invite.created", Some(&e.ws)),
            ("api_token.created", None),
            ("api_token.revoked", None),
            ("account.password_changed", None),
            ("session.revoked_others", None),
            ("project.privacy_changed", Some(&e.ws)),
            ("project.archived", Some(&e.ws)),
            ("export.project", Some(&e.ws)),
            ("project.deleted", Some(&e.ws)),
            ("workspace.created", Some(&side)),
            ("workspace.deleted", Some(&side)),
            ("workspace.restored", Some(&side)),
            ("workspace.security_policy_changed", Some(&e.ws)),
            ("member.removed", Some(&e.ws)),
        ] {
            let evs = e.events(action).await;
            assert_eq!(evs.len(), 1, "{action}: {evs:?}");
            assert_eq!(evs[0].workspace_id.as_ref(), ws, "{action}");
            assert!(evs[0].actor_id.is_some(), "{action}");
        }
        let pw = &e.events("account.password_changed").await[0];
        assert!(!pw.metadata.to_string().contains("password!"), "secrets scrubbed: {}", pw.metadata);
        assert_eq!(e.events("api_token.created").await[0].target_id.as_ref(), Some(&token_id));
        let role = &e.events("member.role_changed").await[0];
        assert_eq!(role.target_id.as_ref(), Some(&e.alex));
        assert_eq!(role.metadata["input"]["role"], "ADMIN");
        assert_eq!(role.actor_email.as_deref(), Some(seed::teammate::DEMO_EMAIL));
        // A failed mutation is not recorded.
        e.denied(&e.outsider, "mutation($input: SetProjectPrivacyInput!) { setProjectPrivacy(input: $input) { id } }",
            json!({ "input": { "id": p, "isPrivate": false, "requestId": "r" } })).await;
        assert_eq!(e.events("project.privacy_changed").await.len(), 1);

        // Admin view: filters, pagination, CSV; members and outsiders can't.
        const LIST: &str = "query($ws: ID!, $f: AuditEventFilter, $first: Int, $before: String) { auditEvents(workspaceId: $ws, filter: $f, first: $first, before: $before) { events { id action actorEmail metadata } nextCursor } }";
        let d = e.run(&e.demo, LIST, json!({ "ws": e.ws, "first": 3 })).await;
        let page = &d["auditEvents"];
        assert_eq!(page["events"].as_array().unwrap().len(), 3);
        let cursor = s(&page["nextCursor"]);
        let d = e.run(&e.demo, LIST, json!({ "ws": e.ws, "first": 50, "before": cursor })).await;
        assert!(d["auditEvents"]["events"].as_array().unwrap().iter().all(|ev| s(&ev["id"]) < cursor));
        let d = e.run(&e.demo, LIST, json!({ "ws": e.ws, "f": { "action": "project." } })).await;
        assert_eq!(d["auditEvents"]["events"].as_array().unwrap().len(), 3, "privacy, archive, delete");
        let d = e.run(&e.demo, LIST, json!({ "ws": e.ws, "f": { "actorId": e.outsider } })).await;
        assert_eq!(d["auditEvents"]["events"].as_array().unwrap().len(), 0);
        let sam_email = seed::teammate::TEAMMATES.iter().find(|t| t.0 == seed::teammate::SAM).unwrap().3;
        let sam: String = e.one("SELECT id FROM teammates WHERE email = $1", &[sam_email]).await;
        assert_eq!(e.err(&sam, LIST, json!({ "ws": e.ws })).await, "FORBIDDEN");
        assert_eq!(e.err(&e.outsider, LIST, json!({ "ws": e.ws })).await, "FORBIDDEN");
        let d = e.run(&e.demo, "query($ws: ID!) { auditEventsCsv(workspaceId: $ws) }", json!({ "ws": e.ws })).await;
        let csv = s(&d["auditEventsCsv"]);
        assert!(csv.starts_with("id,created_at,action,"));
        assert!(csv.contains("\"project.archived\""));
        assert_eq!(e.err(&sam, "query($ws: ID!) { auditEventsCsv(workspaceId: $ws) }", json!({ "ws": e.ws })).await, "FORBIDDEN");

        // Personal activity.
        let d = e.run(&e.demo, "{ mySecurityActivity { events { action } } }", json!({})).await;
        let actions: Vec<String> = d["mySecurityActivity"]["events"].as_array().unwrap().iter().map(|v| s(&v["action"])).collect();
        assert!(actions.contains(&"account.password_changed".to_owned()));
        assert!(!actions.contains(&"project.archived".to_owned()));

        // Append-only, purge with retention.
        assert!(sqlx::query("UPDATE audit_events SET action = 'x'").execute(&e.db).await.is_err());
        assert!(sqlx::query("DELETE FROM audit_events").execute(&e.db).await.is_err());
        sqlx::query("ALTER TABLE audit_events DISABLE TRIGGER audit_events_append_only").execute(&e.db).await.unwrap();
        sqlx::query("UPDATE audit_events SET created_at = now() - interval '400 days' WHERE action = 'project.archived'").execute(&e.db).await.unwrap();
        sqlx::query("ALTER TABLE audit_events ENABLE TRIGGER audit_events_append_only").execute(&e.db).await.unwrap();
        assert_eq!(audit::purge(&e.db, 365).await.unwrap(), 1);
        assert!(e.events("project.archived").await.is_empty());

        // Account deletion is audited too.
        sqlx::query("UPDATE teammates SET password_hash = $2 WHERE id = $1")
            .bind(&e.outsider)
            .bind(auth::hash_password("correct horse battery").unwrap())
            .execute(&e.db)
            .await
            .unwrap();
        e.run(&e.outsider, "mutation($input: DeleteMyAccountInput!) { deleteMyAccount(input: $input) }",
            json!({ "input": { "password": "correct horse battery", "confirmation": "outsider@example.com" } })).await;
        assert_eq!(e.events("account.deleted").await.len(), 1);
    })
    .await;
}

fn zip_json(bytes: &[u8], name: &str) -> Value {
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut f = z
        .by_name(name)
        .unwrap_or_else(|_| panic!("{name} in the archive"));
    let mut s = String::new();
    f.read_to_string(&mut s).unwrap();
    serde_json::from_str(&s).unwrap()
}

#[tokio::test]
async fn workspace_and_personal_exports() {
    with_env(async |e| {
        let dir = std::env::temp_dir().join(format!("planio_sec_media_{}", planio_core::id::new_id("")));
        let media = Media::local(&dir).unwrap();
        // A private project of Alex that the admin (demo) isn't in, with a task.
        let hidden = e.project(&e.alex, &e.ws, "Alex secret", true).await;
        let visible = e.project(&e.demo, &e.ws, "Shared plan", false).await;
        let mine_private = e.project(&e.demo, &e.ws, "Demo private", true).await;

        // Only admins.
        let alex_req = e.err(&e.alex, "mutation($ws: ID!) { requestWorkspaceExport(workspaceId: $ws) { id } }", json!({ "ws": e.ws })).await;
        assert_eq!(alex_req, "FORBIDDEN");
        let d = e.run(&e.demo, "mutation($ws: ID!) { requestWorkspaceExport(workspaceId: $ws) { id status downloadPath } }", json!({ "ws": e.ws })).await;
        let id = s(&d["requestWorkspaceExport"]["id"]);
        assert_eq!(d["requestWorkspaceExport"]["status"], "queued");
        assert!(d["requestWorkspaceExport"]["downloadPath"].is_null());
        assert_eq!(
            e.err(&e.demo, "mutation($ws: ID!) { requestWorkspaceExport(workspaceId: $ws) { id } }", json!({ "ws": e.ws })).await,
            "CONFLICT"
        );
        assert_eq!(exports::run_pending(&e.db, &media).await.unwrap(), 1);
        let d = e.run(&e.demo, "query($ws: ID!) { workspaceExports(workspaceId: $ws) { id status progress downloadPath sizeBytes } }", json!({ "ws": e.ws })).await;
        let ex = &d["workspaceExports"][0];
        assert_eq!(ex["status"], "done");
        assert_eq!(ex["progress"], 100);
        assert_eq!(s(&ex["downloadPath"]), format!("/api/exports/{id}/download"));

        let row = exports::downloadable(&e.db, &e.demo, &id).await.unwrap();
        assert!(exports::downloadable(&e.db, &e.alex, &id).await.is_err());
        let bytes = media.storage.get_bytes(row.storage_key.as_deref().unwrap(), 1 << 30).await.unwrap().unwrap();
        let manifest = zip_json(&bytes, "manifest.json");
        assert_eq!(manifest["kind"], "workspace");
        let projects = zip_json(&bytes, "projects.json");
        let ids: Vec<String> = projects.as_array().unwrap().iter().map(|p| s(&p["id"])).collect();
        assert!(ids.contains(&visible) && ids.contains(&mine_private));
        assert!(!ids.contains(&hidden), "other people's private projects are left out");
        for f in ["workspace.json", "members.json", "tasks.json", "sections.json", "comments.json", "portfolios.json", "goals.json", "messages.json", "task_tags.json"] {
            assert!(zip_json(&bytes, f).is_array(), "{f}");
        }
        let members = zip_json(&bytes, "members.json");
        assert!(members.as_array().unwrap().iter().any(|m| m["email"] == seed::teammate::DEMO_EMAIL));
        let raw = String::from_utf8_lossy(&bytes);
        assert!(!raw.contains("password_hash") && !raw.contains("$argon2"));
        assert_eq!(e.events("export.requested").await.len(), 1);

        // Personal export: own data, no secrets.
        e.run(&e.alex, "mutation { requestPersonalExport { id } }", json!({})).await;
        exports::run_pending(&e.db, &media).await.unwrap();
        let d = e.run(&e.alex, "{ myDataExports { id status } }", json!({})).await;
        let pid = s(&d["myDataExports"][0]["id"]);
        let row = exports::downloadable(&e.db, &e.alex, &pid).await.unwrap();
        assert!(exports::downloadable(&e.db, &e.demo, &pid).await.is_err());
        let bytes = media.storage.get_bytes(row.storage_key.as_deref().unwrap(), 1 << 30).await.unwrap().unwrap();
        let profile = zip_json(&bytes, "profile.json");
        assert_eq!(profile[0]["id"], json!(e.alex));
        let sessions = zip_json(&bytes, "sessions.json");
        assert!(sessions.is_array());
        assert!(!String::from_utf8_lossy(&bytes).contains("refresh_token_hash"));

        // Expiry.
        sqlx::query("UPDATE data_exports SET expires_at = now() - interval '1 minute'").execute(&e.db).await.unwrap();
        assert_eq!(exports::purge_expired(&e.db, &media).await.unwrap(), 2);
        assert!(exports::downloadable(&e.db, &e.demo, &id).await.is_err());
        let _ = std::fs::remove_dir_all(dir);
    })
    .await;
}

#[tokio::test]
async fn guests_expiry_and_visibility() {
    with_env(async |e| {
        let (guest, _) = new_teammate(&e.db, "guest@example.com", "Guest").await;
        // Invite as guest with an end date; accepting copies it.
        let d = e.run(&e.demo, "mutation($input: CreateWorkspaceInviteInput!) { createWorkspaceInvite(input: $input) { invite { id } token } }",
            json!({ "input": { "workspaceId": e.ws, "email": "guest@example.com", "role": "GUEST", "requestId": "r" } })).await;
        let invite = s(&d["createWorkspaceInvite"]["invite"]["id"]);
        let token = s(&d["createWorkspaceInvite"]["token"]);
        let until = (chrono::Utc::now() + chrono::Duration::days(3)).to_rfc3339();
        assert_eq!(
            e.err(&e.alex, "mutation($id: ID!, $at: Time) { setInviteGuestExpiry(inviteId: $id, expiresAt: $at) }", json!({ "id": invite, "at": until })).await,
            "FORBIDDEN"
        );
        e.run(&e.demo, "mutation($id: ID!, $at: Time) { setInviteGuestExpiry(inviteId: $id, expiresAt: $at) }", json!({ "id": invite, "at": until })).await;
        e.run(&guest, "mutation($input: AcceptWorkspaceInviteInput!) { acceptWorkspaceInvite(input: $input) { id } }",
            json!({ "input": { "token": token, "requestId": "r" } })).await;
        let d = e.run(&e.demo, "query($ws: ID!) { workspaceGuests(workspaceId: $ws) { teammateId expiresAt projectCount } }", json!({ "ws": e.ws })).await;
        let g = d["workspaceGuests"].as_array().unwrap().iter().find(|g| g["teammateId"] == json!(guest)).cloned().unwrap();
        assert!(g["expiresAt"].is_string());
        assert_eq!(g["projectCount"], 0);

        // Guests only see projects they were added to.
        let open = e.project(&e.demo, &e.ws, "Open project", false).await;
        const PROJECTS: &str = "query($ws: ID!) { projects(where: { workspaceID: $ws }, first: 500) { edges { node { id } } } }";
        let ids = |d: &Value| -> Vec<String> {
            d["projects"]["edges"].as_array().unwrap().iter().map(|n| s(&n["node"]["id"])).collect()
        };
        let member_sees = ids(&e.run(&e.alex, PROJECTS, json!({ "ws": e.ws })).await);
        assert!(member_sees.contains(&open));
        assert!(ids(&e.run(&guest, PROJECTS, json!({ "ws": e.ws })).await).is_empty());
        e.run(&e.demo, "mutation($input: CreateProjectTeammateInput!) { createProjectTeammate(input: $input) { id } }",
            json!({ "input": { "projectId": open, "teammateId": guest, "role": "Member", "isOwner": false, "requestId": "r" } })).await;
        assert_eq!(ids(&e.run(&guest, PROJECTS, json!({ "ws": e.ws })).await), vec![open.clone()]);
        // A task of another project, by id: hidden.
        let other_task = e.one(
            "SELECT pt.task_id FROM project_tasks pt JOIN projects p ON p.id = pt.project_id WHERE p.workspace_id = $1 AND p.id <> $2 LIMIT 1",
            &[&e.ws, &open],
        ).await;
        let d = e.run(&guest, "query($id: ID!) { node(id: $id) { id } }", json!({ "id": other_task })).await;
        assert!(d["node"].is_null());

        // Only guests can expire; past dates refused.
        let past = (chrono::Utc::now() - chrono::Duration::days(1)).to_rfc3339();
        const SET: &str = "mutation($ws: ID!, $t: ID!, $at: Time) { setGuestAccessExpiry(workspaceId: $ws, teammateId: $t, expiresAt: $at) }";
        assert_eq!(e.err(&e.demo, SET, json!({ "ws": e.ws, "t": e.alex, "at": until })).await, "BAD_USER_INPUT");
        assert_eq!(e.err(&e.demo, SET, json!({ "ws": e.ws, "t": guest, "at": past })).await, "BAD_USER_INPUT");
        assert_eq!(e.err(&e.alex, SET, json!({ "ws": e.ws, "t": guest, "at": until })).await, "FORBIDDEN");
        e.run(&e.demo, SET, json!({ "ws": e.ws, "t": guest, "at": until })).await;

        // The job removes expired guests (and nobody else).
        assert!(guests::remove_expired(&e.db).await.unwrap().is_empty());
        sqlx::query("UPDATE guest_access_expirations SET expires_at = now() - interval '1 minute'").execute(&e.db).await.unwrap();
        let removed = guests::remove_expired(&e.db).await.unwrap();
        assert_eq!(removed, vec![(e.ws.clone(), guest.clone())]);
        assert_eq!(e.count("SELECT count(*) FROM workspace_teammates WHERE workspace_id = $1 AND teammate_id = $2", &[&e.ws, &guest]).await, 0);
        assert_eq!(e.count("SELECT count(*) FROM project_teammates WHERE teammate_id = $1", &[&guest]).await, 0);
    })
    .await;
}

#[tokio::test]
async fn tenant_isolation_and_idor_samples() {
    with_env(async |e| {
        let out = &e.outsider;
        let ows = &e.outsider_ws;
        // Generated reads: no other tenants' teammates, workspaces, projects, tasks.
        let d = e.run(out, "{ teammates(first: 500) { edges { node { email } } } }", json!({})).await;
        let emails: Vec<String> = d["teammates"]["edges"].as_array().unwrap().iter().map(|n| s(&n["node"]["email"])).collect();
        assert_eq!(emails, vec!["outsider@example.com".to_owned()]);
        let d = e.run(out, "{ workspaces(first: 50) { edges { node { id } } } }", json!({})).await;
        assert_eq!(d["workspaces"]["edges"].as_array().unwrap().len(), 1);
        let project = e.one("SELECT id FROM projects WHERE workspace_id = $1 AND NOT is_private LIMIT 1", &[&e.ws]).await;
        let task = e.one("SELECT pt.task_id FROM project_tasks pt WHERE pt.project_id = $1 LIMIT 1", &[&project]).await;
        for id in [&project, &task, &e.ws, &e.demo] {
            let d = e.run(out, "query($id: ID!) { node(id: $id) { id } }", json!({ "id": id })).await;
            assert!(d["node"].is_null(), "{id} leaked");
        }
        let d = e.run(out, "{ tasks(first: 500) { edges { node { id } } } }", json!({})).await;
        assert!(!d["tasks"]["edges"].as_array().unwrap().iter().any(|n| n["node"]["id"] == json!(task)));

        // Writes with another workspace's ids (passing one's own workspace).
        const UPDATE_TASK: &str = "mutation($input: UpdateTaskInput!) { updateTask(input: $input) { id } }";
        e.denied(out, UPDATE_TASK, json!({ "input": { "id": task, "name": "pwned", "workspaceId": ows, "requestId": "r" } })).await;
        // A subtask (not placed in a project itself) of the other workspace.
        let sub = e.one("SELECT t.id FROM tasks t JOIN project_tasks pt ON pt.task_id = t.task_parent_id JOIN projects p ON p.id = pt.project_id WHERE p.workspace_id = $1 LIMIT 1", &[&e.ws]).await;
        e.denied(out, UPDATE_TASK, json!({ "input": { "id": sub, "name": "pwned", "workspaceId": ows, "requestId": "r" } })).await;
        // Relinking another tenant's comments to one's own task.
        let own_task = {
            let d = e.run(out, "mutation($input: CreateTaskInput!) { createTask(input: $input) { id } }",
                json!({ "input": { "createdBy": out, "workspaceId": ows, "requestId": "r" } })).await;
            s(&d["createTask"]["id"])
        };
        let feed = e.one("SELECT f.id FROM task_feeds f JOIN project_tasks pt ON pt.task_id = f.task_id JOIN projects p ON p.id = pt.project_id WHERE p.workspace_id = $1 LIMIT 1", &[&e.ws]).await;
        e.denied(out, UPDATE_TASK, json!({ "input": { "id": own_task, "addTaskFeedIDs": [feed], "workspaceId": ows, "requestId": "r" } })).await;
        e.denied(out, UPDATE_TASK, json!({ "input": { "id": own_task, "taskParentId": task, "workspaceId": ows, "requestId": "r" } })).await;
        e.denied(out, UPDATE_TASK, json!({ "input": { "id": own_task, "assigneeId": e.demo, "workspaceId": ows, "requestId": "r" } })).await;
        e.denied(out, UPDATE_TASK, json!({ "input": { "id": own_task, "createdBy": e.demo, "workspaceId": ows, "requestId": "r" } })).await;
        // Creating tasks as someone else.
        e.denied(out, "mutation($input: CreateTaskInput!) { createTask(input: $input) { id } }",
            json!({ "input": { "createdBy": e.demo, "workspaceId": ows, "requestId": "r" } })).await;
        // Pointing one's own placement at a foreign task.
        let own_pt = {
            let p = e.project(out, ows, "Mine", false).await;
            let section = e.one("SELECT id FROM project_task_sections WHERE project_id = $1 LIMIT 1", &[&p]).await;
            let d = e.run(out, "mutation($input: CreateProjectTaskInput!) { createProjectTask(input: $input) { id } }",
                json!({ "input": { "projectId": p, "projectTaskSectionId": section, "createdBy": out, "workspaceId": ows, "requestId": "r" } })).await;
            s(&d["createProjectTask"]["id"])
        };
        e.denied(out, "mutation($input: UpdateProjectTaskInput!) { updateProjectTask(input: $input) { id } }",
            json!({ "input": { "id": own_pt, "taskId": task, "workspaceId": ows, "requestId": "r" } })).await;
        // Comments, collaborators, projects, invites, policy, tags of another workspace.
        e.denied(out, "mutation($input: CreateTaskFeedInput!) { createTaskFeed(input: $input) { id } }",
            json!({ "input": { "taskId": task, "teammateId": out, "description": {"type": "doc"}, "workspaceId": ows, "requestId": "r" } })).await;
        e.denied(out, "mutation($input: CreateTaskCollaboratorInput!) { createTaskCollaborator(input: $input) { id } }",
            json!({ "input": { "taskId": task, "teammateId": out, "workspaceId": ows, "requestId": "r" } })).await;
        e.denied(out, "mutation($input: SetProjectPrivacyInput!) { setProjectPrivacy(input: $input) { id } }",
            json!({ "input": { "id": project, "isPrivate": true, "requestId": "r" } })).await;
        e.denied(out, "mutation($input: ProjectActionInput!) { archiveProject(input: $input) { id } }",
            json!({ "input": { "id": project, "requestId": "r" } })).await;
        e.denied(out, "mutation($input: CreateWorkspaceInviteInput!) { createWorkspaceInvite(input: $input) { token } }",
            json!({ "input": { "workspaceId": e.ws, "email": "x@example.com", "role": "ADMIN", "requestId": "r" } })).await;
        e.denied(out, "mutation($input: UpdateWorkspaceSecurityPolicyInput!) { updateWorkspaceSecurityPolicy(input: $input) { requireTwoFactor } }",
            json!({ "input": { "workspaceId": e.ws, "requireTwoFactor": false } })).await;
        let tag = e.one("SELECT id FROM tags WHERE workspace_id = $1 LIMIT 1", &[&e.ws]).await;
        e.denied(out, "mutation($input: UpdateTagInput!) { updateTag(input: $input) { id } }",
            json!({ "input": { "id": tag, "name": "pwned", "requestId": "r" } })).await;
        assert_ne!(e.one("SELECT name FROM tags WHERE id = $1", &[&tag]).await, "pwned");
        e.denied(out, "mutation($input: CreateTagInput!) { createTag(input: $input) { id } }",
            json!({ "input": { "name": "x", "workspaceId": e.ws, "requestId": "r" } })).await;
        e.denied(out, "query($ws: ID!) { workspaceExports(workspaceId: $ws) { id } }", json!({ "ws": e.ws })).await;

        // The sign-in email only changes through changeMyEmail.
        const UPDATE_ME: &str = "mutation($input: UpdateMeInput!) { updateMe(input: $input) { email } }";
        assert_eq!(e.err(out, UPDATE_ME, json!({ "input": { "id": out, "email": "new@example.com" } })).await, "BAD_USER_INPUT");
        const CHANGE: &str = "mutation($input: ChangeMyEmailInput!) { changeMyEmail(input: $input) }";
        assert_eq!(e.err(out, CHANGE, json!({ "input": { "newEmail": "new@example.com", "password": "nope nope" } })).await, "BAD_USER_INPUT");
        assert_eq!(e.err(out, CHANGE, json!({ "input": { "newEmail": seed::teammate::DEMO_EMAIL, "password": "correct horse battery" } })).await, "CONFLICT");
        let d = e.run(out, CHANGE, json!({ "input": { "newEmail": "New@Example.com", "password": "correct horse battery" } })).await;
        assert_eq!(d["changeMyEmail"], "new@example.com");
        assert_eq!(e.events("account.email_changed").await.len(), 1);
    })
    .await;
}
