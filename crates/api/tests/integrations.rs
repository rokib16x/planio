//! Integration tests for the integrations group: command-palette search
//! privacy, intake forms (public and members-only submissions, spam
//! protection, file attachments, field mapping), webhooks (signatures,
//! retries with backoff against a local receiver, SSRF refusal, auto-disable,
//! privacy), importers (every source preset, dry run, idempotent re-runs)
//! and docs (permissions, versions, restore).
//!
//! They need a Postgres server: set `PLANIO_TEST_DATABASE_URL` (e.g.
//! `postgres://planio:planio@localhost:5433/`). Each test creates a
//! `planio_integ_*` database with the demo data and drops it afterwards.
//! Without the variable the tests are skipped.

use std::{
    collections::VecDeque,
    future::Future,
    panic::AssertUnwindSafe,
    sync::{Arc, Mutex},
    time::Duration,
};

use async_graphql::{Request, Response, Variables};
use chrono::Utc;
use futures::FutureExt;
use planio_api::{PlanioSchema, Viewer, build_schema};
use planio_core::{
    db::Db,
    events::{Event, EventBus},
    onboarding,
    repo::{
        integrations::{
            forms::{self, CaptchaConfig, SubmitInput, SubmitOutcome, UploadedFile},
            webhooks::{self, WebhookConfig},
        },
        media::Media,
    },
    seed,
};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};

struct Env {
    schema: PlanioSchema,
    bus: EventBus,
    db: Db,
    /// Owner of "My Workspace".
    demo: String,
    /// Members of "My Workspace".
    alex: String,
    sam: String,
    ws: String,
    /// A teammate with only their own workspace.
    outsider: String,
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
        "planio_integ_{}",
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

    let result = AssertUnwindSafe(async {
        seed::run(&db).await.expect("seed");
        let by_email = async |email: &str| -> String {
            sqlx::query_scalar("SELECT id FROM teammates WHERE email = $1")
                .bind(email)
                .fetch_one(&db)
                .await
                .unwrap()
        };
        let demo = by_email(seed::teammate::DEMO_EMAIL).await;
        let alex = by_email("alex.rivera@planio.dev").await;
        let sam = by_email("sam.taylor@planio.dev").await;
        let ws: String = sqlx::query_scalar("SELECT id FROM workspaces WHERE name = $1")
            .bind(seed::workspace::MY_WORKSPACE)
            .fetch_one(&db)
            .await
            .unwrap();
        // Alex and Sam are plain members of "My Workspace".
        sqlx::query(
            "UPDATE workspace_teammates SET role = 'Member', is_owner = false WHERE workspace_id = $1 AND teammate_id = ANY($2)",
        )
        .bind(&ws)
        .bind(vec![alex.clone(), sam.clone()])
        .execute(&db)
        .await
        .unwrap();
        let outsider = new_teammate(&db, "outsider@example.com", "Outsider").await;
        let bus = EventBus::new();
        let env = Env {
            schema: build_schema(db.clone(), bus.clone()),
            bus,
            db: db.clone(),
            demo,
            alex,
            sam,
            ws,
            outsider,
        };
        f(env).await;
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

async fn new_teammate(db: &Db, email: &str, name: &str) -> String {
    let id = planio_core::id::new_id("0AC");
    sqlx::query("INSERT INTO teammates (id, name, email, image) VALUES ($1, $2, $3, '')")
        .bind(&id)
        .bind(name)
        .bind(email)
        .execute(db)
        .await
        .unwrap();
    onboarding::provision_teammate(db, &id, name).await.unwrap();
    id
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
        let r = Request::new(query).variables(Variables::from_json(vars));
        if viewer.is_empty() {
            r
        } else {
            r.data(Viewer {
                teammate_id: Some(viewer.to_owned()),
            })
        }
    }

    async fn try_run(&self, viewer: &str, query: &str, vars: Value) -> Response {
        self.schema.execute(self.req(viewer, query, vars)).await
    }

    async fn run(&self, viewer: &str, query: &str, vars: Value) -> Value {
        let resp = self.try_run(viewer, query, vars).await;
        assert!(resp.errors.is_empty(), "{query}\n=> {:?}", resp.errors);
        resp.data.into_json().unwrap()
    }

    async fn err(&self, viewer: &str, query: &str, vars: Value) -> String {
        code(&self.try_run(viewer, query, vars).await)
    }

    async fn count(&self, sql: &str, binds: &[&str]) -> i64 {
        let mut q = sqlx::query_scalar::<_, i64>(sqlx::AssertSqlSafe(sql.to_owned()));
        for b in binds {
            q = q.bind(*b);
        }
        q.fetch_one(&self.db).await.unwrap()
    }

    async fn exec(&self, sql: &str, binds: &[&str]) {
        let mut q = sqlx::query(sqlx::AssertSqlSafe(sql.to_owned()));
        for b in binds {
            q = q.bind(*b);
        }
        q.execute(&self.db).await.unwrap();
    }

    /// A new project by demo (alex and sam added as members unless private).
    async fn project(&self, name: &str, private: bool) -> String {
        let p = self
            .run(
                &self.demo,
                "mutation($input: CreateProjectInput!) { createProject(input: $input) { id } }",
                json!({ "input": { "workspaceId": self.ws, "createdBy": self.demo, "name": name,
                                    "isPrivate": private, "requestId": "r" } }),
            )
            .await;
        let id = s(&p["createProject"]["id"]);
        if !private {
            for t in [&self.alex, &self.sam] {
                self.run(
                    &self.demo,
                    "mutation($input: CreateProjectTeammateInput!) { createProjectTeammate(input: $input) { id } }",
                    json!({ "input": { "projectId": id, "teammateId": t, "role": "", "isOwner": false, "requestId": "r" } }),
                )
                .await;
            }
        }
        id
    }

    /// A task in the project's first section (through the project import).
    async fn task(&self, project: &str, name: &str) -> String {
        self.run(
            &self.demo,
            "mutation($input: ImportProjectCsvInput!) { importProjectCsv(input: $input) { tasksCreated } }",
            json!({ "input": { "projectId": project, "csv": format!("Name\n{name}\n"), "requestId": "r" } }),
        )
        .await;
        sqlx::query_scalar(
            "SELECT t.id FROM tasks t JOIN project_tasks pt ON pt.task_id = t.id WHERE pt.project_id = $1 AND t.name = $2",
        )
        .bind(project)
        .bind(name)
        .fetch_one(&self.db)
        .await
        .unwrap()
    }
}

// ---------------------------------------------------------------------------
// Palette

const SEARCH: &str = "query($w: ID!, $q: String!) { paletteSearch(workspaceId: $w, query: $q) { kind id title href projectId } }";

fn titles(d: &Value) -> Vec<String> {
    d["paletteSearch"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| s(&i["title"]))
        .collect()
}

#[tokio::test]
async fn palette_search_respects_privacy() {
    with_env(|e| async move {
        let open = e.project("Zebra launch", false).await;
        let secret = e.project("Zebra secret plans", true).await;
        e.task(&open, "Zebra copy review").await;
        let hidden_task = e.task(&secret, "Zebra acquisition memo").await;

        // Demo (member of both) finds both projects and tasks; fuzzy order.
        let d = e
            .run(&e.demo, SEARCH, json!({"w": e.ws, "q": "zebra"}))
            .await;
        let t = titles(&d);
        assert!(t.contains(&"Zebra secret plans".to_owned()), "{t:?}");
        assert!(t.contains(&"Zebra acquisition memo".to_owned()));
        let d = e
            .run(&e.demo, SEARCH, json!({"w": e.ws, "q": "zbrsec"}))
            .await;
        assert_eq!(
            titles(&d).first().map(String::as_str),
            Some("Zebra secret plans")
        );

        // Alex is not in the private project: nothing from it.
        let d = e
            .run(&e.alex, SEARCH, json!({"w": e.ws, "q": "zebra"}))
            .await;
        let t = titles(&d);
        assert!(t.contains(&"Zebra launch".to_owned()));
        assert!(t.contains(&"Zebra copy review".to_owned()));
        assert!(
            !t.iter()
                .any(|x| x.contains("secret") || x.contains("acquisition")),
            "{t:?}"
        );

        // People, saved searches and the trash.
        let d = e
            .run(&e.alex, SEARCH, json!({"w": e.ws, "q": "sam tay"}))
            .await;
        assert_eq!(d["paletteSearch"][0]["kind"], json!("person"));
        e.run(
            &e.demo,
            "mutation($i: ProjectActionInput!) { deleteProject(input: $i) { id } }",
            json!({"i": {"id": open, "requestId": "r"}}),
        )
        .await;
        let d = e
            .run(&e.alex, SEARCH, json!({"w": e.ws, "q": "zebra"}))
            .await;
        assert!(
            titles(&d).is_empty(),
            "trashed project still found: {:?}",
            titles(&d)
        );

        // Outsiders can't search the workspace at all.
        assert_eq!(
            e.err(&e.outsider, SEARCH, json!({"w": e.ws, "q": "zebra"}))
                .await,
            "NOT_FOUND"
        );

        // Recent items are re-checked: a task that turned private disappears.
        let visit = "mutation($i: RecordPaletteVisitInput!) { recordPaletteVisit(input: $i) }";
        e.run(
            &e.demo,
            visit,
            json!({"i": {"workspaceId": e.ws, "kind": "task", "targetId": hidden_task}}),
        )
        .await;
        let recent = "query($w: ID!) { paletteRecent(workspaceId: $w) { id kind } }";
        let d = e.run(&e.demo, recent, json!({"w": e.ws})).await;
        assert_eq!(d["paletteRecent"][0]["id"], json!(hidden_task));
        e.run(
            &e.alex,
            visit,
            json!({"i": {"workspaceId": e.ws, "kind": "task", "targetId": hidden_task}}),
        )
        .await;
        let d = e.run(&e.alex, recent, json!({"w": e.ws})).await;
        assert!(d["paletteRecent"].as_array().unwrap().is_empty());
        assert_eq!(
            e.err(
                &e.demo,
                visit,
                json!({"i": {"workspaceId": e.ws, "kind": "bogus", "targetId": "x"}})
            )
            .await,
            "BAD_USER_INPUT"
        );
    })
    .await;
}

// ---------------------------------------------------------------------------
// Forms

const CREATE_FORM: &str = "mutation($i: CreateIntakeFormInput!) { createIntakeForm(input: $i) { id link isEnabled fields { id kind mapTo } } }";
const UPDATE_FORM: &str = "mutation($i: UpdateIntakeFormInput!) { updateIntakeForm(input: $i) { id isEnabled membersOnly } }";
const SUBMIT: &str = "mutation($i: SubmitIntakeFormInput!) { submitIntakeForm(input: $i) { ok taskId confirmationMessage } }";

fn values(pairs: &[(&str, &str)]) -> Value {
    json!(
        pairs
            .iter()
            .map(|(f, v)| json!({"fieldId": f, "value": v}))
            .collect::<Vec<_>>()
    )
}

#[tokio::test]
async fn forms_public_submission_and_mapping() {
    with_env(|e| async move {
        let project = e.project("Requests", false).await;
        e.exec(
            "INSERT INTO project_task_sections (id, name, project_id) VALUES ('0AYintake1', 'Triage', $1)",
            &[&project],
        )
        .await;
        e.exec(
            "INSERT INTO tags (id, name, workspace_id, color_id) SELECT '0AStagbug', 'Bug', $1, id FROM colors LIMIT 1",
            &[&e.ws],
        )
        .await;
        let fields = json!([
            {"id": "title", "kind": "short_text", "label": "Title", "required": true, "mapTo": "name"},
            {"id": "details", "kind": "long_text", "label": "Details", "mapTo": "description"},
            {"id": "due", "kind": "date", "label": "Needed by", "mapTo": "due_date"},
            {"id": "owner", "kind": "email", "label": "Owner", "mapTo": "assignee"},
            {"id": "area", "kind": "single_choice", "label": "Area", "options": ["Triage", "Other"], "mapTo": "section"},
            {"id": "kind", "kind": "multi_choice", "label": "Kind", "options": ["Bug", "Idea"], "mapTo": "tags"},
            {"id": "budget", "kind": "number", "label": "Budget"},
            {"id": "contact", "kind": "email", "label": "Your email", "required": true}
        ]);
        // Guests can't create forms; members can.
        e.exec("UPDATE workspace_teammates SET role = 'Guest' WHERE teammate_id = $1 AND workspace_id = $2", &[&e.sam, &e.ws]).await;
        assert_eq!(
            e.err(&e.sam, CREATE_FORM, json!({"i": {"projectId": project, "title": "No", "requestId": "r"}})).await,
            "FORBIDDEN"
        );
        let f = e
            .run(&e.alex, CREATE_FORM, json!({"i": {"projectId": project, "title": "IT requests",
                "fields": fields, "confirmationMessage": "Thanks!", "requestId": "r"}}))
            .await;
        let form = s(&f["createIntakeForm"]["id"]);
        assert_eq!(f["createIntakeForm"]["link"], json!(format!("/forms/{form}")));
        assert_eq!(f["createIntakeForm"]["isEnabled"], json!(false));

        // A disabled form isn't available.
        let public = "query($id: ID!) { publicIntakeForm(id: $id) { title available membersOnly fields { id kind label } } }";
        let p = e.run("", public, json!({"id": form})).await;
        assert_eq!(p["publicIntakeForm"]["available"], json!(false));
        let ok_values = values(&[
            ("title", "Laptop broken"),
            ("details", "Screen flickers"),
            ("due", "2026-12-24"),
            ("owner", "Alex.Rivera@planio.dev"),
            ("area", "Triage"),
            ("kind", "Bug"),
            ("kind", "Idea"),
            ("budget", "250"),
            ("contact", "visitor@example.com"),
        ]);
        assert_eq!(
            e.err("", SUBMIT, json!({"i": {"formId": form, "values": ok_values}})).await,
            "NOT_FOUND"
        );
        e.run(&e.alex, UPDATE_FORM, json!({"i": {"id": form, "isEnabled": true, "requestId": "r"}}))
            .await;

        // Signed out: the public view and a submission that maps every field.
        let p = e.run("", public, json!({"id": form})).await;
        assert_eq!(p["publicIntakeForm"]["available"], json!(true));
        assert_eq!(p["publicIntakeForm"]["fields"].as_array().unwrap().len(), 8);
        let mut rx = e.bus.subscribe();
        let r = e.run("", SUBMIT, json!({"i": {"formId": form, "values": ok_values}})).await;
        assert_eq!(r["submitIntakeForm"]["confirmationMessage"], json!("Thanks!"));
        let task = s(&r["submitIntakeForm"]["taskId"]);
        let (name, due, assignee, created_by): (String, Option<chrono::DateTime<Utc>>, Option<String>, String) =
            sqlx::query_as("SELECT name, due_date, assignee_id, created_by FROM tasks WHERE id = $1")
                .bind(&task)
                .fetch_one(&e.db)
                .await
                .unwrap();
        assert_eq!(name, "Laptop broken");
        assert_eq!(due.unwrap().format("%Y-%m-%d").to_string(), "2026-12-24");
        assert_eq!(assignee.as_deref(), Some(e.alex.as_str()));
        assert_eq!(created_by, e.alex, "anonymous submissions are created by the form's creator");
        assert_eq!(
            e.count("SELECT count(*) FROM project_tasks WHERE task_id = $1 AND project_task_section_id = '0AYintake1'", &[&task]).await,
            1
        );
        // "Bug" is an existing tag ("Idea" isn't, and forms don't create tags).
        assert_eq!(
            e.count("SELECT count(*) FROM task_tags tt JOIN tags g ON g.id = tt.tag_id WHERE tt.task_id = $1 AND g.name = 'Bug'", &[&task]).await,
            1
        );
        assert_eq!(e.count("SELECT count(*) FROM tags WHERE name = 'Idea'", &[]).await, 0);
        let desc: Value = sqlx::query_scalar("SELECT description FROM tasks WHERE id = $1")
            .bind(&task)
            .fetch_one(&e.db)
            .await
            .unwrap();
        let text = planio_core::repo::planning::text::doc_text(&desc);
        assert!(text.contains("Screen flickers") && text.contains("Budget: 250") && text.contains("visitor@example.com"), "{text}");
        assert!(!text.contains("Needed by"), "mapped fields are not repeated: {text}");
        // Broadcast for open views and notifications.
        let mut topics = Vec::new();
        while let Ok(Ok(ev)) = tokio::time::timeout(Duration::from_millis(200), rx.recv()).await {
            topics.push(ev.topic.clone());
            if ev.topic == "intakeFormSubmitted" {
                assert!(ev.payload["notify"].as_array().unwrap().contains(&json!(e.alex)));
                assert_eq!(ev.payload["submitterEmail"], json!("visitor@example.com"));
            }
        }
        // An Inbox entry for the form's creator (notifications area).
        assert!(
            e.count("SELECT count(*) FROM notifications WHERE recipient_id = $1 AND coalesce_key LIKE 'form_submitted:%'", &[&e.alex]).await >= 1
        );
        for t in ["projectTaskCreated", "taskAssigned", "taskTagsUpdated", "intakeFormSubmitted"] {
            assert!(topics.iter().any(|x| x == t), "missing {t} in {topics:?}");
        }
        // The submission list.
        let subs = e
            .run(&e.demo, "query($f: ID!) { intakeFormSubmissions(formId: $f) { taskId submitterEmail answers { label value } } }", json!({"f": form}))
            .await;
        assert_eq!(subs["intakeFormSubmissions"][0]["taskId"], json!(task));
        assert_eq!(e.err(&e.outsider, "query($f: ID!) { intakeFormSubmissions(formId: $f) { id } }", json!({"f": form})).await, "NOT_FOUND");

        // Validation.
        let bad = values(&[("title", "x"), ("contact", "not-an-email")]);
        assert_eq!(e.err("", SUBMIT, json!({"i": {"formId": form, "values": bad}})).await, "BAD_USER_INPUT");
        let missing = values(&[("title", "x")]);
        assert_eq!(e.err("", SUBMIT, json!({"i": {"formId": form, "values": missing}})).await, "BAD_USER_INPUT");

        // Honeypot: accepted silently, nothing created.
        let before = e.count("SELECT count(*) FROM intake_form_submissions", &[]).await;
        let r = e.run("", SUBMIT, json!({"i": {"formId": form, "values": ok_values, "website": "http://spam"}})).await;
        assert_eq!(r["submitIntakeForm"]["ok"], json!(true));
        assert_eq!(r["submitIntakeForm"]["taskId"], Value::Null);
        assert_eq!(e.count("SELECT count(*) FROM intake_form_submissions", &[]).await, before);

        // Rate limit: 5 per client and 10 minutes.
        for _ in 0..(forms::CLIENT_LIMIT - 1) {
            e.run("", SUBMIT, json!({"i": {"formId": form, "values": ok_values}})).await;
        }
        assert_eq!(e.err("", SUBMIT, json!({"i": {"formId": form, "values": ok_values}})).await, "CONFLICT");
        // Another client (a signed-in teammate) is not affected.
        e.run(&e.alex, SUBMIT, json!({"i": {"formId": form, "values": ok_values}})).await;

        // Members only: signed-out → UNAUTHENTICATED, outsiders → FORBIDDEN.
        e.run(&e.alex, UPDATE_FORM, json!({"i": {"id": form, "membersOnly": true, "requestId": "r"}})).await;
        assert_eq!(e.err("", SUBMIT, json!({"i": {"formId": form, "values": ok_values}})).await, "UNAUTHENTICATED");
        assert_eq!(e.err(&e.outsider, SUBMIT, json!({"i": {"formId": form, "values": ok_values}})).await, "FORBIDDEN");
        let r = e.run(&e.sam, SUBMIT, json!({"i": {"formId": form, "values": ok_values}})).await;
        let by_sam = s(&r["submitIntakeForm"]["taskId"]);
        assert_eq!(e.count("SELECT count(*) FROM tasks WHERE id = $1 AND created_by = $2", &[&by_sam, &e.sam]).await, 1);

        // Archived projects close their forms.
        e.exec("UPDATE projects SET archived_at = now() WHERE id = $1", &[&project]).await;
        assert_eq!(e.err(&e.sam, SUBMIT, json!({"i": {"formId": form, "values": ok_values}})).await, "NOT_FOUND");
    })
    .await;
}

#[tokio::test]
async fn forms_file_uploads_become_attachments() {
    with_env(|e| async move {
        let project = e.project("Design requests", false).await;
        let fields = json!([
            {"id": "title", "kind": "short_text", "label": "Title", "required": true, "mapTo": "name"},
            {"id": "mock", "kind": "file", "label": "Mockup", "required": true}
        ]);
        let f = e
            .run(&e.demo, CREATE_FORM, json!({"i": {"projectId": project, "title": "Design", "fields": fields, "isEnabled": true, "requestId": "r"}}))
            .await;
        let form = s(&f["createIntakeForm"]["id"]);
        let dir = std::env::temp_dir().join(format!("planio_integ_media_{}", planio_core::id::new_id("")));
        let media = Media::local(&dir).unwrap();
        let input = |files: Vec<UploadedFile>, ip: &str| SubmitInput {
            values: vec![("title".into(), "New banner".into())],
            files,
            client_ip: ip.into(),
            ..Default::default()
        };
        let file = |field: &str| UploadedFile {
            field_id: field.into(),
            name: "brief.txt".into(),
            bytes: b"Make it pop".to_vec(),
        };
        // A required file field needs a file; files only for file fields.
        assert!(forms::submit(&e.db, &media, &CaptchaConfig::default(), &form, input(vec![], "10.0.0.1")).await.is_err());
        assert!(forms::submit(&e.db, &media, &CaptchaConfig::default(), &form, input(vec![file("title")], "10.0.0.1")).await.is_err());
        let out = forms::submit(&e.db, &media, &CaptchaConfig::default(), &form, input(vec![file("mock")], "10.0.0.1"))
            .await
            .unwrap();
        let SubmitOutcome::Created(sub) = out else {
            panic!("dropped");
        };
        let task = sub.event.task_id.clone();
        let (src, attached, feed_first): (String, bool, bool) = sqlx::query_as(
            "SELECT f.src, f.attached, tf.is_first FROM task_files f JOIN task_feeds tf ON tf.id = f.task_feed_id WHERE f.task_id = $1",
        )
        .bind(&task)
        .fetch_one(&e.db)
        .await
        .unwrap();
        assert!(attached && feed_first);
        let key = media.key_from_src(&src).unwrap();
        let (purpose, ws): (String, Option<String>) =
            sqlx::query_as("SELECT purpose, workspace_id FROM media_objects WHERE key = $1")
                .bind(&key)
                .fetch_one(&e.db)
                .await
                .unwrap();
        assert_eq!(purpose, "attachment");
        assert_eq!(ws.as_deref(), Some(e.ws.as_str()));
        assert!(planio_core::repo::social::files::resolve(&media, &src).unwrap().exists());
        // A refused file (SVG) leaves nothing behind.
        let svg = UploadedFile {
            field_id: "mock".into(),
            name: "x.svg".into(),
            bytes: br#"<svg xmlns="http://www.w3.org/2000/svg"></svg>"#.to_vec(),
        };
        let files_before = e.count("SELECT count(*) FROM media_objects", &[]).await;
        assert!(forms::submit(&e.db, &media, &CaptchaConfig::default(), &form, input(vec![svg], "10.0.0.2")).await.is_err());
        assert_eq!(e.count("SELECT count(*) FROM media_objects", &[]).await, files_before);
        let _ = std::fs::remove_dir_all(dir);
    })
    .await;
}

// ---------------------------------------------------------------------------
// Webhooks

#[derive(Clone, Debug)]
struct Received {
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Received {
    fn header(&self, name: &str) -> String {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.clone())
            .unwrap_or_default()
    }
}

/// A tiny HTTP receiver: answers each request with the next queued status
/// (200 when the queue is empty) and records it.
struct Receiver {
    url: String,
    got: Arc<Mutex<Vec<Received>>>,
    statuses: Arc<Mutex<VecDeque<u16>>>,
}

async fn receiver() -> Receiver {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let got = Arc::new(Mutex::new(Vec::new()));
    let statuses = Arc::new(Mutex::new(VecDeque::new()));
    let (g, st) = (got.clone(), statuses.clone());
    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                return;
            };
            let (g, st) = (g.clone(), st.clone());
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut chunk = [0u8; 4096];
                let (head_end, len) = loop {
                    let n = sock.read(&mut chunk).await.unwrap_or(0);
                    if n == 0 {
                        return;
                    }
                    buf.extend_from_slice(&chunk[..n]);
                    if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        let head = String::from_utf8_lossy(&buf[..i]).to_string();
                        let len = head
                            .lines()
                            .find_map(|l| {
                                let (k, v) = l.split_once(':')?;
                                k.eq_ignore_ascii_case("content-length")
                                    .then(|| v.trim().parse::<usize>().ok())?
                            })
                            .unwrap_or(0);
                        break (i + 4, len);
                    }
                };
                while buf.len() < head_end + len {
                    let n = sock.read(&mut chunk).await.unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    buf.extend_from_slice(&chunk[..n]);
                }
                let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
                let headers = head
                    .lines()
                    .skip(1)
                    .filter_map(|l| l.split_once(':'))
                    .map(|(k, v)| (k.trim().to_owned(), v.trim().to_owned()))
                    .collect();
                g.lock().unwrap().push(Received {
                    headers,
                    body: buf[head_end..].to_vec(),
                });
                let code = st.lock().unwrap().pop_front().unwrap_or(200);
                let resp = format!(
                    "HTTP/1.1 {code} X\r\ncontent-length: 2\r\nconnection: close\r\n\r\nok"
                );
                let _ = sock.write_all(resp.as_bytes()).await;
            });
        }
    });
    Receiver {
        url: format!("http://127.0.0.1:{port}/hook"),
        got,
        statuses,
    }
}

const CREATE_HOOK: &str = "mutation($i: CreateWebhookInput!) { createWebhook(input: $i) { secret webhook { id secretHint isEnabled } } }";

fn local_cfg() -> WebhookConfig {
    WebhookConfig {
        policy: webhooks::allow_all(),
        retry_base: Duration::from_secs(30),
        ..WebhookConfig::default()
    }
}

/// Create a webhook (valid public URL), then point it at the receiver.
async fn hook(e: &Env, viewer: &str, events: &[&str], url: &str) -> (String, String) {
    let d = e
        .run(viewer, CREATE_HOOK, json!({"i": {"workspaceId": e.ws, "url": "https://example.com/hook", "events": events}}))
        .await;
    let id = s(&d["createWebhook"]["webhook"]["id"]);
    e.exec("UPDATE webhooks SET url = $2 WHERE id = $1", &[&id, url])
        .await;
    (id, s(&d["createWebhook"]["secret"]))
}

/// Run `action`, then feed every bus event it raised to the capture.
async fn captured<F: Future>(e: &Env, action: F) -> usize {
    let mut rx = e.bus.subscribe();
    action.await;
    let mut n = 0;
    while let Ok(Ok(ev)) = tokio::time::timeout(Duration::from_millis(200), rx.recv()).await {
        n += webhooks::capture(&e.db, &ev).await.unwrap().len();
    }
    n
}

async fn status_of(e: &Env, webhook: &str) -> (String, i32) {
    sqlx::query_as("SELECT status, attempts FROM webhook_deliveries WHERE webhook_id = $1 ORDER BY created_at DESC LIMIT 1")
        .bind(webhook)
        .fetch_one(&e.db)
        .await
        .unwrap()
}

#[tokio::test]
async fn webhooks_signed_delivery_retries_and_log() {
    with_env(|e| async move {
        let rcv = receiver().await;
        // Admins only.
        assert_eq!(
            e.err(&e.alex, CREATE_HOOK, json!({"i": {"workspaceId": e.ws, "url": "https://example.com/h", "events": ["task.created"]}})).await,
            "FORBIDDEN"
        );
        assert_eq!(e.err(&e.alex, "query($w: ID!) { webhooks(workspaceId: $w) { id } }", json!({"w": e.ws})).await, "FORBIDDEN");
        let (hook_id, secret) = hook(&e, &e.demo, &["task.created", "project.updated", "comment.added"], &rcv.url).await;
        assert!(secret.starts_with("whsec_"));

        // A task created through the API becomes one `task.created` delivery
        // (seen twice, enqueued once).
        let project = e.project("Hooks", false).await;
        let mut rx = e.bus.subscribe();
        let task = e.task(&project, "Ship webhooks").await;
        let mut events: Vec<Event> = Vec::new();
        while let Ok(Ok(ev)) = tokio::time::timeout(Duration::from_millis(200), rx.recv()).await {
            events.push(ev);
        }
        let mut n = 0;
        for ev in events.iter().chain(events.iter()) {
            n += webhooks::capture(&e.db, ev).await.unwrap().len();
        }
        assert_eq!(n, 1, "deduplicated across instances");
        let cfg = local_cfg();
        let now = Utc::now();
        assert_eq!(webhooks::deliver_due(&e.db, &cfg, now, 20).await.unwrap(), 1);
        let got = rcv.got.lock().unwrap().clone();
        assert_eq!(got.len(), 1);
        let r = &got[0];
        assert_eq!(r.header("x-planio-event"), "task.created");
        assert_eq!(r.header("content-type"), "application/json");
        assert!(webhooks::verify_signature(&secret, &r.header("x-planio-signature"), &r.body, Utc::now().timestamp(), Duration::from_secs(300)));
        assert!(!webhooks::verify_signature("whsec_wrong", &r.header("x-planio-signature"), &r.body, Utc::now().timestamp(), Duration::from_secs(300)));
        let body: Value = serde_json::from_slice(&r.body).unwrap();
        assert_eq!(body["type"], json!("task.created"));
        assert_eq!(body["workspaceId"], json!(e.ws));
        assert_eq!(body["data"]["task"]["id"], json!(task));
        assert_eq!(body["data"]["projectIds"], json!([project]));
        assert!(s(&body["id"]).starts_with("evt_"));
        assert_eq!(status_of(&e, &hook_id).await, ("succeeded".into(), 1));

        // Retries with exponential backoff: 500, 503, then 200.
        rcv.statuses.lock().unwrap().extend([500, 503]);
        let d = e.run(&e.demo, "mutation($id: ID!) { sendTestWebhook(id: $id) { id status eventType } }", json!({"id": hook_id})).await;
        let delivery = s(&d["sendTestWebhook"]["id"]);
        assert_eq!(d["sendTestWebhook"]["eventType"], json!("ping"));
        // Postgres keeps microseconds: drop the rest (Linux clocks give
        // nanoseconds), or the stored time reads back a hair under t0 + 30 s.
        let t0 = chrono::SubsecRound::trunc_subsecs(Utc::now(), 6);
        webhooks::deliver_due(&e.db, &cfg, t0, 20).await.unwrap();
        let (st, next, code): (String, chrono::DateTime<Utc>, Option<i32>) =
            sqlx::query_as("SELECT status, next_attempt_at, response_code FROM webhook_deliveries WHERE id = $1")
                .bind(&delivery)
                .fetch_one(&e.db)
                .await
                .unwrap();
        assert_eq!((st.as_str(), code), ("pending", Some(500)));
        assert_eq!((next - t0).num_seconds(), 30);
        // Not due yet.
        assert_eq!(webhooks::deliver_due(&e.db, &cfg, t0 + chrono::Duration::seconds(10), 20).await.unwrap(), 0);
        let t1 = t0 + chrono::Duration::seconds(31);
        webhooks::deliver_due(&e.db, &cfg, t1, 20).await.unwrap();
        let next2: chrono::DateTime<Utc> = sqlx::query_scalar("SELECT next_attempt_at FROM webhook_deliveries WHERE id = $1")
            .bind(&delivery)
            .fetch_one(&e.db)
            .await
            .unwrap();
        assert_eq!((next2 - t1).num_seconds(), 60, "the delay doubles");
        assert_eq!(e.count("SELECT consecutive_failures::bigint FROM webhooks WHERE id = $1", &[&hook_id]).await, 2);
        webhooks::deliver_due(&e.db, &cfg, t1 + chrono::Duration::seconds(61), 20).await.unwrap();
        let log = e
            .run(&e.demo, "query($id: ID!) { webhookDeliveries(webhookId: $id) { id status attempts responseCode latencyMs } }", json!({"id": hook_id}))
            .await;
        let last = &log["webhookDeliveries"][0];
        assert_eq!(last["status"], json!("succeeded"));
        assert_eq!(last["attempts"], json!(3));
        assert_eq!(last["responseCode"], json!(200));
        assert!(last["latencyMs"].is_number());
        assert_eq!(e.count("SELECT consecutive_failures::bigint FROM webhooks WHERE id = $1", &[&hook_id]).await, 0);

        // Redeliver queues a copy of the same event.
        let r = e
            .run(&e.demo, "mutation($id: ID!) { redeliverWebhookDelivery(id: $id) { id status payload } }", json!({"id": delivery}))
            .await;
        assert_eq!(r["redeliverWebhookDelivery"]["status"], json!("pending"));
        assert_ne!(s(&r["redeliverWebhookDelivery"]["id"]), delivery);
        webhooks::deliver_due(&e.db, &cfg, Utc::now(), 20).await.unwrap();
        let got = rcv.got.lock().unwrap().clone();
        let ids: Vec<Value> = got.iter().rev().take(2).map(|r| serde_json::from_slice::<Value>(&r.body).unwrap()["id"].clone()).collect();
        assert_eq!(ids[0], ids[1], "same event id");

        // A comment is `comment.added`; Alex (member, not admin) can't see the log.
        let n = captured(&e, async {
            let feed = "mutation($input: CreateTaskFeedInput!) { createTaskFeed(input: $input) { id } }";
            e.run(&e.demo, feed, json!({"input": {"taskId": task, "teammateId": e.demo, "workspaceId": e.ws, "requestId": "r",
                "description": {"type": "doc", "content": [{"type": "paragraph", "content": [{"type": "text", "text": "LGTM"}]}]}}}))
                .await;
        })
        .await;
        assert_eq!(n, 1);
        assert_eq!(e.err(&e.alex, "query($id: ID!) { webhookDeliveries(webhookId: $id) { id } }", json!({"id": hook_id})).await, "NOT_FOUND");
    })
    .await;
}

#[tokio::test]
async fn webhooks_ssrf_auto_disable_and_privacy() {
    with_env(|e| async move {
        // SSRF: private targets are refused when saved.
        for url in ["http://127.0.0.1:9/x", "http://localhost:8080/x", "http://169.254.169.254/latest/meta-data", "http://10.0.0.5/x", "ftp://example.com/x", "http://[::1]:8080/x"] {
            assert_eq!(
                e.err(&e.demo, CREATE_HOOK, json!({"i": {"workspaceId": e.ws, "url": url, "events": ["ping"]}})).await,
                "BAD_USER_INPUT",
                "{url}"
            );
        }
        assert_eq!(
            e.err(&e.demo, CREATE_HOOK, json!({"i": {"workspaceId": e.ws, "url": "https://example.com", "events": ["task.exploded"]}})).await,
            "BAD_USER_INPUT"
        );
        // …and again at delivery time (e.g. a name that now resolves to a
        // private address): nothing reaches the receiver.
        let rcv = receiver().await;
        let (blocked, _) = hook(&e, &e.demo, &["project.updated"], &rcv.url).await;
        e.run(&e.demo, "mutation($id: ID!) { sendTestWebhook(id: $id) { id } }", json!({"id": blocked})).await;
        webhooks::deliver_due(&e.db, &WebhookConfig::default(), Utc::now(), 20).await.unwrap();
        assert!(rcv.got.lock().unwrap().is_empty());
        let err: String = sqlx::query_scalar("SELECT error FROM webhook_deliveries WHERE webhook_id = $1")
            .bind(&blocked)
            .fetch_one(&e.db)
            .await
            .unwrap();
        assert!(err.contains("private address"), "{err}");
        e.run(&e.demo, "mutation($id: ID!) { deleteWebhook(id: $id) }", json!({"id": blocked})).await;

        // Auto-disable after repeated failures.
        let cfg = WebhookConfig {
            auto_disable_after: 3,
            ..local_cfg()
        };
        let (failing, _) = hook(&e, &e.demo, &["project.updated"], &rcv.url).await;
        rcv.statuses.lock().unwrap().extend([500; 10]);
        let mut now = Utc::now();
        for _ in 0..3 {
            e.run(&e.demo, "mutation($id: ID!) { sendTestWebhook(id: $id) { id } }", json!({"id": failing})).await;
            webhooks::deliver_due(&e.db, &cfg, now, 20).await.unwrap();
            now += chrono::Duration::seconds(1);
        }
        let w = e
            .run(&e.demo, "query($id: ID!) { webhook(id: $id) { isEnabled disabledReason consecutiveFailures } }", json!({"id": failing}))
            .await;
        assert_eq!(w["webhook"]["isEnabled"], json!(false));
        assert!(s(&w["webhook"]["disabledReason"]).contains("3 failed"));
        // Disabled webhooks get nothing; re-enabling resets the count.
        let project = e.project("Disabled", false).await;
        let n = captured(&e, async {
            e.run(&e.demo, "mutation($i: UpdateProjectInput!) { updateProject(input: $i) { id } }",
                json!({"i": {"id": project, "name": "Renamed", "workspaceId": e.ws, "requestId": "r"}})).await;
        })
        .await;
        assert_eq!(n, 0);
        let w = e
            .run(&e.demo, "mutation($i: UpdateWebhookInput!) { updateWebhook(input: $i) { isEnabled consecutiveFailures disabledReason } }", json!({"i": {"id": failing, "isEnabled": true}}))
            .await;
        assert_eq!(w["updateWebhook"]["consecutiveFailures"], json!(0));
        assert_eq!(w["updateWebhook"]["disabledReason"], json!(""));
        e.run(&e.demo, "mutation($id: ID!) { deleteWebhook(id: $id) }", json!({"id": failing})).await;

        // Privacy: Alex becomes an admin but is not in the private project;
        // his webhook doesn't hear about it, demo's does.
        e.exec("UPDATE workspace_teammates SET role = 'Admin' WHERE teammate_id = $1 AND workspace_id = $2", &[&e.alex, &e.ws]).await;
        let (alex_hook, _) = hook(&e, &e.alex, &["task.created", "project.updated"], &rcv.url).await;
        let (demo_hook, _) = hook(&e, &e.demo, &["task.created", "project.updated"], &rcv.url).await;
        let secret = e.project("Board secrets", true).await;
        let open = e.project("Open plans", false).await;
        captured(&e, async {
            e.task(&secret, "Confidential").await;
            e.task(&open, "Public").await;
        })
        .await;
        let types = |hook: String| {
            let db = e.db.clone();
            async move {
                sqlx::query_scalar::<_, Value>("SELECT payload FROM webhook_deliveries WHERE webhook_id = $1 ORDER BY created_at")
                    .bind(hook)
                    .fetch_all(&db)
                    .await
                    .unwrap()
                    .into_iter()
                    .map(|p| s(&p["data"]["task"]["name"]))
                    .collect::<Vec<_>>()
            }
        };
        assert_eq!(types(alex_hook.clone()).await, vec!["Public"]);
        assert_eq!(types(demo_hook.clone()).await, vec!["Confidential", "Public"]);
        // A demoted creator's webhook receives nothing.
        e.exec("UPDATE workspace_teammates SET role = 'Member' WHERE teammate_id = $1 AND workspace_id = $2", &[&e.alex, &e.ws]).await;
        captured(&e, async {
            e.task(&open, "After demotion").await;
        })
        .await;
        assert_eq!(types(alex_hook).await, vec!["Public"]);
        assert_eq!(types(demo_hook).await.len(), 3);
    })
    .await;
}

// ---------------------------------------------------------------------------
// Importers

const PREVIEW: &str = "query($i: PreviewImportInput!) { previewImport(input: $i) { headers mapping { name section assignee parent externalId } sample { name section completed tags parent subtasks comments } report { rows tasksCreated subtasksCreated sectionsCreated tagsCreated commentsCreated completed assigned unmatchedAssignees skippedExisting warnings } alreadyImportedAt } }";
const START: &str =
    "mutation($i: StartImportInput!) { startImport(input: $i) { id status total } }";

fn fixture(name: &str) -> String {
    std::fs::read_to_string(format!(
        "{}/tests/fixtures/import/{name}",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap()
}

async fn wait_job(e: &Env, id: &str) -> Value {
    for _ in 0..200 {
        let d = e
            .run(&e.demo, "query($id: ID!) { importJob(id: $id) { status error processed total report { rows tasksCreated subtasksCreated commentsCreated assigned unmatchedAssignees skippedExisting sectionsCreated tagsCreated completed warnings } } }", json!({"id": id}))
            .await;
        let st = s(&d["importJob"]["status"]);
        if st == "succeeded" || st == "failed" {
            return d["importJob"].clone();
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("import {id} did not finish");
}

/// Task names of a project (top-level) and subtasks: `(name, parent name)`.
async fn imported(e: &Env, project: &str) -> (Vec<String>, Vec<(String, String)>) {
    let top: Vec<String> = sqlx::query_scalar(
        "SELECT t.name FROM tasks t JOIN project_tasks pt ON pt.task_id = t.id WHERE pt.project_id = $1 ORDER BY t.name",
    )
    .bind(project)
    .fetch_all(&e.db)
    .await
    .unwrap();
    let subs: Vec<(String, String)> = sqlx::query_as(
        r#"SELECT c.name, p.name FROM tasks c JOIN tasks p ON p.id = c.task_parent_id
           JOIN project_tasks pt ON pt.task_id = p.id WHERE pt.project_id = $1 ORDER BY c.name"#,
    )
    .bind(project)
    .fetch_all(&e.db)
    .await
    .unwrap();
    (top, subs)
}

async fn run_import(e: &Env, project: &str, source: &str, file: &str) -> Value {
    let content = fixture(file);
    let d = e
        .run(&e.demo, START, json!({"i": {"projectId": project, "source": source, "fileName": file, "content": content}}))
        .await;
    wait_job(e, &s(&d["startImport"]["id"])).await
}

#[tokio::test]
async fn importers_presets_dry_run_and_idempotency() {
    with_env(|e| async move {
        // Trello CSV: dry run first (nothing written).
        let p1 = e.project("From Trello", false).await;
        let tasks_before = e.count("SELECT count(*) FROM tasks", &[]).await;
        let d = e
            .run(&e.demo, PREVIEW, json!({"i": {"projectId": p1, "source": "trello", "content": fixture("trello.csv")}}))
            .await;
        let pv = &d["previewImport"];
        assert_eq!(pv["mapping"]["name"], json!("Card Name"));
        assert_eq!(pv["mapping"]["externalId"], json!("Card ID"));
        assert_eq!(pv["report"]["tasksCreated"], json!(3));
        assert_eq!(pv["report"]["completed"], json!(1));
        assert_eq!(pv["report"]["assigned"], json!(2));
        assert_eq!(pv["report"]["unmatchedAssignees"], json!(["Jordan Unknown"]));
        assert_eq!(pv["report"]["sectionsCreated"], json!(["In progress", "Done", "Backlog"]));
        assert_eq!(pv["sample"][1]["tags"], json!(["Docs", "Urgent"]));
        assert_eq!(e.count("SELECT count(*) FROM tasks", &[]).await, tasks_before, "dry run writes nothing");
        let job = run_import(&e, &p1, "trello", "trello.csv").await;
        assert_eq!(job["status"], json!("succeeded"), "{job}");
        assert_eq!(job["processed"], json!(3));
        assert_eq!(job["report"]["tasksCreated"], json!(3));
        let (top, _) = imported(&e, &p1).await;
        assert_eq!(top, vec!["Design landing page", "Fix signup bug", "Write release notes"]);
        assert_eq!(e.count("SELECT count(*) FROM tasks t JOIN project_tasks pt ON pt.task_id = t.id WHERE pt.project_id = $1 AND t.completed", &[&p1]).await, 1);
        assert_eq!(
            e.count("SELECT count(*) FROM tasks WHERE name = 'Design landing page' AND assignee_id = $1 AND due_date IS NOT NULL", &[&e.alex]).await,
            1
        );
        assert_eq!(
            e.count("SELECT count(*) FROM teammate_tasks tt JOIN tasks t ON t.id = tt.task_id WHERE t.name = 'Design landing page' AND tt.teammate_id = $1", &[&e.alex]).await,
            1,
            "assigned tasks are in the assignee's My Tasks"
        );
        assert_eq!(e.count("SELECT count(*) FROM tags WHERE workspace_id = $1 AND name IN ('Design', 'Docs', 'Urgent', 'Bug')", &[&e.ws]).await, 4);

        // Re-running the same file is refused; with force nothing is duplicated.
        assert_eq!(
            e.err(&e.demo, START, json!({"i": {"projectId": p1, "source": "trello", "content": fixture("trello.csv")}})).await,
            "CONFLICT"
        );
        let d = e
            .run(&e.demo, PREVIEW, json!({"i": {"projectId": p1, "source": "trello", "content": fixture("trello.csv")}}))
            .await;
        assert!(d["previewImport"]["alreadyImportedAt"].is_string());
        assert_eq!(d["previewImport"]["report"]["skippedExisting"], json!(3));
        let d = e
            .run(&e.demo, START, json!({"i": {"projectId": p1, "source": "trello", "content": fixture("trello.csv"), "force": true}}))
            .await;
        let again = wait_job(&e, &s(&d["startImport"]["id"])).await;
        assert_eq!(again["report"]["tasksCreated"], json!(0));
        assert_eq!(again["report"]["skippedExisting"], json!(3));
        assert_eq!(imported(&e, &p1).await.0.len(), 3);
        // An edited export only adds the new row.
        let more = format!("{}5f1a04,Polish onboarding,,,,,,false,Backlog,false\n", fixture("trello.csv"));
        let d = e
            .run(&e.demo, START, json!({"i": {"projectId": p1, "source": "trello", "content": more}}))
            .await;
        let job = wait_job(&e, &s(&d["startImport"]["id"])).await;
        assert_eq!((job["report"]["tasksCreated"].clone(), job["report"]["skippedExisting"].clone()), (json!(1), json!(3)));

        // Jira: subtasks by parent id, comments, labels from repeated columns.
        let p2 = e.project("From Jira", false).await;
        let job = run_import(&e, &p2, "jira", "jira.csv").await;
        assert_eq!(job["status"], json!("succeeded"), "{job}");
        let (top, subs) = imported(&e, &p2).await;
        assert_eq!(top, vec!["Checkout flow", "Receipt emails"]);
        assert_eq!(subs, vec![("Card form validation".to_owned(), "Checkout flow".to_owned())]);
        assert_eq!(job["report"]["commentsCreated"], json!(2));
        assert_eq!(e.count("SELECT count(*) FROM tasks WHERE name = 'Card form validation' AND completed AND assignee_id = $1", &[&e.sam]).await, 1);
        assert_eq!(
            e.count("SELECT count(*) FROM task_feeds f JOIN tasks t ON t.id = f.task_id WHERE t.name = 'Checkout flow' AND NOT f.is_first AND f.teammate_id = $1", &[&e.demo]).await,
            2
        );
        assert_eq!(e.count("SELECT count(*) FROM task_tags tt JOIN tags g ON g.id = tt.tag_id JOIN tasks t ON t.id = tt.task_id WHERE t.name = 'Checkout flow' AND g.name IN ('payments', 'web')", &[]).await, 2);
        assert_eq!(
            e.count("SELECT count(*) FROM project_task_sections WHERE project_id = $1 AND name IN ('In Progress', 'To Do')", &[&p2]).await,
            2
        );

        // Asana: parent by name, completion from "Completed At", tags.
        let p3 = e.project("From Asana", false).await;
        let job = run_import(&e, &p3, "asana", "asana.csv").await;
        assert_eq!(job["status"], json!("succeeded"), "{job}");
        let (top, subs) = imported(&e, &p3).await;
        assert_eq!(top, vec!["Plan offsite", "Send invites"]);
        assert_eq!(subs, vec![("Book venue".to_owned(), "Plan offsite".to_owned())]);
        assert_eq!(e.count("SELECT count(*) FROM tasks WHERE name = 'Book venue' AND completed", &[]).await, 1);
        assert_eq!(e.count("SELECT count(*) FROM tasks WHERE name = 'Plan offsite' AND start_date IS NOT NULL AND assignee_id = $1", &[&e.alex]).await, 1);

        // Monday: groups → sections, "Done" status, subitems.
        let p4 = e.project("From Monday", false).await;
        let job = run_import(&e, &p4, "monday", "monday.csv").await;
        assert_eq!(job["status"], json!("succeeded"), "{job}");
        let (top, subs) = imported(&e, &p4).await;
        assert_eq!(top, vec!["Customer interviews", "Q1 roadmap"]);
        assert_eq!(subs, vec![("Interview script".to_owned(), "Customer interviews".to_owned())]);
        assert_eq!(e.count("SELECT count(*) FROM tasks WHERE name = 'Customer interviews' AND completed", &[]).await, 1);
        assert_eq!(e.count("SELECT count(*) FROM project_task_sections WHERE project_id = $1 AND name IN ('Planning', 'Research')", &[&p4]).await, 2);

        // Trello JSON: lists, checklists → subtasks, labels, comments.
        let p5 = e.project("From Trello JSON", false).await;
        let job = run_import(&e, &p5, "trello_json", "trello.json").await;
        assert_eq!(job["status"], json!("succeeded"), "{job}");
        let (top, subs) = imported(&e, &p5).await;
        assert_eq!(top, vec!["Hero section", "Navigation", "Old footer"]);
        assert_eq!(
            subs,
            vec![("Pick image".to_owned(), "Hero section".to_owned()), ("Write headline".to_owned(), "Hero section".to_owned())]
        );
        assert_eq!(job["report"]["commentsCreated"], json!(2));
        assert_eq!(job["report"]["unmatchedAssignees"], json!(["Pat Outside"]));
        let texts: Vec<Value> = sqlx::query_scalar(
            "SELECT f.description FROM task_feeds f JOIN tasks t ON t.id = f.task_id WHERE t.name = 'Hero section' AND NOT f.is_first ORDER BY f.created_at",
        )
        .fetch_all(&e.db)
        .await
        .unwrap();
        let texts: Vec<String> = texts.iter().map(planio_core::repo::planning::text::doc_text).collect();
        assert_eq!(texts, vec!["Looks great", "Pat Outside: Second thought: bigger font"]);
        assert_eq!(e.count("SELECT count(*) FROM tasks WHERE name = 'Write headline' AND completed", &[]).await, 1);
        assert_eq!(e.count("SELECT count(*) FROM tasks WHERE name = 'Old footer' AND completed", &[]).await, 1);

        // A custom mapping, a bad mapping, and permissions.
        let csv = "Title,Bucket,Who\nCustom one,Lane A,sam.taylor@planio.dev\n";
        let d = e
            .run(&e.demo, PREVIEW, json!({"i": {"projectId": p1, "source": "csv", "content": csv,
                "mapping": {"name": "Title", "section": "Bucket", "assignee": "Who"}}}))
            .await;
        assert_eq!(d["previewImport"]["report"]["assigned"], json!(1));
        assert_eq!(d["previewImport"]["sample"][0]["section"], json!("Lane A"));
        let d = e
            .run(&e.demo, PREVIEW, json!({"i": {"projectId": p1, "source": "csv", "content": csv, "mapping": {"section": "Bucket"}}}))
            .await;
        assert_eq!(d["previewImport"]["headers"], json!(["Title", "Bucket", "Who"]));
        assert!(!d["previewImport"]["report"]["warnings"].as_array().unwrap().is_empty());
        assert_eq!(
            e.err(&e.outsider, PREVIEW, json!({"i": {"projectId": p1, "source": "csv", "content": csv}})).await,
            "FORBIDDEN"
        );
        assert_eq!(
            e.err(&e.demo, START, json!({"i": {"projectId": p1, "source": "trello_json", "content": "{not json"}})).await,
            "BAD_USER_INPUT"
        );
    })
    .await;
}

// ---------------------------------------------------------------------------
// Docs

const CREATE_DOC: &str =
    "mutation($i: CreateDocInput!) { createDoc(input: $i) { id version projectId title } }";
const UPDATE_DOC: &str =
    "mutation($i: UpdateDocInput!) { updateDoc(input: $i) { id version title body } }";

fn para(text: &str) -> Value {
    json!({"type": "doc", "content": [{"type": "paragraph", "content": [{"type": "text", "text": text}]}]})
}

#[tokio::test]
async fn docs_permissions_versions_and_restore() {
    with_env(|e| async move {
        let open = e.project("Docs project", false).await;
        let secret = e.project("Secret docs", true).await;
        let d = e
            .run(&e.alex, CREATE_DOC, json!({"i": {"workspaceId": e.ws, "projectId": open, "title": "Brief", "body": para("v1"), "requestId": "r"}}))
            .await;
        let doc = s(&d["createDoc"]["id"]);
        assert_eq!(d["createDoc"]["version"], json!(1));
        let sub = e
            .run(&e.demo, CREATE_DOC, json!({"i": {"workspaceId": e.ws, "projectId": open, "parentId": doc, "title": "Appendix", "requestId": "r"}}))
            .await;
        let sub = s(&sub["createDoc"]["id"]);
        let list = e
            .run(&e.sam, "query($w: ID!, $p: ID) { docs(workspaceId: $w, projectId: $p) { id parentId } }", json!({"w": e.ws, "p": open}))
            .await;
        assert_eq!(list["docs"][0]["id"], json!(doc));
        assert_eq!(list["docs"][1]["parentId"], json!(doc));
        // A page can't move under its own child.
        assert_eq!(
            e.err(&e.demo, "mutation($i: MoveDocInput!) { moveDoc(input: $i) { id } }", json!({"i": {"id": doc, "parentId": sub, "requestId": "r"}})).await,
            "BAD_USER_INPUT"
        );

        // Guests read but don't write; outsiders see nothing.
        e.exec("UPDATE workspace_teammates SET role = 'Guest' WHERE teammate_id = $1 AND workspace_id = $2", &[&e.sam, &e.ws]).await;
        e.run(&e.sam, "query($id: ID!) { doc(id: $id) { title } }", json!({"id": doc})).await;
        assert_eq!(e.err(&e.sam, UPDATE_DOC, json!({"i": {"id": doc, "title": "x", "requestId": "r"}})).await, "FORBIDDEN");
        assert_eq!(e.err(&e.outsider, "query($id: ID!) { doc(id: $id) { title } }", json!({"id": doc})).await, "NOT_FOUND");

        // Private project docs are hidden from non-members (and the palette).
        let sd = e
            .run(&e.demo, CREATE_DOC, json!({"i": {"workspaceId": e.ws, "projectId": secret, "title": "Merger plan", "requestId": "r"}}))
            .await;
        let secret_doc = s(&sd["createDoc"]["id"]);
        assert_eq!(e.err(&e.alex, "query($id: ID!) { doc(id: $id) { title } }", json!({"id": secret_doc})).await, "NOT_FOUND");
        assert_eq!(
            e.err(&e.alex, "query($w: ID!, $p: ID) { docs(workspaceId: $w, projectId: $p) { id } }", json!({"w": e.ws, "p": secret})).await,
            "NOT_FOUND"
        );
        assert_eq!(e.err(&e.alex, UPDATE_DOC, json!({"i": {"id": secret_doc, "title": "x", "requestId": "r"}})).await, "NOT_FOUND");
        let found = e.run(&e.alex, SEARCH, json!({"w": e.ws, "q": "merger"})).await;
        assert!(titles(&found).is_empty());
        let found = e.run(&e.demo, SEARCH, json!({"w": e.ws, "q": "merger"})).await;
        assert_eq!(found["paletteSearch"][0]["href"], json!(format!("/projects/{secret}/docs?doc={secret_doc}")));
        let recent = e.run(&e.alex, "query($w: ID!) { recentDocs(workspaceId: $w) { id } }", json!({"w": e.ws})).await;
        assert!(!recent["recentDocs"].as_array().unwrap().iter().any(|d| d["id"] == json!(secret_doc)));

        // Workspace docs: members only.
        let wd = e
            .run(&e.alex, CREATE_DOC, json!({"i": {"workspaceId": e.ws, "title": "Handbook", "requestId": "r"}}))
            .await;
        assert_eq!(wd["createDoc"]["projectId"], Value::Null);
        assert_eq!(
            e.err(&e.outsider, "query($w: ID!) { docs(workspaceId: $w) { id } }", json!({"w": e.ws})).await,
            "NOT_FOUND"
        );

        // Edits by someone else keep the previous content as a version.
        let u = e.run(&e.demo, UPDATE_DOC, json!({"i": {"id": doc, "body": para("v2 by demo"), "baseVersion": 1, "requestId": "r"}})).await;
        assert_eq!(u["updateDoc"]["version"], json!(2));
        // A save based on an old version conflicts, unless forced.
        assert_eq!(
            e.err(&e.alex, UPDATE_DOC, json!({"i": {"id": doc, "body": para("stale"), "baseVersion": 1, "requestId": "r"}})).await,
            "CONFLICT"
        );
        let u = e
            .run(&e.alex, UPDATE_DOC, json!({"i": {"id": doc, "title": "Brief (final)", "body": para("v3 by alex"), "baseVersion": 1, "force": true, "requestId": "r"}}))
            .await;
        assert_eq!(u["updateDoc"]["version"], json!(3));
        let versions = e
            .run(&e.demo, "query($id: ID!) { docVersions(docId: $id) { id version title body } }", json!({"id": doc}))
            .await;
        let vs = versions["docVersions"].as_array().unwrap();
        assert_eq!(vs.len(), 2, "{vs:?}");
        assert_eq!(vs[0]["body"], para("v2 by demo"));
        assert_eq!(vs[1]["body"], para("v1"));

        // Restore v1: current content is kept, v1 comes back as version 4.
        let r = e
            .run(&e.demo, "mutation($i: RestoreDocVersionInput!) { restoreDocVersion(input: $i) { version title body } }",
                json!({"i": {"docId": doc, "versionId": vs[1]["id"], "requestId": "r"}}))
            .await;
        assert_eq!(r["restoreDocVersion"]["version"], json!(4));
        assert_eq!(r["restoreDocVersion"]["body"], para("v1"));
        assert_eq!(r["restoreDocVersion"]["title"], json!("Brief"));
        let versions = e
            .run(&e.demo, "query($id: ID!) { docVersions(docId: $id) { body } }", json!({"id": doc}))
            .await;
        assert_eq!(versions["docVersions"][0]["body"], para("v3 by alex"));
        assert_eq!(
            e.err(&e.sam, "mutation($i: RestoreDocVersionInput!) { restoreDocVersion(input: $i) { version } }",
                json!({"i": {"docId": doc, "versionId": vs[1]["id"], "requestId": "r"}})).await,
            "FORBIDDEN"
        );

        // Live: another tab hears saves (not its own); deleting removes sub-pages.
        let mut stream = e.schema.execute_stream(e.req(&e.alex, "subscription($id: ID!) { docChanged(docId: $id, requestId: \"alex-tab\") { version } }", json!({"id": doc})));
        let (ev, _) = tokio::join!(
            tokio::time::timeout(Duration::from_secs(10), futures::StreamExt::next(&mut stream)),
            async {
                tokio::time::sleep(Duration::from_millis(300)).await;
                e.run(&e.demo, UPDATE_DOC, json!({"i": {"id": doc, "body": para("live"), "requestId": "demo-tab"}})).await;
            }
        );
        let ev = ev.unwrap().unwrap();
        assert!(ev.errors.is_empty());
        assert_eq!(ev.data.into_json().unwrap()["docChanged"]["version"], json!(5));
        let del = e
            .run(&e.demo, "mutation($i: DeleteDocInput!) { deleteDoc(input: $i) { deletedIds } }", json!({"i": {"id": doc, "requestId": "r"}}))
            .await;
        assert_eq!(del["deleteDoc"]["deletedIds"].as_array().unwrap().len(), 2);
        assert_eq!(e.count("SELECT count(*) FROM docs WHERE id = $1 OR id = $2", &[&doc, &sub]).await, 0);
        let _ = &e.sam;
    })
    .await;
}
