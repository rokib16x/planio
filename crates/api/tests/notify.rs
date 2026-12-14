//! Integration tests for notifications: generation (triggers), privacy,
//! actor exclusion, preferences and mutes, coalescing, the Inbox operations,
//! live events, reminders, due alerts, emails (instant, digest, retries,
//! unsubscribe) and the task history.
//!
//! They need a Postgres server: set `PLANIO_TEST_DATABASE_URL` (e.g.
//! `postgres://planio:planio@localhost:5433/`). Each test creates a
//! `planio_notify_*` database with the demo data and drops it afterwards.
//! Without the variable the tests are skipped.

use std::{future::Future, panic::AssertUnwindSafe, sync::Mutex, time::Duration};

use async_graphql::{Request, Response, Variables};
use futures::{FutureExt, StreamExt, future::BoxFuture};
use planio_api::{
    PlanioSchema, Viewer, build_schema,
    domains::notify::{
        jobs::{self, JobsConfig},
        live,
        mail::{Mailer, OutgoingEmail},
    },
};
use planio_core::{
    db::Db,
    events::EventBus,
    repo::notify::email::{unsubscribe, unsubscribe_token, verify_unsubscribe_token},
    seed,
};
use serde_json::{Value, json};

struct Env {
    schema: PlanioSchema,
    db: Db,
    demo: String,
    alex: String,
    sam: String,
    ws: String,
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
    let name = format!(
        "planio_notify_{}",
        planio_core::id::new_id("").to_lowercase()
    );
    let pool = sqlx::PgPool::connect(&admin).await.expect("connect admin");
    sqlx::query(sqlx::AssertSqlSafe(format!(r#"CREATE DATABASE "{name}""#)))
        .execute(&pool)
        .await
        .expect("create database");
    let db = planio_core::db::connect(&format!("{base}/{name}"))
        .await
        .expect("connect");
    let bus = EventBus::new();
    let listener = live::spawn_listener(db.clone(), bus.clone());

    let result = AssertUnwindSafe(async {
        seed::run(&db).await.expect("seed");
        let by_email = async |email: &str| -> String {
            sqlx::query_scalar("SELECT id FROM teammates WHERE email = $1")
                .bind(email)
                .fetch_one(&db)
                .await
                .unwrap()
        };
        let email = |key: &str| {
            seed::teammate::TEAMMATES
                .iter()
                .find(|t| t.0 == key)
                .unwrap()
                .3
        };
        let demo = by_email(seed::teammate::DEMO_EMAIL).await;
        let alex = by_email(email(seed::teammate::ALEX)).await;
        let sam = by_email(email(seed::teammate::SAM)).await;
        let ws: String = sqlx::query_scalar("SELECT id FROM workspaces WHERE name = $1")
            .bind(seed::workspace::MY_WORKSPACE)
            .fetch_one(&db)
            .await
            .unwrap();
        let env = Env {
            schema: build_schema(db.clone(), bus.clone()),
            db: db.clone(),
            demo,
            alex,
            sam,
            ws,
        };
        // Start from an empty Inbox for the teammates under test (the seed
        // converted the demo activity of `demo`).
        sqlx::query("DELETE FROM notifications WHERE recipient_id <> $1")
            .bind(&env.demo)
            .execute(&db)
            .await
            .unwrap();
        f(env).await;
    })
    .catch_unwind()
    .await;

    listener.abort();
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

fn doc(text: &str, mention: Option<&str>) -> Value {
    let mut content = vec![json!({"type": "text", "text": text})];
    if let Some(m) = mention {
        content.push(json!({"type": "mention", "attrs": {"mentionId": m, "label": "Someone"}}));
    }
    json!({"type": "doc", "content": [{"type": "paragraph", "content": content}]})
}

const LIST: &str = "query($w: ID!, $a: Boolean) { notifications(workspaceId: $w, archived: $a) { id kind category actorId actorIds taskId projectId taskFeedId messageId data count isRead isArchived task { id name } } notificationUnreadCount(workspaceId: $w) }";

impl Env {
    fn req(&self, viewer: &str, query: &str, vars: Value) -> Request {
        let r = Request::new(query).variables(Variables::from_json(vars));
        if viewer.is_empty() {
            r
        } else {
            r.data(Viewer {
                teammate_id: Some(viewer.to_owned()),
            })
        }
    }

    async fn run(&self, viewer: &str, query: &str, vars: Value) -> Value {
        let resp = self.schema.execute(self.req(viewer, query, vars)).await;
        assert!(resp.errors.is_empty(), "{query}\n=> {:?}", resp.errors);
        resp.data.into_json().unwrap()
    }

    async fn err(&self, viewer: &str, query: &str, vars: Value) -> String {
        code(&self.schema.execute(self.req(viewer, query, vars)).await)
    }

    async fn exec(&self, sql: &str, binds: &[&str]) {
        let mut q = sqlx::query(sqlx::AssertSqlSafe(sql.to_owned()));
        for b in binds {
            q = q.bind(*b);
        }
        q.execute(&self.db).await.unwrap();
    }

    async fn scalar(&self, sql: &str, binds: &[&str]) -> i64 {
        let mut q = sqlx::query_scalar::<_, i64>(sqlx::AssertSqlSafe(sql.to_owned()));
        for b in binds {
            q = q.bind(*b);
        }
        q.fetch_one(&self.db).await.unwrap()
    }

    /// The viewer's Inbox (`archived`: the Archive tab) and unread count.
    async fn inbox(&self, viewer: &str, archived: bool) -> (Vec<Value>, i64) {
        let d = self
            .run(viewer, LIST, json!({"w": self.ws, "a": archived}))
            .await;
        (
            d["notifications"].as_array().unwrap().clone(),
            d["notificationUnreadCount"].as_i64().unwrap(),
        )
    }

    async fn kinds(&self, viewer: &str) -> Vec<String> {
        self.inbox(viewer, false)
            .await
            .0
            .iter()
            .map(|n| s(&n["kind"]))
            .collect()
    }

    /// Demo's due-soon / overdue entries (raw SQL date changes by "Planio"
    /// also notify about due date changes).
    async fn due_kinds(&self) -> Vec<String> {
        self.kinds(&self.demo)
            .await
            .into_iter()
            .filter(|k| k == "due_soon" || k == "overdue")
            .collect()
    }

    /// Top-level project tasks of "My Workspace" (first `n`).
    async fn tasks(&self, n: i64) -> Vec<String> {
        sqlx::query_scalar(
            "SELECT pt.task_id FROM project_tasks pt JOIN projects p ON p.id = pt.project_id \
             JOIN tasks t ON t.id = pt.task_id \
             WHERE p.workspace_id = $1 AND t.task_parent_id IS NULL ORDER BY pt.task_id LIMIT $2",
        )
        .bind(&self.ws)
        .bind(n)
        .fetch_all(&self.db)
        .await
        .unwrap()
    }

    async fn project_of(&self, task: &str) -> String {
        sqlx::query_scalar("SELECT project_id FROM project_tasks WHERE task_id = $1 LIMIT 1")
            .bind(task)
            .fetch_one(&self.db)
            .await
            .unwrap()
    }

    /// A task with a clean slate: assigned to and created by `demo`, no collaborators.
    async fn fresh_task(&self, i: usize) -> String {
        let t = self.tasks(10).await[i].clone();
        self.exec(
            "UPDATE tasks SET assignee_id = $2, created_by = $2, completed = false WHERE id = $1",
            &[&t, &self.demo],
        )
        .await;
        self.exec("DELETE FROM task_collaborators WHERE task_id = $1", &[&t])
            .await;
        self.exec("DELETE FROM notifications", &[]).await;
        t
    }

    async fn assign(&self, viewer: &str, task: &str, to: Option<&str>) {
        let input = match to {
            Some(a) => {
                json!({"id": task, "assigneeId": a, "workspaceId": self.ws, "requestId": "r"})
            }
            None => {
                json!({"id": task, "clearTeammate": true, "workspaceId": self.ws, "requestId": "r"})
            }
        };
        self.run(
            viewer,
            "mutation($i: UpdateTaskInput!) { updateTask(input: $i) { id } }",
            json!({"i": input}),
        )
        .await;
    }

    async fn update_task(&self, viewer: &str, input: Value) {
        let mut input = input;
        input["workspaceId"] = json!(self.ws);
        input["requestId"] = json!("r");
        self.run(
            viewer,
            "mutation($i: UpdateTaskInput!) { updateTask(input: $i) { id } }",
            json!({"i": input}),
        )
        .await;
    }

    async fn comment(&self, viewer: &str, task: &str, body: Value) -> String {
        let d = self
            .run(
                viewer,
                "mutation($i: CreateTaskFeedInput!) { createTaskFeed(input: $i) { id } }",
                json!({"i": {"taskId": task, "teammateId": viewer, "description": body, "workspaceId": self.ws, "requestId": "r"}}),
            )
            .await;
        s(&d["createTaskFeed"]["id"])
    }

    async fn set_prefs(&self, viewer: &str, input: Value) {
        let mut input = input;
        input["requestId"] = json!("r");
        self.run(
            viewer,
            "mutation($i: UpdateMyPreferencesInput!) { updateMyPreferences(input: $i) { emailFrequency } }",
            json!({"i": input}),
        )
        .await;
    }
}

// ------------------------------------------------------------------ mailer

#[derive(Default)]
struct TestMailer {
    sent: Mutex<Vec<OutgoingEmail>>,
    /// Fail this many sends first.
    fail: Mutex<u32>,
}

impl Mailer for TestMailer {
    fn send<'a>(&'a self, email: &'a OutgoingEmail) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            let mut f = self.fail.lock().unwrap();
            if *f > 0 {
                *f -= 1;
                return Err("smtp down".into());
            }
            self.sent.lock().unwrap().push(email.clone());
            Ok(())
        })
    }
    fn transport(&self) -> &'static str {
        "test"
    }
}

fn config() -> JobsConfig {
    JobsConfig {
        secret: b"test-secret".to_vec(),
        base_url: "https://planio.test".into(),
        email_delay: Duration::ZERO,
        tick: Duration::from_secs(1),
    }
}

// ------------------------------------------------------------------ tests

#[tokio::test]
async fn assignment_actor_and_cancel() {
    with_env(|e| async move {
        let t = e.fresh_task(0).await;
        e.assign(&e.demo, &t, Some(&e.alex)).await;
        let (alex, unread) = e.inbox(&e.alex, false).await;
        assert_eq!(alex.len(), 1, "{alex:?}");
        assert_eq!(alex[0]["kind"], "assigned");
        assert_eq!(alex[0]["category"], "assigned");
        assert_eq!(alex[0]["actorId"], json!(e.demo));
        assert_eq!(alex[0]["taskId"], json!(t));
        assert_eq!(alex[0]["task"]["id"], json!(t));
        assert_eq!(unread, 1);
        // The actor gets nothing for their own change (demo was unassigned by
        // themselves).
        assert!(e.kinds(&e.demo).await.is_empty());

        // Assigning yourself: nothing.
        e.assign(&e.sam, &t, Some(&e.sam)).await;
        assert!(e.kinds(&e.sam).await.is_empty());
        // Alex was unassigned right after being assigned: the unread entry
        // goes away instead of a new "unassigned" one.
        assert!(e.kinds(&e.alex).await.is_empty());

        // An older assignment that was seen: "unassigned".
        e.assign(&e.demo, &t, Some(&e.alex)).await;
        let (alex, _) = e.inbox(&e.alex, false).await;
        e.run(
            &e.alex,
            "mutation($i: MarkNotificationsReadInput!) { markNotificationsRead(input: $i) }",
            json!({"i": {"workspaceId": e.ws, "ids": [alex[0]["id"]], "requestId": "r"}}),
        )
        .await;
        e.assign(&e.demo, &t, Some(&e.sam)).await;
        let kinds = e.kinds(&e.alex).await;
        assert_eq!(kinds, vec!["unassigned", "assigned"]);
        // Sam was unassigned a moment ago and assigned again: the two cancel out.
        assert!(e.kinds(&e.sam).await.is_empty());
        // Later (once seen), a new assignment is news again.
        e.run(
            &e.sam,
            "mutation($w: ID!) { markNotificationsRead(input: {workspaceId: $w, requestId: \"r\"}) }",
            json!({"w": e.ws}),
        )
        .await;
        e.assign(&e.demo, &t, None).await;
        e.exec("DELETE FROM notifications WHERE recipient_id = $1", &[&e.sam]).await;
        e.assign(&e.demo, &t, Some(&e.sam)).await;
        assert_eq!(e.kinds(&e.sam).await, vec!["assigned"]);
    })
    .await;
}

#[tokio::test]
async fn comments_mentions_and_coalescing() {
    with_env(|e| async move {
        let t = e.fresh_task(1).await;
        // Sam follows the task.
        e.run(
            &e.demo,
            "mutation($i: CreateTaskCollaboratorInput!) { createTaskCollaborator(input: $i) { id } }",
            json!({"i": {"taskId": t, "teammateId": e.sam, "workspaceId": e.ws, "requestId": "r"}}),
        )
        .await;
        assert_eq!(e.kinds(&e.sam).await, vec!["collaborator_added"]);

        // Alex comments and mentions Sam; demo (assignee + creator) gets a comment.
        let f1 = e.comment(&e.alex, &t, doc("Have a look ", Some(&e.sam))).await;
        let (sam, _) = e.inbox(&e.sam, false).await;
        assert_eq!(sam[0]["kind"], "mentioned");
        assert_eq!(sam[0]["data"]["source"], "comment");
        assert_eq!(sam[0]["taskFeedId"], json!(f1));
        assert!(s(&sam[0]["data"]["excerpt"]).starts_with("Have a look @"));
        assert_eq!(sam.len(), 2, "mentioned instead of commented: {sam:?}");
        let (demo, _) = e.inbox(&e.demo, false).await;
        assert_eq!(demo.len(), 1);
        assert_eq!(demo[0]["kind"], "commented");
        assert_eq!(demo[0]["count"], 1);
        // Alex (the author) gets nothing.
        assert!(e.kinds(&e.alex).await.is_empty());

        // A second comment within the window coalesces.
        let f2 = e.comment(&e.alex, &t, doc("And another thing", None)).await;
        let (demo, unread) = e.inbox(&e.demo, false).await;
        assert_eq!(demo.len(), 1);
        assert_eq!(demo[0]["count"], 2);
        assert_eq!(demo[0]["taskFeedId"], json!(f2));
        assert_eq!(demo[0]["data"]["feedIds"], json!([f1, f2]));
        assert_eq!(unread, 1);
        // Sam (collaborator) now gets the comment too.
        assert!(e.kinds(&e.sam).await.contains(&"commented".to_owned()));

        // Once read, the next comment is a new entry.
        e.run(
            &e.demo,
            "mutation($w: ID!) { markNotificationsRead(input: {workspaceId: $w, requestId: \"r\"}) }",
            json!({"w": e.ws}),
        )
        .await;
        e.comment(&e.alex, &t, doc("Third", None)).await;
        let (demo, unread) = e.inbox(&e.demo, false).await;
        assert_eq!(demo.len(), 2);
        assert_eq!(unread, 1);

        // Editing a comment to add a mention notifies only the new person.
        e.run(
            &e.alex,
            "mutation($i: UpdateTaskFeedInput!) { updateTaskFeed(input: $i) { id } }",
            json!({"i": {"id": f2, "description": doc("And another thing ", Some(&e.demo)), "workspaceId": e.ws, "requestId": "r"}}),
        )
        .await;
        assert_eq!(e.kinds(&e.demo).await[0], "mentioned");

        // Mention in the task description.
        e.update_task(&e.alex, json!({"id": t, "description": doc("Spec by ", Some(&e.sam))}))
            .await;
        let sam = e.inbox(&e.sam, false).await.0;
        assert!(sam.iter().any(|n| n["kind"] == "mentioned" && n["data"]["source"] == "task"));
    })
    .await;
}

#[tokio::test]
async fn privacy_hidden_tasks_never_notify() {
    with_env(|e| async move {
        let t = e.fresh_task(2).await;
        let p = e.project_of(&t).await;
        // Private project without Alex.
        e.run(
            &e.demo,
            "mutation($i: SetProjectPrivacyInput!) { setProjectPrivacy(input: $i) { id } }",
            json!({"i": {"id": p, "isPrivate": true, "requestId": "r"}}),
        )
        .await;
        e.exec(
            "DELETE FROM project_teammates WHERE project_id = $1 AND teammate_id = $2",
            &[&p, &e.alex],
        )
        .await;
        e.exec("DELETE FROM notifications", &[]).await;
        // A mention of Alex on a task he can't see: nothing.
        e.comment(&e.demo, &t, doc("Ping ", Some(&e.alex))).await;
        e.update_task(&e.demo, json!({"id": t, "description": doc("Doc ", Some(&e.alex))}))
            .await;
        assert!(e.kinds(&e.alex).await.is_empty());
        // Status updates go to members only.
        e.run(
            &e.demo,
            "mutation($i: CreateProjectStatusUpdateInput!) { createProjectStatusUpdate(input: $i) { id } }",
            json!({"i": {"projectId": p, "status": "AT_RISK", "title": "Slipping", "requestId": "r"}}),
        )
        .await;
        assert!(e.kinds(&e.alex).await.is_empty());
        let sam_member = e
            .scalar(
                "SELECT count(*) FROM project_teammates WHERE project_id = $1 AND teammate_id = $2",
                &[&p, &e.sam],
            )
            .await
            > 0;
        assert_eq!(
            e.kinds(&e.sam).await.contains(&"status_update".to_owned()),
            sam_member
        );

        // An entry about a task that becomes hidden later is no longer listed.
        let t2: String = sqlx::query_scalar(
            "SELECT pt.task_id FROM project_tasks pt JOIN projects p ON p.id = pt.project_id \
             WHERE p.workspace_id = $1 AND p.id <> $2 ORDER BY pt.task_id LIMIT 1",
        )
        .bind(&e.ws)
        .bind(&p)
        .fetch_one(&e.db)
        .await
        .unwrap();
        e.exec("UPDATE tasks SET assignee_id = $2, created_by = $2 WHERE id = $1", &[&t2, &e.demo])
            .await;
        e.exec("DELETE FROM task_collaborators WHERE task_id = $1", &[&t2]).await;
        let p2 = e.project_of(&t2).await;
        e.update_task(&e.demo, json!({"id": t2, "description": doc("Hey ", Some(&e.alex))}))
            .await;
        assert_eq!(e.kinds(&e.alex).await, vec!["mentioned"]);
        e.exec(
            "UPDATE projects SET is_private = true WHERE id = $1",
            &[&p2],
        )
        .await;
        e.exec(
            "DELETE FROM project_teammates WHERE project_id = $1 AND teammate_id = $2",
            &[&p2, &e.alex],
        )
        .await;
        let (alex, unread) = e.inbox(&e.alex, false).await;
        assert!(alex.is_empty());
        assert_eq!(unread, 0);
    })
    .await;
}

#[tokio::test]
async fn preferences_and_mutes_filter_generation() {
    with_env(|e| async move {
        let t = e.fresh_task(4).await;
        e.set_prefs(&e.demo, json!({"inboxNotifications": {"comments": false}}))
            .await;
        e.comment(&e.alex, &t, doc("Quiet please", None)).await;
        assert!(e.kinds(&e.demo).await.is_empty());
        // Mentions are still on.
        e.comment(&e.alex, &t, doc("But you ", Some(&e.demo))).await;
        assert_eq!(e.kinds(&e.demo).await, vec!["mentioned"]);
        e.set_prefs(&e.demo, json!({"inboxNotifications": {"comments": true}}))
            .await;

        // Mute the task: nothing about it.
        e.exec("DELETE FROM notifications", &[]).await;
        let m = "mutation($i: SetNotificationMuteInput!) { setNotificationMute(input: $i) }";
        e.run(
            &e.demo,
            m,
            json!({"i": {"workspaceId": e.ws, "targetId": t, "muted": true, "requestId": "r"}}),
        )
        .await;
        let q = "query($t: ID!) { notificationMuted(targetId: $t) }";
        assert_eq!(e.run(&e.demo, q, json!({"t": t})).await["notificationMuted"], true);
        e.comment(&e.alex, &t, doc("Muted ", Some(&e.demo))).await;
        assert!(e.kinds(&e.demo).await.is_empty());
        e.run(
            &e.demo,
            m,
            json!({"i": {"workspaceId": e.ws, "targetId": t, "muted": false, "requestId": "r"}}),
        )
        .await;

        // Mute the project: its tasks are muted too.
        let p = e.project_of(&t).await;
        e.run(
            &e.demo,
            m,
            json!({"i": {"workspaceId": e.ws, "targetId": p, "muted": true, "requestId": "r"}}),
        )
        .await;
        assert_eq!(e.run(&e.demo, q, json!({"t": t})).await["notificationMuted"], true);
        e.comment(&e.alex, &t, doc("Still muted", None)).await;
        assert!(e.kinds(&e.demo).await.is_empty());
        // Alex can't mute something outside the workspace / hidden.
        assert_eq!(
            e.err(
                &e.alex,
                m,
                json!({"i": {"workspaceId": e.ws, "targetId": "0BAnope", "muted": true, "requestId": "r"}}),
            )
            .await,
            "NOT_FOUND"
        );
    })
    .await;
}

#[tokio::test]
async fn likes_updates_and_membership() {
    with_env(|e| async move {
        let t = e.fresh_task(5).await;
        // Like on demo's task.
        e.run(
            &e.alex,
            "mutation($i: CreateTaskLikeInput!) { createTaskLike(input: $i) { id } }",
            json!({"i": {"taskId": t, "teammateId": e.alex, "workspaceId": e.ws, "requestId": "r"}}),
        )
        .await;
        e.run(
            &e.sam,
            "mutation($i: CreateTaskLikeInput!) { createTaskLike(input: $i) { id } }",
            json!({"i": {"taskId": t, "teammateId": e.sam, "workspaceId": e.ws, "requestId": "r"}}),
        )
        .await;
        let (demo, _) = e.inbox(&e.demo, false).await;
        assert_eq!(demo.len(), 1, "likes coalesce: {demo:?}");
        assert_eq!(demo[0]["kind"], "liked");
        assert_eq!(demo[0]["actorIds"], json!([e.alex, e.sam]));

        // Completion and due date changes notify followers (not the actor).
        e.exec("DELETE FROM notifications", &[]).await;
        e.update_task(&e.alex, json!({"id": t, "dueDate": "2030-01-01T00:00:00Z"}))
            .await;
        e.update_task(&e.alex, json!({"id": t, "dueDate": "2030-01-02T00:00:00Z"}))
            .await;
        let (demo, _) = e.inbox(&e.demo, false).await;
        assert_eq!(demo.len(), 1);
        assert_eq!(demo[0]["kind"], "due_date_changed");
        assert_eq!(demo[0]["count"], 2);
        assert_eq!(demo[0]["data"]["dueDate"], "2030-01-02T00:00:00+00:00");
        e.update_task(&e.alex, json!({"id": t, "completed": true}))
            .await;
        assert_eq!(e.kinds(&e.demo).await[0], "completed");

        // Added to a project.
        let p = e.project_of(&t).await;
        e.exec(
            "DELETE FROM project_teammates WHERE project_id = $1 AND teammate_id = $2",
            &[&p, &e.sam],
        )
        .await;
        e.run(
            &e.demo,
            "mutation($i: CreateProjectTeammateInput!) { createProjectTeammate(input: $i) { id } }",
            json!({"i": {"projectId": p, "teammateId": e.sam, "role": "Member", "isOwner": false, "requestId": "r"}}),
        )
        .await;
        let sam = e.inbox(&e.sam, false).await.0;
        let added = sam.iter().find(|n| n["kind"] == "project_added").expect("project_added");
        assert_eq!(added["projectId"], json!(p));

        // A new task in the project: its members hear about it, coalesced.
        let section: String = sqlx::query_scalar(
            "SELECT id FROM project_task_sections WHERE project_id = $1 LIMIT 1",
        )
        .bind(&p)
        .fetch_one(&e.db)
        .await
        .unwrap();
        e.exec("DELETE FROM notifications", &[]).await;
        let d = e
            .run(
                &e.alex,
                "mutation($i: CreateProjectTaskInput!) { createProjectTask(input: $i) { taskId } }",
                json!({"i": {"projectId": p, "projectTaskSectionId": section, "createdBy": e.alex, "workspaceId": e.ws, "requestId": "r"}}),
            )
            .await;
        let new_task = s(&d["createProjectTask"]["taskId"]);
        let demo = e.inbox(&e.demo, false).await.0;
        let added = demo.iter().find(|n| n["kind"] == "task_added").expect("task_added");
        assert_eq!(added["data"]["taskIds"], json!([new_task]));
    })
    .await;
}

#[tokio::test]
async fn messages_and_invites() {
    with_env(|e| async move {
        e.run(
            &e.demo,
            "mutation($i: CreateWorkspaceMessageInput!) { createWorkspaceMessage(input: $i) { id } }",
            json!({"i": {"workspaceId": e.ws, "title": "Plans", "body": doc("Thoughts ", Some(&e.alex)), "requestId": "r"}}),
        )
        .await;
        let alex = e.inbox(&e.alex, false).await.0;
        assert_eq!(alex.len(), 1);
        assert_eq!(alex[0]["kind"], "mentioned");
        assert_eq!(alex[0]["data"]["source"], "message");
        assert_eq!(alex[0]["data"]["title"], "Plans");
        assert!(alex[0]["messageId"].is_string());

        // Invite accepted.
        let d = e
            .run(
                &e.demo,
                "mutation($i: CreateWorkspaceInviteInput!) { createWorkspaceInvite(input: $i) { token } }",
                json!({"i": {"workspaceId": e.ws, "email": "new@example.com", "role": "MEMBER", "requestId": "r"}}),
            )
            .await;
        let token = s(&d["createWorkspaceInvite"]["token"]);
        let newbie = planio_core::id::new_id("0AC");
        e.exec(
            "INSERT INTO teammates (id, name, email, image) VALUES ($1, 'New', 'new@example.com', '')",
            &[&newbie],
        )
        .await;
        planio_core::onboarding::provision_teammate(&e.db, &newbie, "New")
            .await
            .unwrap();
        // Signing up provisions a personal workspace: no notifications for that.
        assert_eq!(
            e.scalar("SELECT count(*) FROM notifications WHERE recipient_id = $1", &[&newbie])
                .await,
            0
        );
        e.run(
            &newbie,
            "mutation($t: String!) { acceptWorkspaceInvite(input: { token: $t, requestId: \"r\" }) { id } }",
            json!({"t": token}),
        )
        .await;
        let demo = e.inbox(&e.demo, false).await.0;
        let acc = demo
            .iter()
            .find(|n| n["kind"] == "invite_accepted")
            .expect("invite_accepted");
        assert_eq!(acc["actorId"], json!(newbie));
        assert_eq!(acc["data"]["email"], "new@example.com");
    })
    .await;
}

#[tokio::test]
async fn read_archive_and_live_events() {
    with_env(|e| async move {
        let t = e.fresh_task(6).await;
        // Live: Alex's Inbox hears about the assignment as it commits.
        let sub = "subscription($w: ID!) { notificationEvents(workspaceId: $w, requestId: \"alex-tab\") { action ids unreadCount notification { id kind taskId actorId } } }";
        let mut stream = e
            .schema
            .execute_stream(e.req(&e.alex, sub, json!({"w": e.ws})));
        let (ev, _) = tokio::join!(
            tokio::time::timeout(Duration::from_secs(10), stream.next()),
            async {
                tokio::time::sleep(Duration::from_millis(300)).await;
                e.assign(&e.demo, &t, Some(&e.alex)).await;
            }
        );
        let ev = ev.expect("no event").expect("stream ended");
        assert!(ev.errors.is_empty(), "{:?}", ev.errors);
        let ev = ev.data.into_json().unwrap()["notificationEvents"].clone();
        assert_eq!(ev["action"], "upsert");
        assert_eq!(ev["notification"]["kind"], "assigned");
        assert_eq!(ev["notification"]["taskId"], json!(t));
        assert_eq!(ev["unreadCount"], 1);
        // Sam never sees Alex's events.
        let mut sam_stream = e
            .schema
            .execute_stream(e.req(&e.sam, sub, json!({"w": e.ws})));
        let id = s(&ev["notification"]["id"]);

        // Read from another tab: Alex's subscription gets it (not the sender's own).
        let (ev, _) = tokio::join!(
            tokio::time::timeout(Duration::from_secs(10), stream.next()),
            async {
                tokio::time::sleep(Duration::from_millis(200)).await;
                e.run(
                    &e.alex,
                    "mutation($i: MarkNotificationsReadInput!) { markNotificationsRead(input: $i) }",
                    json!({"i": {"workspaceId": e.ws, "ids": [id], "requestId": "other-tab"}}),
                )
                .await;
            }
        );
        let ev = ev.unwrap().unwrap().data.into_json().unwrap()["notificationEvents"].clone();
        assert_eq!(ev["action"], "read");
        assert_eq!(ev["ids"], json!([id]));
        assert_eq!(ev["unreadCount"], 0);
        assert!(
            tokio::time::timeout(Duration::from_millis(300), sam_stream.next())
                .await
                .is_err(),
            "sam got alex's event"
        );

        // Unread again, archive, Archive tab, unarchive, archive all.
        let m = "mutation($i: MarkNotificationsReadInput!) { markNotificationsRead(input: $i) }";
        e.run(&e.alex, m, json!({"i": {"workspaceId": e.ws, "ids": [id], "read": false, "requestId": "r"}}))
            .await;
        assert_eq!(e.inbox(&e.alex, false).await.1, 1);
        let a = "mutation($i: ArchiveNotificationsInput!) { archiveNotifications(input: $i) }";
        let d = e
            .run(&e.alex, a, json!({"i": {"workspaceId": e.ws, "ids": [id], "requestId": "r"}}))
            .await;
        assert_eq!(d["archiveNotifications"], json!([id]));
        let (inbox, unread) = e.inbox(&e.alex, false).await;
        assert!(inbox.is_empty());
        assert_eq!(unread, 0);
        let archived = e.inbox(&e.alex, true).await.0;
        assert_eq!(archived.len(), 1);
        assert_eq!(archived[0]["isArchived"], true);
        assert_eq!(archived[0]["isRead"], true);
        e.run(&e.alex, a, json!({"i": {"workspaceId": e.ws, "ids": [id], "archived": false, "requestId": "r"}}))
            .await;
        assert_eq!(e.inbox(&e.alex, false).await.0.len(), 1);
        // Someone else's ids are ignored.
        let d = e
            .run(&e.sam, a, json!({"i": {"workspaceId": e.ws, "ids": [id], "requestId": "r"}}))
            .await;
        assert_eq!(d["archiveNotifications"], json!([]));
        // Archive all.
        e.update_task(&e.demo, json!({"id": t, "description": doc("x ", Some(&e.alex))}))
            .await;
        let d = e
            .run(&e.alex, a, json!({"i": {"workspaceId": e.ws, "requestId": "r"}}))
            .await;
        assert_eq!(d["archiveNotifications"].as_array().unwrap().len(), 2);
        assert!(e.inbox(&e.alex, false).await.0.is_empty());
        // Not a member: forbidden.
        let outsider = planio_core::id::new_id("0AC");
        e.exec(
            "INSERT INTO teammates (id, name, email, image) VALUES ($1, 'O', 'o@example.com', '')",
            &[&outsider],
        )
        .await;
        assert_eq!(e.err(&outsider, LIST, json!({"w": e.ws, "a": false})).await, "FORBIDDEN");
        assert_eq!(e.err("", LIST, json!({"w": e.ws, "a": false})).await, "UNAUTHENTICATED");
    })
    .await;
}

#[tokio::test]
async fn reminders_fire_once() {
    with_env(|e| async move {
        let t = e.fresh_task(7).await;
        let c = "mutation($i: CreateTaskReminderInput!) { createTaskReminder(input: $i) { id taskId remindAt note } }";
        let soon = (chrono::Utc::now() + chrono::Duration::hours(1)).to_rfc3339();
        let d = e
            .run(
                &e.alex,
                c,
                json!({"i": {"taskId": t, "workspaceId": e.ws, "remindAt": soon, "note": "Call Sam", "requestId": "r"}}),
            )
            .await;
        let id = s(&d["createTaskReminder"]["id"]);
        let list = "query($t: ID) { myTaskReminders(taskId: $t) { id note } }";
        assert_eq!(e.run(&e.alex, list, json!({"t": t})).await["myTaskReminders"][0]["id"], json!(id));
        // Private to their owner.
        assert!(e.run(&e.sam, list, json!({"t": t})).await["myTaskReminders"].as_array().unwrap().is_empty());
        assert_eq!(
            e.err(&e.sam, "mutation($i: DeleteTaskReminderInput!) { deleteTaskReminder(input: $i) }", json!({"i": {"id": id, "requestId": "r"}})).await,
            "NOT_FOUND"
        );
        // In the past: refused.
        let past = (chrono::Utc::now() - chrono::Duration::hours(1)).to_rfc3339();
        assert_eq!(
            e.err(&e.alex, c, json!({"i": {"taskId": t, "workspaceId": e.ws, "remindAt": past, "requestId": "r"}})).await,
            "BAD_USER_INPUT"
        );

        // Not due yet: nothing.
        let mailer = TestMailer::default();
        jobs::run_once(&e.db, &mailer, &config()).await.unwrap();
        assert!(!e.kinds(&e.alex).await.contains(&"reminder".to_owned()));
        // Due: fires once, even when two schedulers run at the same time.
        e.exec("UPDATE task_reminders SET remind_at = now() - interval '1 minute' WHERE id = $1", &[&id])
            .await;
        let (a, b) = tokio::join!(
            planio_core::repo::notify::jobs::fire_reminders(&e.db),
            planio_core::repo::notify::jobs::fire_reminders(&e.db)
        );
        assert_eq!(a.unwrap() + b.unwrap(), 1);
        jobs::run_once(&e.db, &mailer, &config()).await.unwrap();
        let alex = e.inbox(&e.alex, false).await.0;
        let reminders: Vec<&Value> = alex.iter().filter(|n| n["kind"] == "reminder").collect();
        assert_eq!(reminders.len(), 1);
        assert_eq!(reminders[0]["data"]["note"], "Call Sam");
        assert!(e.run(&e.alex, list, json!({"t": t})).await["myTaskReminders"].as_array().unwrap().is_empty());
        // ... and is emailed (reminders are on for email by default).
        let sent = mailer.sent.lock().unwrap().clone();
        assert!(sent.iter().any(|m| m.subject.starts_with("Reminder")), "{sent:?}");

        // Cancel.
        let d = e
            .run(&e.alex, c, json!({"i": {"taskId": t, "workspaceId": e.ws, "remindAt": soon, "requestId": "r"}}))
            .await;
        let id2 = s(&d["createTaskReminder"]["id"]);
        e.run(&e.alex, "mutation($i: DeleteTaskReminderInput!) { deleteTaskReminder(input: $i) }", json!({"i": {"id": id2, "requestId": "r"}}))
            .await;
        assert_eq!(e.scalar("SELECT count(*) FROM task_reminders WHERE id = $1", &[&id2]).await, 0);
    })
    .await;
}

#[tokio::test]
async fn due_soon_and_overdue_alerts_once() {
    with_env(|e| async move {
        let t = e.fresh_task(8).await;
        e.exec("UPDATE tasks SET due_time = NULL, due_date = now() + interval '3 hours' WHERE id = $1", &[&t])
            .await;
        // Other tasks of demo shouldn't interfere with the count below.
        e.exec("UPDATE tasks SET due_date = NULL, due_time = NULL WHERE id <> $1", &[&t])
            .await;
        e.exec("DELETE FROM notifications", &[]).await;
        let n = planio_core::repo::notify::jobs::run_due_alerts(&e.db).await.unwrap();
        assert_eq!(n, 1);
        assert_eq!(planio_core::repo::notify::jobs::run_due_alerts(&e.db).await.unwrap(), 0);
        assert_eq!(e.due_kinds().await, vec!["due_soon"]);
        // Overdue.
        e.exec("UPDATE tasks SET due_date = now() - interval '1 hour' WHERE id = $1", &[&t])
            .await;
        assert_eq!(planio_core::repo::notify::jobs::run_due_alerts(&e.db).await.unwrap(), 1);
        assert_eq!(e.due_kinds().await, vec!["overdue", "due_soon"]);
        // Completed tasks are not alerted.
        e.exec("UPDATE tasks SET completed = true, due_date = now() + interval '5 hours' WHERE id = $1", &[&t])
            .await;
        assert_eq!(planio_core::repo::notify::jobs::run_due_alerts(&e.db).await.unwrap(), 0);
        // Turned off in preferences: not created.
        e.set_prefs(&e.demo, json!({"inboxNotifications": {"dueSoon": false}})).await;
        e.exec("UPDATE tasks SET completed = false, due_date = now() + interval '6 hours' WHERE id = $1", &[&t])
            .await;
        assert_eq!(planio_core::repo::notify::jobs::run_due_alerts(&e.db).await.unwrap(), 1);
        assert_eq!(e.due_kinds().await.len(), 2);
    })
    .await;
}

#[tokio::test]
async fn emails_instant_digest_retry_and_unsubscribe() {
    with_env(|e| async move {
        e.exec("UPDATE tasks SET due_date = NULL, due_time = NULL", &[]).await;
        let t = e.fresh_task(9).await;
        let cfg = config();
        let mailer = TestMailer::default();

        // Instant: an assignment is emailed with a one-click unsubscribe link.
        e.assign(&e.demo, &t, Some(&e.alex)).await;
        // Within the settle delay: not yet.
        let slow = JobsConfig { email_delay: Duration::from_secs(600), ..cfg.clone() };
        jobs::run_once(&e.db, &mailer, &slow).await.unwrap();
        assert!(mailer.sent.lock().unwrap().is_empty());
        let r = jobs::run_once(&e.db, &mailer, &cfg).await.unwrap();
        assert_eq!(r.instant_emails, 1);
        let sent = mailer.sent.lock().unwrap().clone();
        assert_eq!(sent.len(), 1);
        let m = &sent[0];
        assert!(m.to.contains('@'));
        assert!(m.subject.contains("assigned you a task"), "{}", m.subject);
        assert!(m.text.contains(&format!("https://planio.test/inbox/task/{t}")));
        assert!(m.html.as_deref().unwrap().contains("Open in Planio"));
        let url = m.unsubscribe_url.clone().unwrap();
        let token = url.split("t=").nth(1).unwrap();
        assert_eq!(
            verify_unsubscribe_token(b"test-secret", token),
            Some((e.alex.clone(), "assigned".into()))
        );
        // Sent once.
        assert_eq!(jobs::run_once(&e.db, &mailer, &cfg).await.unwrap().instant_emails, 0);
        assert_eq!(e.scalar("SELECT count(*) FROM notification_emails WHERE teammate_id = $1", &[&e.alex]).await, 1);

        // Read before the email goes out: skipped.
        e.exec("DELETE FROM notifications", &[]).await;
        e.update_task(&e.demo, json!({"id": t, "description": doc("Hi ", Some(&e.alex))})).await;
        e.run(&e.alex, "mutation($w: ID!) { markNotificationsRead(input: {workspaceId: $w, requestId: \"r\"}) }", json!({"w": e.ws}))
            .await;
        jobs::run_once(&e.db, &mailer, &cfg).await.unwrap();
        assert_eq!(mailer.sent.lock().unwrap().len(), 1);
        assert_eq!(
            e.scalar("SELECT count(*) FROM notifications WHERE recipient_id = $1 AND email_state = 'skipped'", &[&e.alex])
                .await,
            1
        );

        // Email preference off for a kind (likes are off by default).
        e.run(
            &e.alex,
            "mutation($i: CreateTaskLikeInput!) { createTaskLike(input: $i) { id } }",
            json!({"i": {"taskId": t, "teammateId": e.alex, "workspaceId": e.ws, "requestId": "r"}}),
        )
        .await;
        jobs::run_once(&e.db, &mailer, &cfg).await.unwrap();
        assert_eq!(mailer.sent.lock().unwrap().len(), 1);

        // Retries with backoff, then success.
        e.exec("DELETE FROM notifications", &[]).await;
        e.assign(&e.demo, &t, Some(&e.sam)).await;
        // Only Sam's entry (Alex's "unassigned" is not part of this check).
        e.exec("DELETE FROM notifications WHERE recipient_id <> $1", &[&e.sam]).await;
        let sent_before = mailer.sent.lock().unwrap().len();
        *mailer.fail.lock().unwrap() = 1;
        let r = jobs::run_once(&e.db, &mailer, &cfg).await.unwrap();
        assert_eq!(r.failed, 1);
        let (state, attempts): (String, i32) = sqlx::query_as(
            "SELECT email_state, email_attempts FROM notifications WHERE recipient_id = $1",
        )
        .bind(&e.sam)
        .fetch_one(&e.db)
        .await
        .unwrap();
        assert_eq!((state.as_str(), attempts), ("pending", 1));
        // Backing off: not retried right away.
        assert_eq!(jobs::run_once(&e.db, &mailer, &cfg).await.unwrap().instant_emails, 0);
        e.exec("UPDATE notifications SET email_next_at = now() WHERE recipient_id = $1", &[&e.sam])
            .await;
        assert_eq!(jobs::run_once(&e.db, &mailer, &cfg).await.unwrap().instant_emails, 1);
        assert_eq!(mailer.sent.lock().unwrap().len(), sent_before + 1);
        assert_eq!(
            e.scalar("SELECT count(*) FROM notification_emails WHERE error IS NOT NULL", &[]).await,
            1
        );

        // Hourly digest: entries wait, then go out together.
        e.exec("DELETE FROM notifications", &[]).await;
        e.set_prefs(&e.demo, json!({"emailFrequency": "HOURLY"})).await;
        e.comment(&e.alex, &t, doc("One", None)).await;
        e.assign(&e.alex, &t, Some(&e.demo)).await;
        e.assign(&e.sam, &t, Some(&e.sam)).await;
        e.assign(&e.alex, &t, Some(&e.demo)).await;
        // Only demo's entries matter here.
        e.exec("DELETE FROM notifications WHERE recipient_id <> $1", &[&e.demo]).await;
        let before = mailer.sent.lock().unwrap().len();
        jobs::run_once(&e.db, &mailer, &cfg).await.unwrap();
        assert_eq!(mailer.sent.lock().unwrap().len(), before, "no digest before the hour");
        e.exec(
            "UPDATE notifications SET updated_at = now() - interval '2 hours' WHERE recipient_id = $1",
            &[&e.demo],
        )
        .await;
        let pending = e
            .scalar("SELECT count(*) FROM notifications WHERE recipient_id = $1 AND email_state = 'pending'", &[&e.demo])
            .await;
        assert!(pending >= 2, "{pending}");
        let r = jobs::run_once(&e.db, &mailer, &cfg).await.unwrap();
        assert_eq!(r.digests, 1);
        let digest = mailer.sent.lock().unwrap().last().cloned().unwrap();
        assert!(digest.subject.contains("new notifications"), "{}", digest.subject);
        assert!(digest.text.contains("My Workspace") || digest.text.contains(seed::workspace::MY_WORKSPACE));
        let token = digest.unsubscribe_url.unwrap();
        let token = token.split("t=").nth(1).unwrap().to_owned();
        assert_eq!(verify_unsubscribe_token(b"test-secret", &token).unwrap().1, "all");
        // The next one waits for the period.
        e.comment(&e.alex, &t, doc("Two", None)).await;
        e.exec("DELETE FROM notifications WHERE recipient_id <> $1", &[&e.demo]).await;
        e.exec("UPDATE notifications SET updated_at = now() - interval '2 hours' WHERE recipient_id = $1 AND email_state = 'pending'", &[&e.demo])
            .await;
        assert_eq!(jobs::run_once(&e.db, &mailer, &cfg).await.unwrap().digests, 0);

        // One-click unsubscribe (signed): all emails off.
        let (who, scope) = verify_unsubscribe_token(b"test-secret", &token).unwrap();
        unsubscribe(&e.db, &who, &scope).await.unwrap();
        let p = e.run(&e.demo, "{ myPreferences { emailFrequency emailNotifications { comments } } }", json!({})).await;
        assert_eq!(p["myPreferences"]["emailFrequency"], "OFF");
        // A category token turns one kind off.
        let t2 = unsubscribe_token(b"test-secret", &e.alex, "comments");
        let (who, scope) = verify_unsubscribe_token(b"test-secret", &t2).unwrap();
        unsubscribe(&e.db, &who, &scope).await.unwrap();
        let p = e.run(&e.alex, "{ myPreferences { emailFrequency emailNotifications { comments mentions } } }", json!({})).await;
        assert_eq!(p["myPreferences"]["emailNotifications"]["comments"], false);
        assert_eq!(p["myPreferences"]["emailNotifications"]["mentions"], true);
        assert!(verify_unsubscribe_token(b"wrong", &t2).is_none());
    })
    .await;
}

#[tokio::test]
async fn task_history_records_changes() {
    with_env(|e| async move {
        let t = e.fresh_task(0).await;
        e.exec("DELETE FROM task_history", &[]).await;
        e.update_task(&e.alex, json!({"id": t, "name": "Draft"}))
            .await;
        e.update_task(&e.alex, json!({"id": t, "name": "Draft v2"}))
            .await;
        e.update_task(&e.sam, json!({"id": t, "assigneeId": e.sam}))
            .await;
        e.update_task(&e.sam, json!({"id": t, "dueDate": "2031-05-01T00:00:00Z"}))
            .await;
        e.update_task(&e.sam, json!({"id": t, "completed": true}))
            .await;
        let tag: String = sqlx::query_scalar("SELECT id FROM tags WHERE workspace_id = $1 LIMIT 1")
            .bind(&e.ws)
            .fetch_one(&e.db)
            .await
            .unwrap();
        e.exec("DELETE FROM task_tags WHERE task_id = $1", &[&t])
            .await;
        e.exec("DELETE FROM task_history WHERE field = 'tag'", &[])
            .await;
        e.run(
            &e.alex,
            "mutation($i: CreateTaskTagInput!) { createTaskTag(input: $i) { id } }",
            json!({"i": {"taskId": t, "tagId": tag, "workspaceId": e.ws, "requestId": "r"}}),
        )
        .await;
        let q = "query($t: ID!) { taskHistory(taskId: $t) { field actorId oldValue newValue } }";
        let h = e.run(&e.demo, q, json!({"t": t})).await["taskHistory"]
            .as_array()
            .unwrap()
            .clone();
        let fields: Vec<String> = h.iter().map(|x| s(&x["field"])).collect();
        assert_eq!(
            fields,
            vec!["name", "assignee", "dueDate", "completed", "tag"],
            "{h:?}"
        );
        // Two renames by Alex coalesce: first old value, last new value.
        assert_eq!(h[0]["actorId"], json!(e.alex));
        assert_eq!(h[0]["newValue"], "Draft v2");
        assert_eq!(h[1]["actorId"], json!(e.sam));
        assert_eq!(h[1]["oldValue"]["id"], json!(e.demo));
        assert_eq!(h[1]["newValue"]["id"], json!(e.sam));
        assert_eq!(h[3]["newValue"], true);
        assert_eq!(h[4]["actorId"], json!(e.alex));
        assert!(h[4]["oldValue"].is_null());

        // Renaming back within the window removes the entry.
        e.update_task(&e.sam, json!({"id": t, "dueDate": "2031-06-01T00:00:00Z"}))
            .await;
        let old_due = h[2]["oldValue"].clone();
        if old_due.is_null() {
            e.update_task(&e.sam, json!({"id": t, "clearDueDate": true}))
                .await;
            let h = e.run(&e.demo, q, json!({"t": t})).await["taskHistory"]
                .as_array()
                .unwrap()
                .clone();
            assert!(!h.iter().any(|x| x["field"] == "dueDate"), "{h:?}");
        }

        // Hidden task: NOT_FOUND.
        let p = e.project_of(&t).await;
        e.exec("UPDATE projects SET is_private = true WHERE id = $1", &[&p])
            .await;
        e.exec(
            "DELETE FROM project_teammates WHERE project_id = $1 AND teammate_id = $2",
            &[&p, &e.alex],
        )
        .await;
        e.exec(
            "UPDATE tasks SET assignee_id = $2 WHERE id = $1",
            &[&t, &e.demo],
        )
        .await;
        e.exec("DELETE FROM task_collaborators WHERE task_id = $1", &[&t])
            .await;
        assert_eq!(e.err(&e.alex, q, json!({"t": t})).await, "NOT_FOUND");
    })
    .await;
}

#[tokio::test]
async fn seeded_activity_is_migrated() {
    with_env(|e| async move {
        let (inbox, unread) = e.inbox(&e.demo, false).await;
        let archived = e.inbox(&e.demo, true).await.0;
        assert!(!inbox.is_empty());
        assert!(!archived.is_empty());
        assert!(inbox.iter().any(|n| n["kind"] == "task_added"));
        assert!(inbox.iter().any(|n| n["kind"] == "assigned"));
        assert!(unread > 0);
        // Migrated entries are not emailed.
        let mailer = TestMailer::default();
        jobs::run_once(&e.db, &mailer, &config()).await.unwrap();
        assert!(
            !mailer
                .sent
                .lock()
                .unwrap()
                .iter()
                .any(|m| m.subject.contains("added")),
        );
        // Running the conversion again adds nothing.
        let n: i32 = sqlx::query_scalar("SELECT planio_notifications_from_activities()")
            .fetch_one(&e.db)
            .await
            .unwrap();
        assert_eq!(n, 0);
    })
    .await;
}
