//! Integration tests for the preferences group: preferences (partial updates,
//! validation, live sync), password change, sessions and account deletion.
//!
//! Needs Postgres: set `PLANIO_TEST_DATABASE_URL` to a server URL whose user
//! may create databases. One temporary database (`planio_prefs_<ulid>`) is
//! created, seeded and dropped. Skipped without the variable.

use std::time::Duration;

use async_graphql::{Request, Response, Variables};
use futures::StreamExt;
use planio_api::{PlanioSchema, Viewer, build_schema, domains::preferences::ViewerSession};
use planio_core::{
    auth::{self, AuthKeys},
    db::Db,
    events::EventBus,
    id::{Prefixed, new_id},
    models, onboarding,
    seed::{DEFAULT_DEMO_PASSWORD, teammate::DEMO_EMAIL},
};
use serde_json::{Value, json};

struct TempDb {
    admin: String,
    name: String,
    db: Db,
}

impl TempDb {
    async fn new() -> Option<Self> {
        let url = std::env::var("PLANIO_TEST_DATABASE_URL").ok()?;
        let server = url.trim_end_matches('/').to_owned();
        let (base, admin) = match server.rsplit_once('/') {
            Some((b, db)) if !db.contains('@') && !b.ends_with('/') && !db.is_empty() => {
                (b.to_owned(), server.clone())
            }
            _ => (server.clone(), format!("{server}/postgres")),
        };
        let name = new_id("planio_prefs_").to_lowercase();
        let pool = sqlx::PgPool::connect(&admin).await.expect("connect admin");
        sqlx::query(sqlx::AssertSqlSafe(format!(r#"CREATE DATABASE "{name}""#)))
            .execute(&pool)
            .await
            .expect("create database");
        pool.close().await;
        let db = planio_core::db::connect(&format!("{base}/{name}"))
            .await
            .expect("connect");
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

struct Env {
    schema: PlanioSchema,
    db: Db,
    keys: AuthKeys,
    me: String,
}

impl Env {
    async fn new(db: Db) -> Self {
        planio_core::seed::run(&db).await.expect("seed");
        let me: String = sqlx::query_scalar("SELECT id FROM teammates WHERE email = $1")
            .bind(DEMO_EMAIL)
            .fetch_one(&db)
            .await
            .unwrap();
        Self {
            schema: build_schema(db.clone(), EventBus::new()),
            db,
            keys: AuthKeys::new(&[7u8; 32]).unwrap(),
            me,
        }
    }

    fn request(viewer: &str, session: Option<&str>, query: &str, vars: Value) -> Request {
        let mut r = Request::new(query)
            .variables(Variables::from_json(vars))
            .data(Viewer {
                teammate_id: Some(viewer.to_owned()),
            });
        if let Some(s) = session {
            r = r.data(ViewerSession(s.to_owned()));
        }
        r
    }

    async fn exec(&self, viewer: &str, session: Option<&str>, q: &str, vars: Value) -> Response {
        self.schema
            .execute(Self::request(viewer, session, q, vars))
            .await
    }

    async fn ok(&self, viewer: &str, session: Option<&str>, q: &str, vars: Value) -> Value {
        let res = self.exec(viewer, session, q, vars).await;
        assert!(res.errors.is_empty(), "{q}\n=> {:?}", res.errors);
        res.data.into_json().unwrap()
    }

    async fn fails(&self, viewer: &str, session: Option<&str>, q: &str, vars: Value) -> String {
        let res = self.exec(viewer, session, q, vars).await;
        assert!(!res.errors.is_empty(), "expected an error: {q}");
        res.errors[0]
            .extensions
            .as_ref()
            .and_then(|e| e.get("code"))
            .map(|v| v.to_string().trim_matches('"').to_owned())
            .unwrap_or_default()
    }

    /// A new session id for `teammate`.
    async fn session(&self, teammate: &str, ua: &str) -> String {
        let t = auth::create_session(&self.db, &self.keys, teammate, Some(ua))
            .await
            .unwrap();
        t.refresh_token.split_once('.').unwrap().0.to_owned()
    }

    /// A fresh teammate with a password and a personal workspace.
    async fn teammate(&self, email: &str) -> String {
        let id = models::Teammate::new_id();
        sqlx::query(
            "INSERT INTO teammates (id, name, image, email, password_hash) VALUES ($1, 'Pat', '', $2, $3)",
        )
        .bind(&id)
        .bind(email)
        .bind(auth::hash_password("pat-password-1").unwrap())
        .execute(&self.db)
        .await
        .unwrap();
        onboarding::provision_teammate(&self.db, &id, "Pat")
            .await
            .unwrap();
        id
    }

    async fn count(&self, sql: &str, id: &str) -> i64 {
        sqlx::query_scalar(sqlx::AssertSqlSafe(sql.to_owned()))
            .bind(id)
            .fetch_one(&self.db)
            .await
            .unwrap()
    }
}

const MY_PREFS: &str = "{ myPreferences { schemaVersion theme density fontSize weekStart timeFormat dateFormat landingPage defaultMyTasksView hiddenSidebarSections shortcutsEnabled inboxNotifications { assigned likes dueSoon } defaultLayout { sortCode columns { kind disabled width order } } } }";
const UPDATE: &str = "mutation($input: UpdateMyPreferencesInput!) { updateMyPreferences(input: $input) { theme density fontSize weekStart timeFormat hiddenSidebarSections inboxNotifications { assigned likes } defaultLayout { sortCode savedAt columns { kind } } } }";
const SESSIONS: &str = "{ mySessions { id device userAgent current createdAt lastUsedAt } }";
const CHANGE_PASSWORD: &str = "mutation($input: ChangeMyPasswordInput!) { changeMyPassword(input: $input) { revokedSessions } }";
const DELETE: &str = "mutation($input: DeleteMyAccountInput!) { deleteMyAccount(input: $input) }";

#[tokio::test]
async fn preferences_api() {
    let Some(tmp) = TempDb::new().await else {
        eprintln!("PLANIO_TEST_DATABASE_URL not set; skipping");
        return;
    };
    let env = Env::new(tmp.db.clone()).await;
    let outcome = std::panic::AssertUnwindSafe(async {
        preferences(&env).await;
        live_sync(&env).await;
        sessions(&env).await;
        password(&env).await;
        delete_account(&env).await;
    });
    let res = futures::FutureExt::catch_unwind(outcome).await;
    tmp.drop().await;
    if let Err(e) = res {
        std::panic::resume_unwind(e);
    }
}

async fn preferences(env: &Env) {
    let me = env.me.as_str();
    // Defaults before anything is saved.
    let d = env.ok(me, None, MY_PREFS, json!({})).await;
    let p = &d["myPreferences"];
    assert_eq!(p["schemaVersion"], 1);
    assert_eq!(p["theme"], "LIGHT");
    assert_eq!(p["density"], "COMFORTABLE");
    assert_eq!(p["fontSize"], 16);
    assert_eq!(p["weekStart"], "SUNDAY");
    assert_eq!(p["timeFormat"], "TWELVE_HOUR");
    assert_eq!(p["landingPage"], "HOME");
    assert_eq!(p["shortcutsEnabled"], true);
    assert_eq!(p["inboxNotifications"]["likes"], true);
    assert_eq!(p["defaultLayout"], Value::Null);

    // Partial update: only the given fields change.
    let d = env
        .ok(
            me,
            None,
            UPDATE,
            json!({ "input": { "theme": "DARK", "weekStart": "MONDAY", "requestId": "r1" } }),
        )
        .await;
    assert_eq!(d["updateMyPreferences"]["theme"], "DARK");
    assert_eq!(d["updateMyPreferences"]["density"], "COMFORTABLE");
    let d = env
        .ok(
            me,
            None,
            UPDATE,
            json!({ "input": {
                "density": "COMPACT",
                "timeFormat": "TWENTY_FOUR_HOUR",
                "hiddenSidebarSections": ["FAVORITES", "SAVED_SEARCHES"],
                "inboxNotifications": { "likes": false },
                "defaultLayout": {
                    "columns": [{ "kind": "DUE_DATE", "disabled": false, "width": "120px", "order": 1 }],
                    "sortCode": "DUE_DATE", "completedCode": "INCOMPLETE",
                    "savedAt": "2026-11-21T00:00:00Z", "appliedTo": []
                },
                "requestId": "r1"
            } }),
        )
        .await;
    let p = &d["updateMyPreferences"];
    assert_eq!(p["theme"], "DARK", "kept from the previous update");
    assert_eq!(p["weekStart"], "MONDAY");
    assert_eq!(p["density"], "COMPACT");
    assert_eq!(p["inboxNotifications"]["likes"], false);
    assert_eq!(p["inboxNotifications"]["assigned"], true);
    assert_eq!(p["defaultLayout"]["sortCode"], "DUE_DATE");
    assert_eq!(
        p["hiddenSidebarSections"],
        json!(["FAVORITES", "SAVED_SEARCHES"])
    );
    // Persisted.
    let d = env.ok(me, None, MY_PREFS, json!({})).await;
    assert_eq!(d["myPreferences"]["timeFormat"], "TWENTY_FOUR_HOUR");
    assert_eq!(
        d["myPreferences"]["defaultLayout"]["columns"][0]["width"],
        "120px"
    );
    // Clearing the layout.
    let d = env
        .ok(
            me,
            None,
            UPDATE,
            json!({ "input": { "clearDefaultLayout": true, "requestId": "r1" } }),
        )
        .await;
    assert_eq!(d["updateMyPreferences"]["defaultLayout"], Value::Null);

    // Validation.
    let code = env
        .fails(
            me,
            None,
            UPDATE,
            json!({ "input": { "fontSize": 40, "requestId": "r1" } }),
        )
        .await;
    assert_eq!(code, "BAD_USER_INPUT");
    let code = env
        .fails(
            me,
            None,
            UPDATE,
            json!({ "input": { "defaultMyTasksView": "OVERVIEW", "requestId": "r1" } }),
        )
        .await;
    assert_eq!(code, "BAD_USER_INPUT");

    // Each teammate has their own.
    let other = env.teammate("prefs-other@example.com").await;
    let d = env.ok(&other, None, MY_PREFS, json!({})).await;
    assert_eq!(d["myPreferences"]["theme"], "LIGHT");

    // Signed out: refused.
    let res = env
        .schema
        .execute(Request::new(MY_PREFS).data(Viewer::default()))
        .await;
    assert!(!res.errors.is_empty());
}

async fn live_sync(env: &Env) {
    let me = env.me.as_str();
    let sub = "subscription($requestId: String!) { myPreferencesUpdated(requestId: $requestId) { theme accent } }";
    let mut other_tab =
        env.schema
            .execute_stream(Env::request(me, None, sub, json!({ "requestId": "tab-b" })));
    let mut same_tab =
        env.schema
            .execute_stream(Env::request(me, None, sub, json!({ "requestId": "tab-a" })));
    // Let both register on the bus.
    assert!(
        tokio::time::timeout(Duration::from_millis(300), other_tab.next())
            .await
            .is_err()
    );
    env.ok(
        me,
        None,
        UPDATE,
        json!({ "input": { "theme": "SYSTEM", "accent": "PURPLE", "requestId": "tab-a" } }),
    )
    .await;
    let ev = tokio::time::timeout(Duration::from_secs(5), other_tab.next())
        .await
        .expect("other tab gets the change")
        .unwrap();
    assert!(ev.errors.is_empty(), "{:?}", ev.errors);
    let ev = ev.data.into_json().unwrap();
    assert_eq!(ev["myPreferencesUpdated"]["theme"], "SYSTEM");
    assert_eq!(ev["myPreferencesUpdated"]["accent"], "PURPLE");
    // The sender's own tab skips its echo.
    assert!(
        tokio::time::timeout(Duration::from_millis(300), same_tab.next())
            .await
            .is_err()
    );
}

async fn sessions(env: &Env) {
    let pat = env.teammate("sessions@example.com").await;
    let a = env
        .session(
            &pat,
            "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) Chrome/131.0 Safari/537.36",
        )
        .await;
    let b = env
        .session(&pat, "Mozilla/5.0 (Windows NT 10.0) Firefox/120.0")
        .await;
    let c = env.session(&pat, "curl/8.0").await;
    // Someone else's session.
    let theirs = env.session(&env.me, "curl/8.0").await;

    let d = env.ok(&pat, Some(&a), SESSIONS, json!({})).await;
    let list = d["mySessions"].as_array().unwrap();
    assert_eq!(list.len(), 3, "only the viewer's own sessions");
    let current: Vec<&Value> = list.iter().filter(|s| s["current"] == true).collect();
    assert_eq!(current.len(), 1);
    assert_eq!(current[0]["id"], a.as_str());
    assert_eq!(current[0]["device"], "Chrome on macOS");
    assert!(list.iter().any(|s| s["device"] == "Firefox on Windows"));

    // Refreshing marks a session as used.
    sqlx::query("UPDATE sessions SET last_used_at = now() - interval '1 day' WHERE id = $1")
        .bind(&b)
        .execute(&env.db)
        .await
        .unwrap();
    let before: chrono::DateTime<chrono::Utc> =
        sqlx::query_scalar("SELECT last_used_at FROM sessions WHERE id = $1")
            .bind(&b)
            .fetch_one(&env.db)
            .await
            .unwrap();
    let secret: String = {
        let t = auth::create_session(&env.db, &env.keys, &pat, None)
            .await
            .unwrap();
        t.refresh_token
    };
    auth::refresh_session(&env.db, &env.keys, &secret)
        .await
        .unwrap();
    let after: chrono::DateTime<chrono::Utc> =
        sqlx::query_scalar("SELECT last_used_at FROM sessions WHERE id = $1")
            .bind(secret.split_once('.').unwrap().0)
            .fetch_one(&env.db)
            .await
            .unwrap();
    assert!(after > before);

    // Revoke one; someone else's can't be revoked.
    let q = "mutation($id: ID!) { revokeMySession(id: $id) }";
    env.ok(&pat, Some(&a), q, json!({ "id": b })).await;
    let code = env.fails(&pat, Some(&a), q, json!({ "id": theirs })).await;
    assert_eq!(code, "NOT_FOUND");
    let d = env.ok(&pat, Some(&a), SESSIONS, json!({})).await;
    assert!(
        !d["mySessions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["id"] == b.as_str())
    );

    // Sign out the others: only the current one stays.
    let d = env
        .ok(
            &pat,
            Some(&a),
            "mutation { revokeMyOtherSessions }",
            json!({}),
        )
        .await;
    assert_eq!(d["revokeMyOtherSessions"], 2, "c and the refreshed one");
    let d = env.ok(&pat, Some(&a), SESSIONS, json!({})).await;
    let ids: Vec<&str> = d["mySessions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, vec![a.as_str()]);
    assert!(
        auth::refresh_session(&env.db, &env.keys, &secret)
            .await
            .is_err(),
        "a revoked session can't refresh"
    );
    let _ = c;
    // Without a known current session the call is refused.
    let code = env
        .fails(&pat, None, "mutation { revokeMyOtherSessions }", json!({}))
        .await;
    assert_eq!(code, "BAD_USER_INPUT");
}

async fn password(env: &Env) {
    let pat = env.teammate("password@example.com").await;
    let a = env.session(&pat, "curl/8.0").await;
    let b = env.session(&pat, "curl/8.0").await;
    let wrong = env
        .fails(
            &pat,
            Some(&a),
            CHANGE_PASSWORD,
            json!({ "input": { "currentPassword": "nope-nope", "newPassword": "brand-new-pass" } }),
        )
        .await;
    assert_eq!(wrong, "BAD_USER_INPUT");
    assert!(
        auth::authenticate(&env.db, "password@example.com", "pat-password-1")
            .await
            .is_ok(),
        "unchanged after a wrong current password"
    );
    let short = env
        .fails(
            &pat,
            Some(&a),
            CHANGE_PASSWORD,
            json!({ "input": { "currentPassword": "pat-password-1", "newPassword": "short" } }),
        )
        .await;
    assert_eq!(short, "BAD_USER_INPUT");

    let d = env
        .ok(
            &pat,
            Some(&a),
            CHANGE_PASSWORD,
            json!({ "input": { "currentPassword": "pat-password-1", "newPassword": "brand-new-pass" } }),
        )
        .await;
    assert_eq!(d["changeMyPassword"]["revokedSessions"], 1);
    assert!(
        auth::authenticate(&env.db, "password@example.com", "brand-new-pass")
            .await
            .is_ok()
    );
    assert!(
        auth::authenticate(&env.db, "password@example.com", "pat-password-1")
            .await
            .is_err()
    );
    let active = |id: String| async move {
        env.count(
            "SELECT count(*) FROM sessions WHERE id = $1 AND revoked_at IS NULL",
            &id,
        )
        .await
    };
    assert_eq!(active(a.clone()).await, 1, "the current session stays");
    assert_eq!(active(b.clone()).await, 0, "other sessions are signed out");
}

async fn delete_account(env: &Env) {
    let me = env.me.as_str();
    // The demo user is the only owner of the demo workspace, which has members.
    let d = env
        .ok(
            me,
            None,
            "{ myAccountDeletionBlockers { workspaceId name otherMembers } }",
            json!({}),
        )
        .await;
    let blockers = d["myAccountDeletionBlockers"].as_array().unwrap().clone();
    assert!(!blockers.is_empty());
    assert!(blockers[0]["otherMembers"].as_i64().unwrap() >= 1);
    let res = env
        .exec(
            me,
            None,
            DELETE,
            json!({ "input": { "password": DEFAULT_DEMO_PASSWORD, "confirmation": DEMO_EMAIL } }),
        )
        .await;
    assert_eq!(
        res.errors[0]
            .extensions
            .as_ref()
            .and_then(|e| e.get("code"))
            .map(|v| v.to_string()),
        Some("\"CONFLICT\"".into())
    );
    assert!(
        res.errors[0].message.contains("only owner"),
        "{}",
        res.errors[0].message
    );
    assert_eq!(
        env.count(
            "SELECT count(*) FROM teammates WHERE id = $1 AND name <> 'Deleted user'",
            me
        )
        .await,
        1
    );

    // A member (not owner) of the demo workspace can leave for good.
    let ws: String = blockers[0]["workspaceId"].as_str().unwrap().to_owned();
    let pat = env.teammate("leaver@example.com").await;
    onboarding::join_workspace(&env.db, &pat, &ws)
        .await
        .unwrap();
    let s = env.session(&pat, "curl/8.0").await;
    env.ok(
        &pat,
        Some(&s),
        UPDATE,
        json!({ "input": { "theme": "DARK", "requestId": "x" } }),
    )
    .await;
    // Wrong confirmation / password are refused.
    let code = env
        .fails(
            &pat,
            Some(&s),
            DELETE,
            json!({ "input": { "password": "pat-password-1", "confirmation": "nope" } }),
        )
        .await;
    assert_eq!(code, "BAD_USER_INPUT");
    let code = env
        .fails(
            &pat,
            Some(&s),
            DELETE,
            json!({ "input": { "password": "wrong-password", "confirmation": "leaver@example.com" } }),
        )
        .await;
    assert_eq!(code, "BAD_USER_INPUT");

    // Their own personal workspace has no other members, so it doesn't block.
    let d = env
        .ok(
            &pat,
            Some(&s),
            DELETE,
            json!({ "input": { "password": "pat-password-1", "confirmation": "LEAVER@example.com" } }),
        )
        .await;
    assert_eq!(d["deleteMyAccount"], true);
    let row: (String, String, String, Option<String>) =
        sqlx::query_as("SELECT name, email, image, password_hash FROM teammates WHERE id = $1")
            .bind(&pat)
            .fetch_one(&env.db)
            .await
            .unwrap();
    assert_eq!(row.0, "Deleted user");
    assert!(row.1.ends_with("@deleted.planio.invalid"));
    assert!(row.2.is_empty() && row.3.is_none());
    for sql in [
        "SELECT count(*) FROM sessions WHERE teammate_id = $1",
        "SELECT count(*) FROM teammate_preferences WHERE teammate_id = $1",
        "SELECT count(*) FROM workspace_teammates WHERE teammate_id = $1",
        "SELECT count(*) FROM favorite_workspaces WHERE teammate_id = $1",
        "SELECT count(*) FROM tasks WHERE assignee_id = $1",
    ] {
        assert_eq!(env.count(sql, &pat).await, 0, "{sql}");
    }
    assert!(
        auth::authenticate(&env.db, "leaver@example.com", "pat-password-1")
            .await
            .is_err()
    );

    // Once another member is an owner too, the demo user may delete theirs.
    sqlx::query(
        "UPDATE workspace_teammates SET is_owner = true WHERE workspace_id = $1 AND teammate_id <> $2",
    )
    .bind(&ws)
    .bind(me)
    .execute(&env.db)
    .await
    .unwrap();
    let d = env
        .ok(
            me,
            None,
            "{ myAccountDeletionBlockers { workspaceId } }",
            json!({}),
        )
        .await;
    assert!(
        !d["myAccountDeletionBlockers"]
            .as_array()
            .unwrap()
            .iter()
            .any(|b| b["workspaceId"] == ws.as_str())
    );
}
