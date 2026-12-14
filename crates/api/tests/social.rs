//! Integration tests for the social / task-detail group (likes, feed, feed
//! likes, collaborators, task tags, task files, mentions, me).
//!
//! Needs Postgres: set `PLANIO_TEST_DATABASE_URL` to a server URL whose user
//! may create databases (e.g. `postgres://planio:planio@localhost:5433/`).
//! One temporary database (`planio_social_<ulid>`) is created, seeded with
//! `planio_core::seed::run`, and dropped at the end. Skipped without the
//! variable. The app's documents for these operations (`tests/documents`) are
//! run too.

mod documents;

use std::time::Duration;

use async_graphql::{Request, Response, Variables};
use futures::{FutureExt, StreamExt, stream::BoxStream};
use planio_api::{PlanioSchema, Viewer, build_schema};
use planio_core::{
    db::Db,
    events::EventBus,
    id::{Prefixed, new_id},
    models,
    repo::social::files,
};
use serde_json::{Value, json};

/// A valid 1×1 PNG (uploads are decoded and re-encoded).
const TINY_PNG: &[u8] = b"\x89\x50\x4e\x47\x0d\x0a\x1a\x0a\x00\x00\x00\x0d\x49\x48\x44\x52\x00\x00\x00\x01\x00\x00\x00\x01\x08\x02\x00\x00\x00\x90\x77\x53\xde\x00\x00\x00\x0c\x49\x44\x41\x54\x78\x9c\x63\xf8\xcf\xc0\x00\x00\x03\x01\x01\x00\xc9\xfe\x92\xef\x00\x00\x00\x00\x49\x45\x4e\x44\xae\x42\x60\x82";

// ---------------------------------------------------------------- harness

struct TempDb {
    admin: String,
    name: String,
    db: Db,
}

impl TempDb {
    async fn new() -> Option<Self> {
        let url = std::env::var("PLANIO_TEST_DATABASE_URL").ok()?;
        let (base, dbname) = url
            .trim_end_matches('/')
            .rsplit_once('/')
            .expect("database url");
        // A bare server URL (`postgres://u:p@host:port/`) connects to `postgres`.
        let (base, admin) = if base.ends_with(':') || base.ends_with('/') || dbname.contains('@') {
            let server = url.trim_end_matches('/').to_owned();
            (server.clone(), format!("{server}/postgres"))
        } else {
            (base.to_owned(), url.clone())
        };
        let name = new_id("planio_social_").to_lowercase();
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

/// Seeded ids used across scenarios.
struct Env {
    schema: PlanioSchema,
    bus: EventBus,
    db: Db,
    /// The demo user.
    me: String,
    /// Another member of the demo workspace.
    mate: String,
    /// A teammate outside the workspace.
    outsider: String,
    ws: String,
    project: String,
    task: String,
    task2: String,
    tags: Vec<String>,
    file_type: String,
}

impl Env {
    async fn new(db: Db) -> Self {
        planio_core::seed::run(&db).await.expect("seed");
        let me: String = sqlx::query_scalar("SELECT id FROM teammates WHERE email = $1")
            .bind(planio_core::seed::teammate::DEMO_EMAIL)
            .fetch_one(&db)
            .await
            .unwrap();
        let tasks: Vec<(String, String, String)> = sqlx::query_as(
            r#"SELECT pt.task_id, p.id, p.workspace_id FROM project_tasks pt
                 JOIN projects p ON p.id = pt.project_id
                 JOIN workspace_teammates wt ON wt.workspace_id = p.workspace_id AND wt.teammate_id = $1
               ORDER BY pt.created_at, pt.id LIMIT 2"#,
        )
        .bind(&me)
        .fetch_all(&db)
        .await
        .unwrap();
        assert_eq!(
            tasks.len(),
            2,
            "seed has project tasks in the demo workspace"
        );
        let (task, project, ws) = tasks[0].clone();
        let task2 = tasks[1].0.clone();
        assert_eq!(tasks[1].2, ws);
        let mate: String = sqlx::query_scalar(
            "SELECT teammate_id FROM workspace_teammates WHERE workspace_id = $1 AND teammate_id <> $2 ORDER BY teammate_id LIMIT 1",
        )
        .bind(&ws)
        .bind(&me)
        .fetch_one(&db)
        .await
        .unwrap();
        let tags: Vec<String> =
            sqlx::query_scalar("SELECT id FROM tags WHERE workspace_id = $1 ORDER BY id LIMIT 2")
                .bind(&ws)
                .fetch_all(&db)
                .await
                .unwrap();
        assert_eq!(tags.len(), 2, "seed has tags");
        let file_type: String =
            sqlx::query_scalar("SELECT id FROM file_types WHERE type_code = 'IMAGE'")
                .fetch_one(&db)
                .await
                .unwrap();
        let outsider = models::Teammate::new_id();
        sqlx::query("INSERT INTO teammates (id, name, image, email) VALUES ($1, 'Out Sider', '', 'outsider@example.com')")
            .bind(&outsider)
            .execute(&db)
            .await
            .unwrap();
        let bus = EventBus::new();
        let schema = build_schema(db.clone(), bus.clone());
        Self {
            schema,
            bus,
            db,
            me,
            mate,
            outsider,
            ws,
            project,
            task,
            task2,
            tags,
            file_type,
        }
    }

    fn request(viewer: Option<&str>, query: &str, vars: Value) -> Request {
        Request::new(query)
            .variables(Variables::from_json(vars))
            .data(Viewer {
                teammate_id: viewer.map(str::to_owned),
            })
    }

    async fn exec(&self, viewer: Option<&str>, query: &str, vars: Value) -> Response {
        self.schema
            .execute(Self::request(viewer, query, vars))
            .await
    }

    /// Run as `viewer`, assert success, return `data`.
    async fn ok(&self, viewer: &str, query: &str, vars: Value) -> Value {
        let res = self.exec(Some(viewer), query, vars).await;
        assert!(res.errors.is_empty(), "{query}\n=> {:?}", res.errors);
        res.data.into_json().unwrap()
    }

    /// Run as `viewer`, assert it failed, return the error `code`.
    async fn fails(&self, viewer: Option<&str>, query: &str, vars: Value) -> String {
        let res = self.exec(viewer, query, vars).await;
        assert!(!res.errors.is_empty(), "expected an error: {query}");
        error_code(&res)
    }

    /// Start a subscription and wait until it is registered on the bus.
    async fn subscribe(
        &self,
        viewer: &str,
        query: &str,
        vars: Value,
    ) -> BoxStream<'static, Response> {
        let mut s = self
            .schema
            .execute_stream(Self::request(Some(viewer), query, vars));
        if let Ok(first) = tokio::time::timeout(Duration::from_millis(300), s.next()).await {
            panic!("subscription ended early: {:?}", first.map(|r| r.errors));
        }
        s
    }

    /// Start a subscription that must be refused; returns the error code.
    async fn subscribe_fails(&self, viewer: &str, query: &str, vars: Value) -> String {
        let mut s = self
            .schema
            .execute_stream(Self::request(Some(viewer), query, vars));
        let res = tokio::time::timeout(Duration::from_secs(5), s.next())
            .await
            .expect("refused subscription answers")
            .expect("an error response");
        assert!(
            !res.errors.is_empty(),
            "expected the subscription to be refused"
        );
        error_code(&res)
    }

    async fn count(&self, sql: &str, id: &str) -> i64 {
        sqlx::query_scalar(sqlx::AssertSqlSafe(sql.to_owned()))
            .bind(id)
            .fetch_one(&self.db)
            .await
            .unwrap()
    }
}

fn error_code(res: &Response) -> String {
    res.errors[0]
        .extensions
        .as_ref()
        .and_then(|e| e.get("code"))
        .map(|v| v.to_string().trim_matches('"').to_owned())
        .unwrap_or_else(|| format!("no code: {}", res.errors[0].message))
}

async fn next_event(s: &mut BoxStream<'static, Response>) -> Value {
    let res = tokio::time::timeout(Duration::from_secs(5), s.next())
        .await
        .expect("an event within 5s")
        .expect("stream open");
    assert!(res.errors.is_empty(), "{:?}", res.errors);
    res.data.into_json().unwrap()
}

async fn no_event(s: &mut BoxStream<'static, Response>) {
    if let Ok(ev) = tokio::time::timeout(Duration::from_millis(400), s.next()).await {
        panic!("unexpected event: {:?}", ev.map(|r| r.data));
    }
}

/// Subscriptions to the same topic from another client and from the sender.
struct Pair {
    other: BoxStream<'static, Response>,
    same: BoxStream<'static, Response>,
}

impl Pair {
    /// `field(<arg>: $v, requestId: …)` with `$v: ID!` bound to `value`.
    async fn new(env: &Env, field: &str, arg: &str, selection: &str, value: &str) -> Self {
        let doc = |rid: &str| {
            format!(
                "subscription($v: ID!) {{ {field}({arg}: $v, requestId: \"{rid}\") {selection} }}"
            )
        };
        let vars = json!({ "v": value });
        let other = env
            .subscribe(&env.me, &doc("other-tab"), vars.clone())
            .await;
        let same = env.subscribe(&env.me, &doc("req-1"), vars).await;
        Pair { other, same }
    }

    /// The other client gets the event; the sender's own `requestId` is filtered.
    async fn expect(&mut self, field: &str) -> Value {
        let v = next_event(&mut self.other).await;
        no_event(&mut self.same).await;
        v[field].clone()
    }
}

#[tokio::test]
async fn social_api() {
    let Some(tmp) = TempDb::new().await else {
        eprintln!("social: PLANIO_TEST_DATABASE_URL not set; skipped");
        return;
    };
    let result = std::panic::AssertUnwindSafe(async {
        let env = Env::new(tmp.db.clone()).await;
        me(&env).await;
        task_likes(&env).await;
        feed_round_trip(&env).await;
        feed_likes(&env).await;
        collaborators(&env).await;
        task_tags(&env).await;
        mentions(&env).await;
        file_storage(&env).await;
        delete_files(&env).await;
        app_documents(&env).await;
    })
    .catch_unwind()
    .await;
    tmp.drop().await;
    if let Err(panic) = result {
        std::panic::resume_unwind(panic);
    }
}

// ---------------------------------------------------------------- me

async fn me(env: &Env) {
    const ME: &str = "{ me { id name image email createdAt updatedAt } }";
    let anon = env.exec(None, ME, json!({})).await;
    assert!(anon.errors.is_empty());
    assert_eq!(anon.data.into_json().unwrap(), json!({ "me": null }));
    let d = env.ok(&env.me, ME, json!({})).await;
    assert_eq!(d["me"]["id"], env.me.as_str());
    assert_eq!(d["me"]["email"], planio_core::seed::teammate::DEMO_EMAIL);

    const UPDATE: &str =
        "mutation($input: UpdateMeInput!) { updateMe(input: $input) { id name email image } }";
    // Only the viewer may update themselves.
    let code = env
        .fails(
            Some(&env.me),
            UPDATE,
            json!({ "input": { "id": env.mate, "name": "Hacked" } }),
        )
        .await;
    assert_eq!(code, "FORBIDDEN");
    assert_eq!(
        env.fails(
            None,
            UPDATE,
            json!({ "input": { "id": env.me, "name": "x" } })
        )
        .await,
        "UNAUTHENTICATED"
    );
    // Email must be valid and unique (case-insensitively).
    let mate_email: String = sqlx::query_scalar("SELECT email FROM teammates WHERE id = $1")
        .bind(&env.mate)
        .fetch_one(&env.db)
        .await
        .unwrap();
    let code = env
        .fails(
            Some(&env.me),
            UPDATE,
            json!({ "input": { "id": env.me, "email": mate_email.to_uppercase() } }),
        )
        .await;
    // Changing the sign-in email goes through `changeMyEmail` (security).
    assert_eq!(code, "BAD_USER_INPUT");
    let code = env
        .fails(
            Some(&env.me),
            UPDATE,
            json!({ "input": { "id": env.me, "email": "nope" } }),
        )
        .await;
    assert_eq!(code, "BAD_USER_INPUT");
    let code = env
        .fails(
            Some(&env.me),
            UPDATE,
            json!({ "input": { "id": env.me, "image": "javascript:alert(1)" } }),
        )
        .await;
    assert_eq!(code, "BAD_USER_INPUT");

    // meUpdated: only for yourself.
    let code = env
        .subscribe_fails(
            &env.me,
            "subscription($id: ID!) { meUpdated(id: $id) { id } }",
            json!({ "id": env.mate }),
        )
        .await;
    assert_eq!(code, "FORBIDDEN");
    let mut sub = env
        .subscribe(
            &env.me,
            "subscription($id: ID!) { meUpdated(id: $id) { id name email } }",
            json!({ "id": env.me }),
        )
        .await;
    let mut raw = env.bus.subscribe();

    let d = env
        .ok(
            &env.me,
            UPDATE,
            json!({ "input": { "id": env.me, "name": "  Demo Renamed ", "email": "  Demo@Planio.DEV " } }),
        )
        .await;
    assert_eq!(d["updateMe"]["name"], "Demo Renamed");
    assert_eq!(d["updateMe"]["email"], "demo@planio.dev");
    let ev = next_event(&mut sub).await;
    assert_eq!(ev["meUpdated"]["email"], "demo@planio.dev");
    // Also published as `teammateUpdated` (owned by the workspace group).
    let mut topics = vec![];
    while let Ok(ev) = raw.try_recv() {
        topics.push((
            ev.topic.clone(),
            ev.scope.clone(),
            ev.payload["email"].clone(),
        ));
    }
    assert!(
        topics.contains(&(
            "teammateUpdated".into(),
            env.me.clone(),
            json!("demo@planio.dev")
        )),
        "{topics:?}"
    );
    // Restore for the other scenarios.
    env.ok(&env.me, UPDATE, json!({ "input": { "id": env.me, "name": "Demo User", "email": planio_core::seed::teammate::DEMO_EMAIL } }))
        .await;
}

// ---------------------------------------------------------------- likes

const LIKE: &str = "{ id taskId teammateId workspaceId createdAt updatedAt }";

async fn task_likes(env: &Env) {
    let mut created = Pair::new(env, "taskLikeCreated", "workspaceId", LIKE, &env.ws).await;
    let mut deleted = Pair::new(env, "taskLikeDeleted", "workspaceId", LIKE, &env.ws).await;

    let create = format!(
        "mutation($input: CreateTaskLikeInput!) {{ createTaskLike(input: $input) {LIKE} }}"
    );
    let input = |teammate: &str| {
        json!({ "input": {
        "taskId": env.task, "teammateId": teammate, "workspaceId": env.ws, "requestId": "req-1" } })
    };
    // Not as someone else, not outside your workspace.
    assert_eq!(
        env.fails(Some(&env.me), &create, input(&env.mate)).await,
        "FORBIDDEN"
    );
    assert_eq!(
        env.fails(Some(&env.outsider), &create, input(&env.outsider))
            .await,
        "FORBIDDEN"
    );
    assert_eq!(
        env.fails(None, &create, input(&env.me)).await,
        "UNAUTHENTICATED"
    );

    let like = env.ok(&env.me, &create, input(&env.me)).await["createTaskLike"].clone();
    assert_eq!(like["teammateId"], env.me.as_str());
    assert_eq!(like["workspaceId"], env.ws.as_str());
    assert_eq!(created.expect("taskLikeCreated").await["id"], like["id"]);

    let update = format!(
        "mutation($input: UpdateTaskLikeInput!) {{ updateTaskLike(input: $input) {LIKE} }}"
    );
    let d = env
        .ok(&env.me, &update, json!({ "input": { "id": like["id"], "taskId": env.task2, "requestId": "req-1", "workspaceId": env.ws } }))
        .await;
    assert_eq!(d["updateTaskLike"]["taskId"], env.task2.as_str());
    // Someone else's like cannot be changed or removed.
    let code = env
        .fails(
            Some(&env.mate),
            &update,
            json!({ "input": { "id": like["id"], "requestId": "r", "workspaceId": env.ws } }),
        )
        .await;
    assert_eq!(code, "FORBIDDEN");

    let delete = format!(
        "mutation($input: DeleteTaskLikeInput!) {{ deleteTaskLike(input: $input) {LIKE} }}"
    );
    let del =
        |id: &Value| json!({ "input": { "id": id, "requestId": "req-1", "workspaceId": env.ws } });
    assert_eq!(
        env.fails(Some(&env.mate), &delete, del(&like["id"])).await,
        "FORBIDDEN"
    );
    let d = env.ok(&env.me, &delete, del(&like["id"])).await;
    assert_eq!(d["deleteTaskLike"]["id"], like["id"]);
    assert_eq!(deleted.expect("taskLikeDeleted").await["id"], like["id"]);
    assert_eq!(
        env.count(
            "SELECT count(*) FROM task_likes WHERE id = $1",
            like["id"].as_str().unwrap()
        )
        .await,
        0
    );
    assert_eq!(
        env.fails(Some(&env.me), &delete, del(&like["id"])).await,
        "NOT_FOUND"
    );

    // Subscribing to a workspace you are not in is refused.
    let code = env
        .subscribe_fails(
            &env.outsider,
            "subscription($w: ID!) { taskLikeCreated(workspaceId: $w, requestId: \"x\") { id } }",
            json!({ "w": env.ws }),
        )
        .await;
    assert_eq!(code, "FORBIDDEN");
}

// ---------------------------------------------------------------- feed

const FEED: &str = "{ id taskId teammateId description isFirst isPinned createdAt updatedAt }";
const FEED_LIKE: &str = "{ id taskId teammateId taskFeedId createdAt updatedAt }";
const FILE: &str = "{ id name src taskId projectId taskFeedId fileTypeId attached createdAt updatedAt fileType { typeCode } task { id } }";

fn doc_json(text: &str) -> Value {
    json!({ "type": "doc", "content": [{ "type": "paragraph", "content": [{ "type": "text", "text": text }] }] })
}

async fn create_feed(env: &Env, viewer: &str, text: &str) -> Value {
    let q = format!(
        "mutation($input: CreateTaskFeedInput!) {{ createTaskFeed(input: $input) {FEED} }}"
    );
    env.ok(
        viewer,
        &q,
        json!({ "input": { "taskId": env.task, "teammateId": viewer, "description": doc_json(text), "requestId": "req-1", "workspaceId": env.ws } }),
    )
    .await["createTaskFeed"]
        .clone()
}

async fn feed_round_trip(env: &Env) {
    let mut created = Pair::new(env, "taskFeedCreated", "workspaceId", FEED, &env.ws).await;
    let mut updated = Pair::new(env, "taskFeedUpdated", "workspaceId", FEED, &env.ws).await;
    let payload = format!("{{ taskFeed {FEED} taskFeedLikes {FEED_LIKE} taskFiles {FILE} }}");
    let mut deleted = Pair::new(env, "taskFeedDeleted", "workspaceId", &payload, &env.ws).await;

    // Rich text is stored and returned unchanged.
    let feed = create_feed(env, &env.me, "Hello").await;
    assert_eq!(feed["description"], doc_json("Hello"));
    assert_eq!(feed["isPinned"], false);
    assert_eq!(created.expect("taskFeedCreated").await["id"], feed["id"]);
    let stored: Value = sqlx::query_scalar("SELECT description FROM task_feeds WHERE id = $1")
        .bind(feed["id"].as_str().unwrap())
        .fetch_one(&env.db)
        .await
        .unwrap();
    assert_eq!(stored, doc_json("Hello"));

    let update = format!(
        "mutation($input: UpdateTaskFeedInput!) {{ updateTaskFeed(input: $input) {FEED} }}"
    );
    // Another member may pin it, but not rewrite it.
    let d = env
        .ok(&env.mate, &update, json!({ "input": { "id": feed["id"], "isPinned": true, "requestId": "req-1", "workspaceId": env.ws } }))
        .await;
    assert_eq!(d["updateTaskFeed"]["isPinned"], true);
    assert_eq!(updated.expect("taskFeedUpdated").await["isPinned"], true);
    let code = env
        .fails(
            Some(&env.mate),
            &update,
            json!({ "input": { "id": feed["id"], "description": doc_json("x"), "requestId": "r", "workspaceId": env.ws } }),
        )
        .await;
    assert_eq!(code, "FORBIDDEN");
    let d = env
        .ok(
            &env.me,
            &update,
            json!({ "input": { "id": feed["id"], "description": doc_json("Edited"), "requestId": "req-1", "workspaceId": env.ws } }),
        )
        .await;
    assert_eq!(d["updateTaskFeed"]["description"], doc_json("Edited"));
    assert_eq!(
        updated.expect("taskFeedUpdated").await["description"],
        doc_json("Edited")
    );

    // A like and an attached file on the feed.
    let like = env
        .ok(
            &env.mate,
            &format!("mutation($input: CreateTaskFeedLikeInput!) {{ createTaskFeedLike(input: $input) {FEED_LIKE} }}"),
            json!({ "input": { "taskId": env.task, "teammateId": env.mate, "taskFeedId": feed["id"], "requestId": "r", "workspaceId": env.ws } }),
        )
        .await["createTaskFeedLike"]
        .clone();
    let file = task_files(env, &feed).await;

    // Only the author may delete; deleting takes the likes and files along.
    let delete = format!(
        "mutation($input: DeleteTaskFeedInput!) {{ deleteTaskFeed(input: $input) {payload} }}"
    );
    let del = json!({ "input": { "id": feed["id"], "requestId": "req-1", "workspaceId": env.ws } });
    assert_eq!(
        env.fails(Some(&env.mate), &delete, del.clone()).await,
        "FORBIDDEN"
    );
    let removed = env.ok(&env.me, &delete, del).await["deleteTaskFeed"].clone();
    assert_eq!(removed["taskFeed"]["id"], feed["id"]);
    assert_eq!(removed["taskFeedLikes"][0]["id"], like["id"]);
    assert_eq!(removed["taskFiles"][0]["id"], file["id"]);
    let ev = deleted.expect("taskFeedDeleted").await;
    assert_eq!(ev["taskFeed"]["id"], feed["id"]);
    assert_eq!(ev["taskFeedLikes"].as_array().unwrap().len(), 1);
    assert_eq!(ev["taskFiles"][0]["fileType"]["typeCode"], "IMAGE");
    let feed_id = feed["id"].as_str().unwrap();
    assert_eq!(
        env.count("SELECT count(*) FROM task_feeds WHERE id = $1", feed_id)
            .await,
        0
    );
    assert_eq!(
        env.count(
            "SELECT count(*) FROM task_feed_likes WHERE task_feed_id = $1",
            feed_id
        )
        .await,
        0
    );
    assert_eq!(
        env.count(
            "SELECT count(*) FROM task_files WHERE task_feed_id = $1",
            feed_id
        )
        .await,
        0
    );

    // Undo: restore exactly what was removed.
    let undelete = format!(
        "mutation($input: UndeleteTaskFeedInput!) {{ undeleteTaskFeed(input: $input) {payload} }}"
    );
    let input = undelete_input(&removed, &env.ws);
    // Not someone else's comment.
    assert_eq!(
        env.fails(Some(&env.mate), &undelete, input.clone()).await,
        "FORBIDDEN"
    );
    let restored = env.ok(&env.me, &undelete, input.clone()).await["undeleteTaskFeed"].clone();
    assert_eq!(restored["taskFeed"], removed["taskFeed"]);
    assert_eq!(restored["taskFeedLikes"], removed["taskFeedLikes"]);
    assert_eq!(restored["taskFiles"], removed["taskFiles"]);
    assert_eq!(
        env.count("SELECT count(*) FROM task_feeds WHERE id = $1", feed_id)
            .await,
        1
    );
    assert_eq!(
        env.count(
            "SELECT count(*) FROM task_feed_likes WHERE task_feed_id = $1",
            feed_id
        )
        .await,
        1
    );
    assert_eq!(
        env.count(
            "SELECT count(*) FROM task_files WHERE task_feed_id = $1",
            feed_id
        )
        .await,
        1
    );
    // Restoring twice conflicts.
    assert_eq!(env.fails(Some(&env.me), &undelete, input).await, "CONFLICT");
    // Restored rows must belong to the feed.
    let mut bad = undelete_input(&removed, &env.ws);
    bad["input"]["taskFeed"]["id"] = json!(models::TaskFeed::new_id());
    assert_eq!(
        env.fails(Some(&env.me), &undelete, bad).await,
        "BAD_USER_INPUT"
    );
}

fn undelete_input(removed: &Value, ws: &str) -> Value {
    let pick = |v: &Value, keys: &[&str]| -> Value {
        Value::Object(
            keys.iter()
                .map(|k| ((*k).to_owned(), v[*k].clone()))
                .collect(),
        )
    };
    let f = &removed["taskFeed"];
    json!({ "input": {
        "taskFeed": pick(f, &["id", "taskId", "teammateId", "description", "isFirst", "isPinned", "createdAt", "updatedAt"]),
        "taskFeedLikes": removed["taskFeedLikes"].as_array().unwrap().iter()
            .map(|l| pick(l, &["id", "taskId", "teammateId", "taskFeedId", "createdAt", "updatedAt"])).collect::<Vec<_>>(),
        "taskFiles": removed["taskFiles"].as_array().unwrap().iter()
            .map(|t| pick(t, &["id", "name", "src", "taskId", "projectId", "taskFeedId", "fileTypeId", "attached", "createdAt", "updatedAt"]))
            .collect::<Vec<_>>(),
        "requestId": "req-1",
        "workspaceId": ws,
    } })
}

// ---------------------------------------------------------------- files

async fn task_files(env: &Env, feed: &Value) -> Value {
    let create = format!(
        "mutation($input: CreateTaskFileInput!) {{ createTaskFile(input: $input) {FILE} }}"
    );
    let input = |src: &str| {
        json!({ "input": {
        "name": "photo.png", "src": src, "taskId": env.task, "projectId": env.project,
        "taskFeedId": feed["id"], "fileTypeId": env.file_type, "attached": false, "requestId": "req-1" } })
    };
    assert_eq!(
        env.fails(Some(&env.me), &create, input("javascript:alert(1)"))
            .await,
        "BAD_USER_INPUT"
    );
    assert_eq!(
        env.fails(Some(&env.outsider), &create, input("/uploads/a.png"))
            .await,
        "FORBIDDEN"
    );
    let file = env.ok(&env.me, &create, input("/uploads/a.png")).await["createTaskFile"].clone();
    assert_eq!(file["task"]["id"], env.task.as_str());
    assert_eq!(file["fileType"]["typeCode"], "IMAGE");

    let sub = |rid: &str| {
        format!(
            "subscription($id: ID!) {{ taskFileUpdated(id: $id, requestId: \"{rid}\") {FILE} }}"
        )
    };
    let mut other = env
        .subscribe(&env.me, &sub("other-tab"), json!({ "id": file["id"] }))
        .await;
    let mut same = env
        .subscribe(&env.me, &sub("req-1"), json!({ "id": file["id"] }))
        .await;
    let code = env
        .subscribe_fails(&env.outsider, &sub("x"), json!({ "id": file["id"] }))
        .await;
    assert_eq!(code, "FORBIDDEN");

    let update = format!(
        "mutation($input: UpdateTaskFileInput!) {{ updateTaskFile(input: $input) {FILE} }}"
    );
    let d = env
        .ok(
            &env.me,
            &update,
            json!({ "input": { "id": file["id"], "attached": true, "requestId": "req-1" } }),
        )
        .await;
    assert_eq!(d["updateTaskFile"]["attached"], true);
    assert_eq!(
        next_event(&mut other).await["taskFileUpdated"]["attached"],
        true
    );
    no_event(&mut same).await;
    let code = env
        .fails(
            Some(&env.outsider),
            &update,
            json!({ "input": { "id": file["id"], "attached": false, "requestId": "r" } }),
        )
        .await;
    assert_eq!(code, "FORBIDDEN");
    d["updateTaskFile"].clone()
}

async fn file_storage(env: &Env) {
    let dir = std::env::temp_dir().join(new_id("planio_social_uploads_"));
    let mut cfg = planio_core::repo::media::Media::local(&dir).unwrap();
    cfg.cfg.max_bytes = 1024;
    let feed = create_feed(env, &env.me, "with upload").await;
    let feed_id = feed["id"].as_str().unwrap().to_owned();
    let upload = |name: &'static str, bytes: &'static [u8], viewer: &str| {
        let (cfg, viewer, feed_id) = (cfg.clone(), viewer.to_owned(), feed_id.clone());
        async move {
            files::upload_task_file(
                &env.db,
                &cfg,
                &viewer,
                files::UploadTaskFile {
                    task_id: env.task.clone(),
                    project_id: env.project.clone(),
                    task_feed_id: feed_id,
                    original_name: name,
                    bytes,
                },
            )
            .await
        }
    };

    let (row, ws) = upload("diagram.png", TINY_PNG, &env.me).await.unwrap();
    assert_eq!(ws, env.ws);
    assert_eq!(row.name, "diagram.png");
    assert!(row.attached);
    assert!(
        row.src.starts_with("/uploads/") && row.src.ends_with(".png"),
        "{}",
        row.src
    );
    let path = files::resolve(&cfg, &row.src).unwrap();
    // Re-encoded (metadata stripped), still a PNG.
    assert!(
        std::fs::read(&path)
            .unwrap()
            .starts_with(b"\x89PNG\r\n\x1a\n")
    );
    let code: String = sqlx::query_scalar("SELECT type_code FROM file_types WHERE id = $1")
        .bind(&row.file_type_id)
        .fetch_one(&env.db)
        .await
        .unwrap();
    assert_eq!(code, "IMAGE");
    let (pdf, _) = upload("spec.pdf", b"%PDF-1.7\n...", &env.me).await.unwrap();
    assert!(pdf.src.ends_with(".pdf"));

    let stored = || std::fs::read_dir(&dir).map(|d| d.count()).unwrap_or(0);
    // Not decodable as the PNG it claims to be.
    assert!(matches!(
        upload("fake.png", b"\x89PNG\r\n\x1a\n-bytes-", &env.me).await,
        Err(planio_core::Error::Invalid(_))
    ));
    let before = stored();
    // Size and type limits.
    static BIG: [u8; 1025] = [b'a'; 1025];
    assert!(matches!(
        upload("big.txt", &BIG, &env.me).await,
        Err(planio_core::Error::Invalid(_))
    ));
    assert!(matches!(
        upload("x.svg", b"<svg onload=alert(1)/>", &env.me).await,
        Err(planio_core::Error::Invalid(_))
    ));
    assert!(matches!(
        upload("empty.txt", b"", &env.me).await,
        Err(planio_core::Error::Invalid(_))
    ));
    // Not allowed for an outsider; the stored bytes are removed again.
    assert!(matches!(
        upload("a.txt", b"hello", &env.outsider).await,
        Err(planio_core::Error::Forbidden)
    ));
    assert_eq!(stored(), before);
    let _ = std::fs::remove_dir_all(dir);
}

/// `deleteTaskFile` / `undeleteTaskFile`, their events and the sweep of stored bytes.
async fn delete_files(env: &Env) {
    let dir = std::env::temp_dir().join(new_id("planio_social_deletes_"));
    let mut cfg = planio_core::repo::media::Media::local(&dir).unwrap();
    cfg.cfg.max_bytes = 1024;
    // Make the task's creator/assignee known: created by me, unassigned.
    let (created_by, assignee): (String, Option<String>) =
        sqlx::query_as("SELECT created_by, assignee_id FROM tasks WHERE id = $1")
            .bind(&env.task)
            .fetch_one(&env.db)
            .await
            .unwrap();
    let set_task = |created_by: String, assignee: Option<String>| async move {
        sqlx::query("UPDATE tasks SET created_by = $2, assignee_id = $3 WHERE id = $1")
            .bind(&env.task)
            .bind(created_by)
            .bind(assignee)
            .execute(&env.db)
            .await
            .unwrap();
    };
    set_task(env.me.clone(), None).await;

    let feed = create_feed(env, &env.me, "files to delete").await;
    let upload = |name: &'static str| {
        let (cfg, feed_id) = (cfg.clone(), feed["id"].as_str().unwrap().to_owned());
        async move {
            files::upload_task_file(
                &env.db,
                &cfg,
                &env.me,
                files::UploadTaskFile {
                    task_id: env.task.clone(),
                    project_id: env.project.clone(),
                    task_feed_id: feed_id,
                    original_name: name,
                    bytes: TINY_PNG,
                },
            )
            .await
            .unwrap()
            .0
        }
    };
    let row = upload("a.png").await;
    let path = files::resolve(&cfg, &row.src).unwrap();

    let mut created = Pair::new(env, "taskFileCreated", "workspaceId", FILE, &env.ws).await;
    let mut deleted = Pair::new(env, "taskFileDeleted", "workspaceId", FILE, &env.ws).await;
    let sub = "subscription($v: ID!) { taskFileDeleted(workspaceId: $v, requestId: \"x\") { id } }";
    assert_eq!(
        env.subscribe_fails(&env.outsider, sub, json!({ "v": env.ws }))
            .await,
        "FORBIDDEN"
    );

    let delete = format!(
        "mutation($input: DeleteTaskFileInput!) {{ deleteTaskFile(input: $input) {FILE} }}"
    );
    let del =
        |id: &str| json!({ "input": { "id": id, "workspaceId": env.ws, "requestId": "req-1" } });
    // Signed in, a member, and the uploader / assignee / creator only.
    assert_eq!(
        env.fails(None, &delete, del(&row.id)).await,
        "UNAUTHENTICATED"
    );
    assert_eq!(
        env.fails(Some(&env.outsider), &delete, del(&row.id)).await,
        "FORBIDDEN"
    );
    assert_eq!(
        env.fails(Some(&env.mate), &delete, del(&row.id)).await,
        "FORBIDDEN"
    );
    let other_ws: String = sqlx::query_scalar("SELECT id FROM workspaces WHERE id <> $1 LIMIT 1")
        .bind(&env.ws)
        .fetch_optional(&env.db)
        .await
        .unwrap()
        .unwrap_or_else(|| "0AA-unknown".into());
    let mut wrong_ws = del(&row.id);
    wrong_ws["input"]["workspaceId"] = json!(other_ws);
    assert_eq!(
        env.fails(Some(&env.me), &delete, wrong_ws).await,
        "FORBIDDEN"
    );
    assert_eq!(
        env.fails(Some(&env.me), &delete, del(&models::TaskFile::new_id()))
            .await,
        "NOT_FOUND"
    );

    let removed = env.ok(&env.me, &delete, del(&row.id)).await["deleteTaskFile"].clone();
    assert_eq!(removed["id"], row.id.as_str());
    assert_eq!(removed["src"], row.src.as_str());
    assert_eq!(
        deleted.expect("taskFileDeleted").await["id"],
        row.id.as_str()
    );
    assert_eq!(
        env.count("SELECT count(*) FROM task_files WHERE id = $1", &row.id)
            .await,
        0
    );
    assert_eq!(
        env.count(
            "SELECT count(*) FROM deleted_task_files WHERE task_file_id = $1",
            &row.id
        )
        .await,
        1
    );
    // The bytes stay for Undo.
    assert!(path.exists());

    let undelete = format!(
        "mutation($input: UndeleteTaskFileInput!) {{ undeleteTaskFile(input: $input) {FILE} }}"
    );
    let undel = |f: &Value| {
        let mut input = serde_json::Map::new();
        for k in [
            "id",
            "name",
            "src",
            "taskId",
            "projectId",
            "taskFeedId",
            "fileTypeId",
            "attached",
            "createdAt",
            "updatedAt",
        ] {
            input.insert(k.into(), f[k].clone());
        }
        input.insert("workspaceId".into(), json!(env.ws));
        input.insert("requestId".into(), json!("req-1"));
        json!({ "input": input })
    };
    assert_eq!(
        env.fails(Some(&env.outsider), &undelete, undel(&removed))
            .await,
        "FORBIDDEN"
    );
    assert_eq!(
        env.fails(Some(&env.mate), &undelete, undel(&removed)).await,
        "FORBIDDEN"
    );
    // Only the deleted file itself (not another stored file).
    let mut other_src = undel(&removed);
    other_src["input"]["src"] = json!("/uploads/someoneelse.png");
    assert_eq!(
        env.fails(Some(&env.me), &undelete, other_src).await,
        "BAD_USER_INPUT"
    );
    let restored = env.ok(&env.me, &undelete, undel(&removed)).await["undeleteTaskFile"].clone();
    assert_eq!(restored, removed, "same id, timestamps and fields");
    assert_eq!(
        created.expect("taskFileCreated").await["id"],
        row.id.as_str()
    );
    assert_eq!(
        env.count(
            "SELECT count(*) FROM deleted_task_files WHERE task_file_id = $1",
            &row.id
        )
        .await,
        0
    );
    // Nothing left to restore.
    assert_eq!(
        env.fails(Some(&env.me), &undelete, undel(&removed)).await,
        "NOT_FOUND"
    );

    // The task's assignee may delete files someone else uploaded; createTaskFile
    // is broadcast too.
    set_task(env.me.clone(), Some(env.mate.clone())).await;
    let removed = env.ok(&env.mate, &delete, del(&row.id)).await["deleteTaskFile"].clone();
    deleted.expect("taskFileDeleted").await;
    let create = format!(
        "mutation($input: CreateTaskFileInput!) {{ createTaskFile(input: $input) {FILE} }}"
    );
    let made = env
        .ok(
            &env.me,
            &create,
            json!({ "input": {
                "name": "b.png", "src": "/uploads/b.png", "taskId": env.task, "projectId": env.project,
                "taskFeedId": feed["id"], "fileTypeId": env.file_type, "attached": true, "requestId": "req-1" } }),
        )
        .await["createTaskFile"]
        .clone();
    assert_eq!(created.expect("taskFileCreated").await["id"], made["id"]);

    // A day later the bytes are swept and the file can no longer be restored.
    let kept = upload("kept.png").await;
    env.ok(&env.me, &delete, del(&kept.id)).await;
    deleted.expect("taskFileDeleted").await;
    sqlx::query("UPDATE deleted_task_files SET deleted_at = now() - interval '2 days' WHERE task_file_id = $1")
        .bind(&row.id)
        .execute(&env.db)
        .await
        .unwrap();
    let swept = files::sweep_deleted(&env.db, &cfg, files::DELETED_RETENTION)
        .await
        .unwrap();
    assert_eq!(swept, 1);
    assert!(!path.exists(), "bytes removed");
    assert!(
        files::resolve(&cfg, &kept.src).unwrap().exists(),
        "recent deletes keep their bytes"
    );
    assert_eq!(
        env.fails(Some(&env.me), &undelete, undel(&removed)).await,
        "NOT_FOUND"
    );

    set_task(created_by, assignee).await;
    let _ = std::fs::remove_dir_all(dir);
}

// ---------------------------------------------------------------- feed likes

async fn feed_likes(env: &Env) {
    let feed = create_feed(env, &env.mate, "like me").await;
    let mut created = Pair::new(
        env,
        "taskFeedLikeCreated",
        "workspaceId",
        FEED_LIKE,
        &env.ws,
    )
    .await;
    let mut deleted = Pair::new(
        env,
        "taskFeedLikeDeleted",
        "workspaceId",
        FEED_LIKE,
        &env.ws,
    )
    .await;

    let create = format!(
        "mutation($input: CreateTaskFeedLikeInput!) {{ createTaskFeedLike(input: $input) {FEED_LIKE} }}"
    );
    let input = |task: &str| {
        json!({ "input": {
        "taskId": task, "teammateId": env.me, "taskFeedId": feed["id"], "requestId": "req-1", "workspaceId": env.ws } })
    };
    // The feed must be on the task.
    assert_eq!(
        env.fails(Some(&env.me), &create, input(&env.task2)).await,
        "BAD_USER_INPUT"
    );
    let like = env.ok(&env.me, &create, input(&env.task)).await["createTaskFeedLike"].clone();
    assert_eq!(like["taskFeedId"], feed["id"]);
    assert_eq!(
        created.expect("taskFeedLikeCreated").await["id"],
        like["id"]
    );

    let update = format!(
        "mutation($input: UpdateTaskFeedLikeInput!) {{ updateTaskFeedLike(input: $input) {FEED_LIKE} }}"
    );
    let d = env
        .ok(&env.me, &update, json!({ "input": { "id": like["id"], "teammateId": env.me, "requestId": "req-1", "workspaceId": env.ws } }))
        .await;
    assert_eq!(d["updateTaskFeedLike"]["id"], like["id"]);

    let delete = format!(
        "mutation($input: DeleteTaskFeedLikeInput!) {{ deleteTaskFeedLike(input: $input) {FEED_LIKE} }}"
    );
    let del = json!({ "input": { "id": like["id"], "requestId": "req-1", "workspaceId": env.ws } });
    assert_eq!(
        env.fails(Some(&env.mate), &delete, del.clone()).await,
        "FORBIDDEN"
    );
    env.ok(&env.me, &delete, del).await;
    assert_eq!(
        deleted.expect("taskFeedLikeDeleted").await["id"],
        like["id"]
    );
}

// ---------------------------------------------------------------- collaborators

const COLLAB: &str = "{ id taskId teammateId teammate { id email } createdAt updatedAt }";

async fn collaborators(env: &Env) {
    let mut created = Pair::new(
        env,
        "taskCollaboratorCreated",
        "workspaceId",
        COLLAB,
        &env.ws,
    )
    .await;
    let mut updated = Pair::new(
        env,
        "taskCollaboratorUpdated",
        "workspaceId",
        COLLAB,
        &env.ws,
    )
    .await;
    let mut deleted = Pair::new(
        env,
        "taskCollaboratorDeleted",
        "workspaceId",
        COLLAB,
        &env.ws,
    )
    .await;

    let create = format!(
        "mutation($input: CreateTaskCollaboratorInput!) {{ createTaskCollaborator(input: $input) {COLLAB} }}"
    );
    let input = |teammate: &str| {
        json!({ "input": {
        "taskId": env.task, "teammateId": teammate, "workspaceId": env.ws, "requestId": "req-1" } })
    };
    // Collaborators must be workspace members.
    assert_eq!(
        env.fails(Some(&env.me), &create, input(&env.outsider))
            .await,
        "FORBIDDEN"
    );
    let c = env.ok(&env.me, &create, input(&env.mate)).await["createTaskCollaborator"].clone();
    assert_eq!(c["teammate"]["id"], env.mate.as_str());
    assert_eq!(
        created.expect("taskCollaboratorCreated").await["id"],
        c["id"]
    );

    let update = format!(
        "mutation($input: UpdateTaskCollaboratorInput!) {{ updateTaskCollaborator(input: $input) {COLLAB} }}"
    );
    let d = env
        .ok(&env.me, &update, json!({ "input": { "id": c["id"], "teammateId": env.me, "workspaceId": env.ws, "requestId": "req-1" } }))
        .await;
    assert_eq!(d["updateTaskCollaborator"]["teammateId"], env.me.as_str());
    assert_eq!(
        updated.expect("taskCollaboratorUpdated").await["teammateId"],
        env.me.as_str()
    );

    let delete = format!(
        "mutation($input: DeleteTaskCollaboratorInput!) {{ deleteTaskCollaborator(input: $input) {COLLAB} }}"
    );
    let del = json!({ "input": { "id": c["id"], "workspaceId": env.ws, "requestId": "req-1" } });
    assert_eq!(
        env.fails(Some(&env.outsider), &delete, del.clone()).await,
        "FORBIDDEN"
    );
    env.ok(&env.me, &delete, del).await;
    assert_eq!(
        deleted.expect("taskCollaboratorDeleted").await["id"],
        c["id"]
    );
}

// ---------------------------------------------------------------- task tags

const TASK_TAG: &str = "{ id tagId taskId tag { id name } createdAt updatedAt }";

async fn task_tags(env: &Env) {
    let mut created = Pair::new(env, "taskTagCreated", "workspaceId", TASK_TAG, &env.ws).await;
    let mut deleted = Pair::new(env, "taskTagDeleted", "workspaceId", TASK_TAG, &env.ws).await;
    let mut list = Pair::new(env, "taskTagsUpdated", "taskId", TASK_TAG, &env.task2).await;

    let create = format!(
        "mutation($input: CreateTaskTagInput!) {{ createTaskTag(input: $input) {TASK_TAG} }}"
    );
    let input = |tag: &str| json!({ "input": { "taskId": env.task2, "tagId": tag, "workspaceId": env.ws, "requestId": "req-1" } });
    let t = env.ok(&env.me, &create, input(&env.tags[0])).await["createTaskTag"].clone();
    assert_eq!(t["tag"]["id"], env.tags[0].as_str());
    assert_eq!(created.expect("taskTagCreated").await["id"], t["id"]);
    let tags = list.expect("taskTagsUpdated").await;
    assert!(tags.as_array().unwrap().iter().any(|x| x["id"] == t["id"]));
    assert_eq!(
        env.fails(Some(&env.outsider), &create, input(&env.tags[0]))
            .await,
        "FORBIDDEN"
    );

    let update = format!(
        "mutation($input: UpdateTaskTagInput!) {{ updateTaskTag(input: $input) {TASK_TAG} }}"
    );
    let d = env
        .ok(
            &env.me,
            &update,
            json!({ "input": { "id": t["id"], "tagId": env.tags[1], "requestId": "req-1" } }),
        )
        .await;
    assert_eq!(d["updateTaskTag"]["tagId"], env.tags[1].as_str());
    let tags = list.expect("taskTagsUpdated").await;
    assert!(
        tags.as_array()
            .unwrap()
            .iter()
            .any(|x| x["tagId"] == env.tags[1].as_str())
    );
    let code = env
        .fails(
            Some(&env.outsider),
            &update,
            json!({ "input": { "id": t["id"], "tagId": env.tags[0], "requestId": "r" } }),
        )
        .await;
    assert_eq!(code, "FORBIDDEN");

    let delete = format!(
        "mutation($input: DeleteTaskTagInput!) {{ deleteTaskTag(input: $input) {TASK_TAG} }}"
    );
    env.ok(
        &env.me,
        &delete,
        json!({ "input": { "id": t["id"], "workspaceId": env.ws, "requestId": "req-1" } }),
    )
    .await;
    assert_eq!(deleted.expect("taskTagDeleted").await["id"], t["id"]);
    let tags = list.expect("taskTagsUpdated").await;
    assert!(!tags.as_array().unwrap().iter().any(|x| x["id"] == t["id"]));
}

// ---------------------------------------------------------------- mentions

async fn mentions(env: &Env) {
    const Q: &str = "query($where: MentionWhereInput!) { mentions(where: $where) { id projectId type text title subtitle href image completed } }";
    let project_name: String = sqlx::query_scalar("SELECT name FROM projects WHERE id = $1")
        .bind(&env.project)
        .fetch_one(&env.db)
        .await
        .unwrap();
    let needle = project_name[..project_name.len().min(4)].to_uppercase();
    let d = env
        .ok(
            &env.me,
            Q,
            json!({ "where": { "workspaceId": env.ws, "query": needle } }),
        )
        .await;
    let found = d["mentions"].as_array().unwrap();
    assert!(
        found
            .iter()
            .any(|m| m["type"] == 3 && m["id"] == env.project.as_str()),
        "{found:?}"
    );
    assert!(found.len() <= 10);
    // Tasks come with their project.
    let task_name: String = sqlx::query_scalar("SELECT name FROM tasks WHERE id = $1")
        .bind(&env.task)
        .fetch_one(&env.db)
        .await
        .unwrap();
    let d = env
        .ok(
            &env.me,
            Q,
            json!({ "where": { "workspaceId": env.ws, "query": task_name, "limit": 50 } }),
        )
        .await;
    assert!(
        d["mentions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["type"] == 2 && m["projectId"] == env.project.as_str())
    );
    // Teammates match by email and by name.
    let d = env
        .ok(
            &env.me,
            Q,
            json!({ "where": { "workspaceId": env.ws, "query": "demo@planio" } }),
        )
        .await;
    assert_eq!(d["mentions"][0]["id"], env.me.as_str());
    assert_eq!(d["mentions"][0]["type"], 1);
    let d = env
        .ok(
            &env.me,
            Q,
            json!({ "where": { "workspaceId": env.ws, "query": "demo user" } }),
        )
        .await;
    assert!(
        d["mentions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["id"] == env.me.as_str())
    );
    // Limit, and no LIKE wildcards.
    let d = env
        .ok(
            &env.me,
            Q,
            json!({ "where": { "workspaceId": env.ws, "query": "", "limit": 3 } }),
        )
        .await;
    assert_eq!(d["mentions"].as_array().unwrap().len(), 3);
    let d = env
        .ok(
            &env.me,
            Q,
            json!({ "where": { "workspaceId": env.ws, "query": "%" } }),
        )
        .await;
    assert!(d["mentions"].as_array().unwrap().is_empty());
    // The outsider is neither listed nor allowed to search.
    let d = env
        .ok(
            &env.me,
            Q,
            json!({ "where": { "workspaceId": env.ws, "query": "outsider" } }),
        )
        .await;
    assert!(d["mentions"].as_array().unwrap().is_empty());
    let code = env
        .fails(
            Some(&env.outsider),
            Q,
            json!({ "where": { "workspaceId": env.ws, "query": "a" } }),
        )
        .await;
    assert_eq!(code, "FORBIDDEN");
}

// ---------------------------------------------------------------- app documents

/// Runs the app's documents (`tests/documents`) for this group's operations.
async fn app_documents(env: &Env) {
    let ws = env.ws.as_str();
    let rid = "app-1";

    // Every subscription document is accepted (and starts listening).
    let mut subs = vec![];
    for name in [
        "task-collaborator-created",
        "task-collaborator-deleted",
        "task-feed-created",
        "task-feed-deleted",
        "task-feed-like-created",
        "task-feed-like-deleted",
        "task-feed-updated",
        "task-like-created",
        "task-like-deleted",
        "task-tag-created",
        "task-tag-deleted",
    ] {
        let doc = documents::get(name);
        subs.push((
            name,
            env.subscribe(
                &env.me,
                &doc,
                json!({ "workspaceId": ws, "requestId": "other-tab" }),
            )
            .await,
        ));
    }

    let me = env.ok(&env.me, &documents::get("me"), json!({})).await;
    assert_eq!(me["me"]["id"], env.me.as_str());
    let m = env
        .ok(
            &env.me,
            &documents::get("mentions"),
            json!({ "where": { "workspaceId": ws, "query": "demo" } }),
        )
        .await;
    assert!(!m["mentions"].as_array().unwrap().is_empty());

    let like = env
        .ok(
            &env.me,
            &documents::get("create-task-like"),
            json!({ "input": { "taskId": env.task, "teammateId": env.me, "workspaceId": ws, "requestId": rid } }),
        )
        .await["createTaskLike"]
        .clone();
    let likes = env
        .ok(
            &env.me,
            &documents::get("task-likes"),
            json!({ "where": { "taskID": env.task } }),
        )
        .await;
    assert!(
        likes["taskLikes"]["edges"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["node"]["id"] == like["id"])
    );
    env.ok(
        &env.me,
        &documents::get("delete-task-like"),
        json!({ "input": { "id": like["id"], "workspaceId": ws, "requestId": rid } }),
    )
    .await;

    let feed = env
        .ok(
            &env.me,
            &documents::get("create-task-feed"),
            json!({ "input": { "taskId": env.task, "teammateId": env.me, "description": doc_json("from the app"), "workspaceId": ws, "requestId": rid } }),
        )
        .await["createTaskFeed"]
        .clone();
    env.ok(
        &env.me,
        &documents::get("update-task-feed"),
        json!({ "input": { "id": feed["id"], "isPinned": true, "workspaceId": ws, "requestId": rid } }),
    )
    .await;
    let fl = env
        .ok(
            &env.me,
            &documents::get("create-task-feed-like"),
            json!({ "input": { "taskId": env.task, "teammateId": env.me, "taskFeedId": feed["id"], "workspaceId": ws, "requestId": rid } }),
        )
        .await["createTaskFeedLike"]
        .clone();
    let fls = env
        .ok(
            &env.me,
            &documents::get("task-feed-likes"),
            json!({ "where": { "taskFeedID": feed["id"] } }),
        )
        .await;
    assert_eq!(fls["taskFeedLikes"]["edges"].as_array().unwrap().len(), 1);
    env.ok(
        &env.me,
        &documents::get("delete-task-feed-like"),
        json!({ "input": { "id": fl["id"], "workspaceId": ws, "requestId": rid } }),
    )
    .await;
    let removed = env
        .ok(
            &env.me,
            &documents::get("delete-task-feed"),
            json!({ "input": { "id": feed["id"], "workspaceId": ws, "requestId": rid } }),
        )
        .await["deleteTaskFeed"]
        .clone();
    let mut input = undelete_input(&removed, ws);
    input["input"]["requestId"] = json!(rid);
    let restored = env
        .ok(&env.me, &documents::get("undelete-task-feed"), input)
        .await;
    assert_eq!(restored["undeleteTaskFeed"]["taskFeed"]["id"], feed["id"]);

    let c = env
        .ok(
            &env.me,
            &documents::get("create-task-collaborator"),
            json!({ "input": { "taskId": env.task, "teammateId": env.mate, "workspaceId": ws, "requestId": rid } }),
        )
        .await["createTaskCollaborator"]
        .clone();
    env.ok(
        &env.me,
        &documents::get("delete-task-collaborator"),
        json!({ "input": { "id": c["id"], "workspaceId": ws, "requestId": rid } }),
    )
    .await;

    let t = env
        .ok(
            &env.me,
            &documents::get("create-task-tag"),
            json!({ "input": { "taskId": env.task, "tagId": env.tags[0], "workspaceId": ws, "requestId": rid } }),
        )
        .await["createTaskTag"]
        .clone();
    env.ok(
        &env.me,
        &documents::get("delete-task-tag"),
        json!({ "input": { "id": t["id"], "workspaceId": ws, "requestId": rid } }),
    )
    .await;

    // Each subscription document received its event.
    for (name, s) in &mut subs {
        let ev = next_event(s).await;
        assert!(ev.as_object().is_some_and(|o| o.len() == 1), "{name}: {ev}");
    }
}
