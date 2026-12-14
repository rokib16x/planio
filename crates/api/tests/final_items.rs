//! Integration tests for My Tasks actions (calendar feed, CSV/JSON export,
//! email import), "Add to Portfolio" from the project menu, message images
//! (upload, download authorization, cleanup) and two privacy side channels
//! (`hasX` / `hasXWith` filters and goal / portfolio progress).
//!
//! They need a Postgres server: set `PLANIO_TEST_DATABASE_URL` (e.g.
//! `postgres://planio:planio@localhost:5433/`). Each test creates a
//! `planio_final_*` database, seeds the demo data and drops it afterwards.
//! Without the variable the tests are skipped.

use std::{future::Future, panic::AssertUnwindSafe, time::Duration};

use async_graphql::{Request, Response, Variables};
use futures::{FutureExt, StreamExt};
use planio_api::{PlanioSchema, Viewer, build_schema};
use planio_core::{
    Error,
    db::Db,
    events::EventBus,
    repo::{
        media::{self, Media, Purpose, access, branding},
        planning,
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
        "planio_final_{}",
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
            schema: build_schema(db.clone(), EventBus::new()),
            db: db.clone(),
            demo,
            alex,
            sam,
            ws,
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

fn req(viewer: &str, query: &str, vars: Value) -> Request {
    Request::new(query)
        .variables(Variables::from_json(vars))
        .data(Viewer {
            teammate_id: Some(viewer.to_owned()),
        })
}

/// A subscription as a WebSocket client runs it (the viewer is session data).
fn subscribe(
    schema: &PlanioSchema,
    viewer: &str,
    query: &str,
    vars: Value,
) -> futures::stream::BoxStream<'static, Response> {
    let mut data = async_graphql::Data::default();
    data.insert(Viewer {
        teammate_id: Some(viewer.to_owned()),
    });
    schema.execute_stream_with_session_data(
        Request::new(query).variables(Variables::from_json(vars)),
        std::sync::Arc::new(data),
    )
}

fn s(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_owned()
}

impl Env {
    async fn try_run(&self, viewer: &str, query: &str, vars: Value) -> Response {
        self.schema.execute(req(viewer, query, vars)).await
    }

    async fn run(&self, viewer: &str, query: &str, vars: Value) -> Value {
        let resp = self.try_run(viewer, query, vars).await;
        assert!(resp.errors.is_empty(), "{query}\n=> {:?}", resp.errors);
        resp.data.into_json().unwrap()
    }

    async fn err(&self, viewer: &str, query: &str, vars: Value) -> String {
        code(&self.try_run(viewer, query, vars).await)
    }

    /// A project created by demo (alex is a member, sam is not) with one
    /// section; returns (project, section).
    async fn project(&self, name: &str, private: bool) -> (String, String) {
        let p = self
            .run(
                &self.demo,
                "mutation($input: CreateProjectInput!) { createProject(input: $input) { id } }",
                json!({ "input": { "workspaceId": self.ws, "createdBy": self.demo, "name": name,
                                    "isPrivate": private, "requestId": "r" } }),
            )
            .await;
        let project = s(&p["createProject"]["id"]);
        self.run(
            &self.demo,
            "mutation($input: CreateProjectTeammateInput!) { createProjectTeammate(input: $input) { id } }",
            json!({ "input": { "projectId": project, "teammateId": self.alex, "role": "", "isOwner": false, "requestId": "r" } }),
        )
        .await;
        let section: String =
            sqlx::query_scalar("SELECT id FROM project_task_sections WHERE project_id = $1")
                .bind(&project)
                .fetch_one(&self.db)
                .await
                .unwrap();
        (project, section)
    }

    async fn task(&self, project: &str, section: &str, name: &str, due: Option<&str>) -> String {
        s(&self
            .run(
                &self.demo,
                "mutation($input: CreateTimelineTaskInput!) { createTimelineTask(input: $input) { id } }",
                json!({ "input": { "projectId": project, "projectTaskSectionId": section, "name": name,
                                   "dueDate": due, "workspaceId": self.ws, "requestId": "r" } }),
            )
            .await["createTimelineTask"]["id"])
    }

    async fn assign(&self, task: &str, to: &str) {
        self.run(
            &self.demo,
            "mutation($input: AssignTaskInput!) { assignTask(input: $input) { task { id } } }",
            json!({ "input": { "id": task, "assigneeId": to, "workspaceId": self.ws, "requestId": "r" } }),
        )
        .await;
    }

    async fn import_my_tasks(&self, viewer: &str, csv: &str) -> Value {
        self.run(
            viewer,
            "mutation($input: ImportMyTasksCsvInput!) { importMyTasksCsv(input: $input) { tasksCreated taskIds } }",
            json!({ "input": { "workspaceId": self.ws, "csv": csv, "requestId": "r" } }),
        )
        .await["importMyTasksCsv"]
            .clone()
    }

    async fn export_my_tasks(&self, viewer: &str, format: &str) -> Value {
        self.run(
            viewer,
            "query($w: ID!, $f: ProjectExportFormat!) { exportMyTasks(workspaceId: $w, format: $f) { filename mimeType content } }",
            json!({ "w": self.ws, "f": format }),
        )
        .await["exportMyTasks"]
            .clone()
    }
}

// ---------------------------------------------------------------------------
// My Tasks: email import, CSV / JSON export, calendar feed
// ---------------------------------------------------------------------------

#[tokio::test]
async fn my_tasks_email_import_creates_a_task_in_my_tasks() {
    with_env(|e| async move {
        // What the "Add tasks via Email" dialog sends.
        let csv = "Name,Description\r\nRe: Budget review,\"Hi,\nplease check the numbers.\"\r\n";
        let out = e.import_my_tasks(&e.alex, csv).await;
        assert_eq!(out["tasksCreated"], json!(1));
        let task = s(&out["taskIds"][0]);
        let (name, assignee, created_by, desc): (String, Option<String>, String, Value) =
            sqlx::query_as(
                "SELECT name, assignee_id, created_by, description FROM tasks WHERE id = $1",
            )
            .bind(&task)
            .fetch_one(&e.db)
            .await
            .unwrap();
        assert_eq!(name, "Re: Budget review");
        assert_eq!(assignee.as_deref(), Some(e.alex.as_str()));
        assert_eq!(created_by, e.alex);
        assert_eq!(
            planning::text::doc_text(&desc),
            "Hi,\nplease check the numbers."
        );
        // In alex's My Tasks of this workspace, in "Recently assigned".
        let assigned: bool = sqlx::query_scalar(
            r#"SELECT s.assigned FROM teammate_tasks tt
               JOIN teammate_task_sections s ON s.id = tt.teammate_task_section_id
               WHERE tt.task_id = $1 AND tt.teammate_id = $2 AND tt.workspace_id = $3"#,
        )
        .bind(&task)
        .bind(&e.alex)
        .bind(&e.ws)
        .fetch_one(&e.db)
        .await
        .unwrap();
        assert!(assigned);
        // It shows in the generated My Tasks read too.
        let d = e
            .run(
                &e.alex,
                "query($t: ID!, $me: ID!) { teammateTasks(where: { taskID: $t, teammateID: $me }) { totalCount } }",
                json!({ "t": task, "me": e.alex }),
            )
            .await;
        assert_eq!(d["teammateTasks"]["totalCount"], json!(1));
        // Validation and membership.
        let bad = json!({ "input": { "workspaceId": e.ws, "csv": "Description\r\nx\r\n", "requestId": "r" } });
        let q = "mutation($input: ImportMyTasksCsvInput!) { importMyTasksCsv(input: $input) { tasksCreated } }";
        assert_eq!(e.err(&e.alex, q, bad).await, "BAD_USER_INPUT");
        let other: String = sqlx::query_scalar("SELECT id FROM workspaces WHERE id <> $1 LIMIT 1")
            .bind(&e.ws)
            .fetch_one(&e.db)
            .await
            .unwrap();
        let alex_in_other: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM workspace_teammates WHERE workspace_id = $1 AND teammate_id = $2)",
        )
        .bind(&other)
        .bind(&e.alex)
        .fetch_one(&e.db)
        .await
        .unwrap();
        if !alex_in_other {
            let foreign = json!({ "input": { "workspaceId": other, "csv": csv, "requestId": "r" } });
            assert_ne!(code(&e.try_run(&e.alex, q, foreign).await), "");
        }
    })
    .await;
}

#[tokio::test]
async fn my_tasks_csv_export_has_the_project_columns_and_respects_privacy() {
    with_env(|e| async move {
        let (secret, section) = e.project("Secret launch", true).await;
        let (open, open_section) = e.project("Open launch", false).await;
        // A task of the private project assigned to sam (not a member): sam
        // sees the task (assignee) but not the project.
        let t = e
            .task(
                &secret,
                &section,
                "Hidden project task",
                Some("2026-12-01T00:00:00Z"),
            )
            .await;
        e.assign(&t, &e.sam).await;
        let t2 = e.task(&open, &open_section, "Visible task", None).await;
        e.assign(&t2, &e.sam).await;

        let f = e.export_my_tasks(&e.sam, "CSV").await;
        assert_eq!(f["filename"], json!("My Tasks.csv"));
        assert_eq!(f["mimeType"], json!("text/csv;charset=utf-8"));
        let rows = planning::text::parse_csv(f["content"].as_str().unwrap());
        let mut header: Vec<String> = planning::export::CSV_HEADER
            .iter()
            .map(|h| (*h).to_owned())
            .collect();
        header.push("Projects".into());
        assert_eq!(rows[0], header);
        assert!(rows.iter().skip(1).all(|r| r.len() == header.len()));
        let row = |id: &str| rows.iter().find(|r| r[0] == id).cloned().expect("row");
        let hidden = row(&t);
        assert_eq!(hidden[1], "Hidden project task");
        assert_eq!(hidden[2], "Recently assigned");
        assert_eq!(hidden[6], "2026-12-01");
        assert_eq!(hidden[14], "", "the private project's name must not leak");
        assert_eq!(row(&t2)[14], "Open launch");
        // Only sam's tasks: demo's own tasks are not in sam's export.
        let demo_tasks: Vec<String> = sqlx::query_scalar(
            "SELECT task_id FROM teammate_tasks WHERE teammate_id = $1 AND workspace_id = $2",
        )
        .bind(&e.demo)
        .bind(&e.ws)
        .fetch_all(&e.db)
        .await
        .unwrap();
        assert!(rows.iter().all(|r| !demo_tasks.contains(&r[0])));
        // A task demo can no longer see is left out of demo's export.
        let mine = e.import_my_tasks(&e.demo, "Name\r\nMine\r\n").await;
        let mine = s(&mine["taskIds"][0]);
        assert!(
            e.export_my_tasks(&e.demo, "CSV").await["content"]
                .as_str()
                .unwrap()
                .contains(&mine)
        );

        // JSON (the print view): sections with their tasks.
        let f = e.export_my_tasks(&e.sam, "JSON").await;
        let doc: Value = serde_json::from_str(f["content"].as_str().unwrap()).unwrap();
        assert_eq!(doc["format"], json!("planio.my_tasks.v1"));
        let tasks: Vec<&Value> = doc["sections"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|s| s["tasks"].as_array().unwrap().iter())
            .collect();
        let hidden = tasks.iter().find(|x| x["id"] == json!(t)).copied().unwrap();
        assert_eq!(hidden["dueDate"], json!("2026-12-01"));
        assert_eq!(hidden["projects"], json!([]));
        assert!(!f["content"].as_str().unwrap().contains("Secret launch"));
    })
    .await;
}

#[tokio::test]
async fn my_tasks_calendar_feed_reset_and_turn_off() {
    with_env(|e| async move {
        let q_feed = "query($w: ID!) { myTasksCalendarFeed(workspaceId: $w) { path workspaceId } }";
        let regen = "mutation($input: MyTasksCalendarFeedInput!) { regenerateMyTasksCalendarFeed(input: $input) { path } }";
        let revoke = "mutation($input: MyTasksCalendarFeedInput!) { revokeMyTasksCalendarFeed(input: $input) }";
        let input = json!({ "input": { "workspaceId": e.ws } });
        let d = e.run(&e.sam, q_feed, json!({ "w": e.ws })).await;
        assert_eq!(d["myTasksCalendarFeed"], Value::Null);

        // Sam's tasks with due dates: one imported, one in a private project
        // sam is not a member of (sam is its assignee, so sam sees it).
        e.import_my_tasks(
            &e.sam,
            "Name,Start Date,Due Date\r\nWrite report,2026-11-02,2026-11-06\r\nNo date,,\r\n",
        )
        .await;
        let (secret, section) = e.project("Secret launch", true).await;
        let t = e
            .task(&secret, &section, "Assigned secret", Some("2026-11-20T00:00:00Z"))
            .await;
        e.assign(&t, &e.sam).await;
        // A task assigned to someone else is not in sam's feed.
        let other = e
            .task(&secret, &section, "Alex only", Some("2026-11-21T00:00:00Z"))
            .await;
        e.assign(&other, &e.alex).await;

        let d = e.run(&e.sam, regen, input.clone()).await;
        let path = s(&d["regenerateMyTasksCalendarFeed"]["path"]);
        let token = path
            .strip_prefix("/ical/")
            .unwrap()
            .strip_suffix(".ics")
            .unwrap()
            .to_owned();
        let d = e.run(&e.sam, q_feed, json!({ "w": e.ws })).await;
        assert_eq!(d["myTasksCalendarFeed"]["path"], json!(path));
        assert_eq!(d["myTasksCalendarFeed"]["workspaceId"], json!(e.ws));

        let now = chrono::Utc::now();
        let cal = planning::ical::feed(&e.db, &token, "https://planio.test", now)
            .await
            .unwrap()
            .expect("feed");
        assert!(cal.starts_with("BEGIN:VCALENDAR\r\n"));
        assert!(cal.contains("PRODID:-//Planio//My Tasks calendar//EN"));
        let unfolded = cal.replace("\r\n ", "");
        assert_eq!(cal.matches("BEGIN:VEVENT").count(), 2);
        assert!(unfolded.contains("SUMMARY:Write report\r\n"));
        assert!(unfolded.contains("DTSTART;VALUE=DATE:20261102\r\n"));
        assert!(unfolded.contains("DTEND;VALUE=DATE:20261107\r\n"));
        assert!(unfolded.contains("SUMMARY:Assigned secret\r\n"));
        assert!(!unfolded.contains("Alex only"));
        assert!(!unfolded.contains("No date"));
        assert!(unfolded.contains(&format!("https://planio.test/my_tasks/list/task/{t}")));
        assert!(cal.split("\r\n").all(|l| l.len() <= 75));

        // Reset: the old URL stops working.
        let d = e.run(&e.sam, regen, input.clone()).await;
        let new_path = s(&d["regenerateMyTasksCalendarFeed"]["path"]);
        assert_ne!(new_path, path);
        assert!(planning::ical::feed(&e.db, &token, "", now).await.unwrap().is_none());
        let token2 = new_path
            .strip_prefix("/ical/")
            .unwrap()
            .strip_suffix(".ics")
            .unwrap()
            .to_owned();
        assert!(planning::ical::feed(&e.db, &token2, "", now).await.unwrap().is_some());
        // Leaving the workspace disables the feed (and coming back restores it).
        let other: String = sqlx::query_scalar("SELECT id FROM workspaces WHERE id <> $1 LIMIT 1")
            .bind(&e.ws)
            .fetch_one(&e.db)
            .await
            .unwrap();
        let move_membership = |from: String, to: String| {
            let db = e.db.clone();
            let sam = e.sam.clone();
            async move {
                sqlx::query("UPDATE workspace_teammates SET workspace_id = $3 WHERE teammate_id = $1 AND workspace_id = $2")
                    .bind(&sam)
                    .bind(&from)
                    .bind(&to)
                    .execute(&db)
                    .await
                    .unwrap();
            }
        };
        let sam_in_other: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM workspace_teammates WHERE workspace_id = $1 AND teammate_id = $2)",
        )
        .bind(&other)
        .bind(&e.sam)
        .fetch_one(&e.db)
        .await
        .unwrap();
        if !sam_in_other {
            move_membership(e.ws.clone(), other.clone()).await;
            assert!(planning::ical::feed(&e.db, &token2, "", now).await.unwrap().is_none());
            move_membership(other.clone(), e.ws.clone()).await;
            assert!(planning::ical::feed(&e.db, &token2, "", now).await.unwrap().is_some());
        }
        // Turn off.
        let d = e.run(&e.sam, revoke, input.clone()).await;
        assert_eq!(d["revokeMyTasksCalendarFeed"], json!(true));
        assert!(planning::ical::feed(&e.db, &token2, "", now).await.unwrap().is_none());
        let d = e.run(&e.sam, revoke, input.clone()).await;
        assert_eq!(d["revokeMyTasksCalendarFeed"], json!(false));

        // Not a member of the workspace: refused.
        let stranger = planio_core::id::new_id("0AC");
        sqlx::query("INSERT INTO teammates (id, name, email, image) VALUES ($1, 'Stranger', 'stranger@planio.test', '')")
            .bind(&stranger)
            .execute(&e.db)
            .await
            .unwrap();
        assert_eq!(e.err(&stranger, regen, input.clone()).await, "FORBIDDEN");
        let q = "query($w: ID!, $f: ProjectExportFormat!) { exportMyTasks(workspaceId: $w, format: $f) { content } }";
        assert_eq!(
            e.err(&stranger, q, json!({ "w": e.ws, "f": "CSV" })).await,
            "FORBIDDEN"
        );
    })
    .await;
}

// ---------------------------------------------------------------------------
// Add to Portfolio (the project menu)
// ---------------------------------------------------------------------------

const PORTFOLIOS: &str =
    "query($w: ID!) { portfolios(workspaceId: $w) { id name createdBy projects { projectId } } }";
const CREATE_PORTFOLIO: &str = "mutation($input: CreatePortfolioInput!) { createPortfolio(input: $input) { id projects { projectId } } }";
const ADD: &str = "mutation($input: PortfolioProjectInput!) { addPortfolioProject(input: $input) { id projects { projectId } } }";
const REMOVE: &str = "mutation($input: PortfolioProjectInput!) { removePortfolioProject(input: $input) { id projects { projectId } } }";

#[tokio::test]
async fn add_to_portfolio_from_the_project_menu() {
    with_env(|e| async move {
        let (project, _) = e.project("Website", false).await;
        let (secret, _) = e.project("Secret", true).await;
        // "New portfolio…": created with the project in it.
        let d = e
            .run(
                &e.alex,
                CREATE_PORTFOLIO,
                json!({ "input": { "workspaceId": e.ws, "name": "Marketing", "projectIds": [project], "requestId": "r" } }),
            )
            .await;
        let marketing = s(&d["createPortfolio"]["id"]);
        assert_eq!(d["createPortfolio"]["projects"], json!([{ "projectId": project }]));
        let d = e
            .run(
                &e.alex,
                CREATE_PORTFOLIO,
                json!({ "input": { "workspaceId": e.ws, "name": "Q4", "requestId": "r" } }),
            )
            .await;
        let q4 = s(&d["createPortfolio"]["id"]);
        // The picker: which portfolios contain the project.
        let contains = |list: &Value, pf: &str| {
            list["portfolios"]
                .as_array()
                .unwrap()
                .iter()
                .find(|p| p["id"] == json!(pf))
                .map(|p| {
                    p["projects"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|x| x["projectId"] == json!(project))
                })
                .unwrap_or(false)
        };
        let list = e.run(&e.alex, PORTFOLIOS, json!({ "w": e.ws })).await;
        assert!(contains(&list, &marketing));
        assert!(!contains(&list, &q4));
        // Add, then remove.
        let input = |pf: &str, p: &str| json!({ "input": { "portfolioId": pf, "projectId": p, "requestId": "r" } });
        let d = e.run(&e.alex, ADD, input(&q4, &project)).await;
        assert_eq!(d["addPortfolioProject"]["projects"], json!([{ "projectId": project }]));
        let list = e.run(&e.alex, PORTFOLIOS, json!({ "w": e.ws })).await;
        assert!(contains(&list, &q4));
        // Adding twice is a no-op.
        let d = e.run(&e.alex, ADD, input(&q4, &project)).await;
        assert_eq!(d["addPortfolioProject"]["projects"].as_array().unwrap().len(), 1);
        let d = e.run(&e.alex, REMOVE, input(&marketing, &project)).await;
        assert_eq!(d["removePortfolioProject"]["projects"], json!([]));
        let list = e.run(&e.alex, PORTFOLIOS, json!({ "w": e.ws })).await;
        assert!(!contains(&list, &marketing));
        assert!(contains(&list, &q4));

        // Roles: sam (a member, not the portfolio's owner or creator) may not
        // change alex's portfolio; the workspace owner (admin) may.
        assert_eq!(e.err(&e.sam, ADD, input(&marketing, &project)).await, "FORBIDDEN");
        assert_eq!(e.err(&e.sam, REMOVE, input(&q4, &project)).await, "FORBIDDEN");
        e.run(&e.demo, ADD, input(&marketing, &project)).await;
        // Guests can't create portfolios.
        sqlx::query("UPDATE workspace_teammates SET role = 'GUEST' WHERE teammate_id = $1 AND workspace_id = $2")
            .bind(&e.sam)
            .bind(&e.ws)
            .execute(&e.db)
            .await
            .unwrap();
        assert_eq!(
            e.err(
                &e.sam,
                CREATE_PORTFOLIO,
                json!({ "input": { "workspaceId": e.ws, "name": "Mine", "projectIds": [project], "requestId": "r" } }),
            )
            .await,
            "FORBIDDEN"
        );
        sqlx::query("UPDATE workspace_teammates SET role = 'MEMBER' WHERE teammate_id = $1 AND workspace_id = $2")
            .bind(&e.sam)
            .bind(&e.ws)
            .execute(&e.db)
            .await
            .unwrap();
        // Privacy: sam can't add a private project they don't see, and a
        // private project in a portfolio is not listed for sam.
        let d = e
            .run(
                &e.sam,
                CREATE_PORTFOLIO,
                json!({ "input": { "workspaceId": e.ws, "name": "Sam's", "requestId": "r" } }),
            )
            .await;
        let sams = s(&d["createPortfolio"]["id"]);
        assert_eq!(e.err(&e.sam, ADD, input(&sams, &secret)).await, "NOT_FOUND");
        e.run(&e.alex, ADD, input(&q4, &secret)).await;
        let list = e.run(&e.sam, PORTFOLIOS, json!({ "w": e.ws })).await;
        let q4_for_sam = list["portfolios"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["id"] == json!(q4))
            .unwrap()
            .clone();
        assert_eq!(q4_for_sam["projects"], json!([{ "projectId": project }]));
    })
    .await;
}

// ---------------------------------------------------------------------------
// Message images
// ---------------------------------------------------------------------------

/// A valid RGB PNG (`w`×`h`, stored deflate blocks).
fn png(w: u32, h: u32) -> Vec<u8> {
    fn crc32(data: &[u8]) -> u32 {
        let mut c = 0xffff_ffffu32;
        for &b in data {
            c ^= u32::from(b);
            for _ in 0..8 {
                c = if c & 1 != 0 {
                    0xedb8_8320 ^ (c >> 1)
                } else {
                    c >> 1
                };
            }
        }
        !c
    }
    fn chunk(out: &mut Vec<u8>, kind: &[u8], data: &[u8]) {
        out.extend((data.len() as u32).to_be_bytes());
        let mut body = kind.to_vec();
        body.extend(data);
        out.extend(&body);
        out.extend(crc32(&body).to_be_bytes());
    }
    let mut raw = Vec::new();
    for y in 0..h {
        raw.push(0);
        for x in 0..w {
            raw.extend([(x * 40) as u8, (y * 40) as u8, 128]);
        }
    }
    let (mut a, mut b) = (1u32, 0u32);
    for &x in &raw {
        a = (a + u32::from(x)) % 65521;
        b = (b + a) % 65521;
    }
    let mut z = vec![0x78, 0x01];
    let blocks: Vec<&[u8]> = raw.chunks(65535).collect();
    for (i, blk) in blocks.iter().enumerate() {
        z.push(u8::from(i + 1 == blocks.len()));
        let len = blk.len() as u16;
        z.extend(len.to_le_bytes());
        z.extend((!len).to_le_bytes());
        z.extend(*blk);
    }
    z.extend(((b << 16) | a).to_be_bytes());
    let mut out = vec![0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n'];
    let mut ihdr = Vec::new();
    ihdr.extend(w.to_be_bytes());
    ihdr.extend(h.to_be_bytes());
    ihdr.extend([8, 2, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(&mut out, b"IDAT", &z);
    chunk(&mut out, b"IEND", &[]);
    out
}

async fn upload_message_image(
    e: &Env,
    m: &Media,
    viewer: &str,
    ws: &str,
) -> Result<branding::UploadedImage, Error> {
    let bytes = png(8, 6);
    branding::upload_image(
        &e.db,
        m,
        viewer,
        branding::UploadImage {
            purpose: Purpose::MessageImage,
            workspace_id: Some(ws),
            project_id: None,
            original_name: "paste.png",
            bytes: &bytes,
            crop: None,
        },
    )
    .await
}

#[tokio::test]
async fn message_images_upload_download_and_cleanup() {
    with_env(|e| async move {
        let dir = std::env::temp_dir().join(planio_core::id::new_id("planio_final_uploads_"));
        let m = Media::local(&dir).unwrap();
        // A member (guests too) uploads into the workspace.
        let img = upload_message_image(&e, &m, &e.sam, &e.ws).await.expect("upload");
        assert!(img.src.starts_with("/uploads/"));
        assert_eq!((img.width, img.height), (8, 6));
        assert_eq!(img.workspace_id.as_deref(), Some(e.ws.as_str()));
        let row = media::objects::find(&e.db, &img.key).await.unwrap().unwrap();
        assert_eq!(row.purpose, "message_image");
        assert_eq!(row.uploaded_by.as_deref(), Some(e.sam.as_str()));

        // Downloads: members of the workspace only.
        access::authorize(&e.db, &m, Some(&e.alex), &img.key)
            .await
            .expect("member may download");
        let stranger = planio_core::id::new_id("0AC");
        sqlx::query("INSERT INTO teammates (id, name, email, image) VALUES ($1, 'Stranger', 'stranger@planio.test', '')")
            .bind(&stranger)
            .execute(&e.db)
            .await
            .unwrap();
        assert!(matches!(
            access::authorize(&e.db, &m, Some(&stranger), &img.key).await,
            Err(Error::Forbidden | Error::NotFound(_))
        ));
        assert!(matches!(
            access::authorize(&e.db, &m, None, &img.key).await,
            Err(Error::Unauthorized)
        ));
        // Uploading into a workspace you're not in is refused.
        assert!(matches!(
            upload_message_image(&e, &m, &stranger, &e.ws).await,
            Err(Error::Forbidden)
        ));
        // Guests may upload (they reply to threads).
        sqlx::query("UPDATE workspace_teammates SET role = 'GUEST' WHERE teammate_id = $1 AND workspace_id = $2")
            .bind(&e.sam)
            .bind(&e.ws)
            .execute(&e.db)
            .await
            .unwrap();
        let guest_img = upload_message_image(&e, &m, &e.sam, &e.ws).await.expect("guest upload");

        // Post a thread with the image inline (through the API).
        let body = json!({ "type": "doc", "content": [
            { "type": "paragraph", "content": [{ "type": "text", "text": "Look:" }] },
            { "type": "paragraph", "content": [{ "type": "image", "attrs": { "src": img.src, "alt": "paste.png" } }] }
        ] });
        let d = e
            .run(
                &e.alex,
                "mutation($input: CreateWorkspaceMessageInput!) { createWorkspaceMessage(input: $input) { id body } }",
                json!({ "input": { "workspaceId": e.ws, "title": "Mockups", "body": body, "requestId": "r" } }),
            )
            .await;
        assert_eq!(
            d["createWorkspaceMessage"]["body"]["content"][1]["content"][0]["attrs"]["src"],
            json!(img.src)
        );
        // The sweep keeps used images and removes unused ones.
        let n = media::messages::sweep_unused(&e.db, &m, Duration::ZERO).await.unwrap();
        assert_eq!(n, 1);
        assert!(media::objects::find(&e.db, &img.key).await.unwrap().is_some());
        assert!(media::objects::find(&e.db, &guest_img.key).await.unwrap().is_none());
        assert!(!m.storage.exists(&guest_img.key).await.unwrap());
        assert!(m.storage.exists(&img.key).await.unwrap());
        // Within the grace period nothing is swept.
        let fresh = upload_message_image(&e, &m, &e.alex, &e.ws).await.unwrap();
        let n = media::messages::sweep_unused(&e.db, &m, Duration::from_secs(3600))
            .await
            .unwrap();
        assert_eq!(n, 0);

        // Account deletion: unused images of the teammate go, used ones stay.
        let mut conn = e.db.acquire().await.unwrap();
        let keys = media::messages::take_unused_of(&mut conn, &e.alex).await.unwrap();
        drop(conn);
        assert!(keys.contains(&fresh.key));
        assert!(!keys.contains(&img.key));
        assert!(media::objects::find(&e.db, &fresh.key).await.unwrap().is_none());
        assert!(media::objects::find(&e.db, &img.key).await.unwrap().is_some());
        let _ = std::fs::remove_dir_all(&dir);
    })
    .await;
}

// ---------------------------------------------------------------------------
// Privacy side channels
// ---------------------------------------------------------------------------

#[tokio::test]
async fn has_filters_do_not_reveal_hidden_rows() {
    with_env(|e| async move {
        let (secret, section) = e.project("Secret launch", true).await;
        let t = e.task(&secret, &section, "Classified task", None).await;
        // A task sam can see (assignee) that is placed in the private project.
        e.assign(&t, &e.sam).await;
        let (open, open_section) = e.project("Open launch", false).await;
        let t2 = e.task(&open, &open_section, "Plain task", None).await;

        // hasXWith: does the workspace have a project named "Secret launch"?
        let q = r#"query($ws: ID!) {
            byName: workspaces(where: { id: $ws, hasProjectsWith: [{ name: "Secret launch" }] }) { totalCount }
            byTask: workspaces(where: { id: $ws, hasProjectsWith: [{ hasProjectTasksWith: [{ hasTaskWith: [{ name: "Classified task" }] }] }] }) { totalCount }
            open: workspaces(where: { id: $ws, hasProjectsWith: [{ name: "Open launch" }] }) { totalCount }
        }"#;
        let d = e.run(&e.sam, q, json!({ "ws": e.ws })).await;
        assert_eq!(d["byName"]["totalCount"], json!(0), "hasProjectsWith leaks a private project");
        assert_eq!(d["byTask"]["totalCount"], json!(0), "nested hasXWith leaks a hidden task");
        assert_eq!(d["open"]["totalCount"], json!(1));
        let d = e.run(&e.alex, q, json!({ "ws": e.ws })).await;
        assert_eq!(d["byName"]["totalCount"], json!(1));
        assert_eq!(d["byTask"]["totalCount"], json!(1));

        // hasX / hasXWith on a task sam may see: its placement in the private
        // project stays hidden.
        let q = r#"query($t: ID!, $p: ID!) {
            has: tasks(where: { id: $t, hasProjectTasks: true }) { totalCount }
            hasNot: tasks(where: { id: $t, hasProjectTasks: false }) { totalCount }
            with: tasks(where: { id: $t, hasProjectTasksWith: [{ projectID: $p }] }) { totalCount }
        }"#;
        let d = e.run(&e.sam, q, json!({ "t": t, "p": secret })).await;
        assert_eq!(d["has"]["totalCount"], json!(0), "hasProjectTasks leaks the placement");
        assert_eq!(d["hasNot"]["totalCount"], json!(1));
        assert_eq!(d["with"]["totalCount"], json!(0), "hasProjectTasksWith leaks the project");
        let d = e.run(&e.alex, q, json!({ "t": t, "p": secret })).await;
        assert_eq!(d["has"]["totalCount"], json!(1));
        assert_eq!(d["with"]["totalCount"], json!(1));
        // Visible rows still match.
        let d = e.run(&e.sam, q, json!({ "t": t2, "p": open })).await;
        assert_eq!(d["has"]["totalCount"], json!(1));
        assert_eq!(d["with"]["totalCount"], json!(1));

        // Through a teammate: reassigned to alex, sam can no longer see the
        // task, and can't find out that alex has it either.
        e.assign(&t, &e.alex).await;
        let q = r#"query($who: ID!) {
            assigned: teammates(where: { id: $who, hasTasksWith: [{ name: "Classified task" }] }) { totalCount }
            inMyTasks: teammates(where: { id: $who, hasTeammateTasksWith: [{ hasTaskWith: [{ name: "Classified task" }] }] }) { totalCount }
        }"#;
        let d = e.run(&e.sam, q, json!({ "who": e.alex })).await;
        assert_eq!(d["assigned"]["totalCount"], json!(0));
        assert_eq!(d["inMyTasks"]["totalCount"], json!(0));
        let d = e.run(&e.alex, q, json!({ "who": e.alex })).await;
        assert_eq!(d["assigned"]["totalCount"], json!(1));
        assert_eq!(d["inMyTasks"]["totalCount"], json!(1));
    })
    .await;
}

const CREATE_GOAL: &str =
    "mutation($input: CreateGoalInput!) { createGoal(input: $input) { id progress } }";
const LINK_GOAL: &str = "mutation($input: GoalLinkInput!) { linkGoal(input: $input) { id progress tasks { taskId } projects { projectId } } }";
const GOAL: &str =
    "query($id: ID!) { goal(id: $id) { id progress tasks { taskId } projects { projectId } } }";

#[tokio::test]
async fn goal_progress_counts_only_what_the_viewer_can_see() {
    with_env(|e| async move {
        let (secret, section) = e.project("Secret launch", true).await;
        let a = e.task(&secret, &section, "A", None).await;
        let b = e.task(&secret, &section, "B", None).await;
        sqlx::query("UPDATE tasks SET completed = true, completed_at = now() WHERE id = $1")
            .bind(&a)
            .execute(&e.db)
            .await
            .unwrap();
        let (open, open_section) = e.project("Open launch", false).await;
        let c = e.task(&open, &open_section, "C", None).await;

        let mk = |name: &str, source: &str| {
            json!({ "input": { "workspaceId": e.ws, "name": name, "progressSource": source, "requestId": "r" } })
        };
        let by_projects = s(&e.run(&e.alex, CREATE_GOAL, mk("By projects", "PROJECTS")).await["createGoal"]["id"]);
        let by_tasks = s(&e.run(&e.alex, CREATE_GOAL, mk("By tasks", "TASKS")).await["createGoal"]["id"]);
        let link = |goal: &str, key: &str, id: &str| {
            json!({ "input": { "goalId": goal, key: id, "requestId": "r" } })
        };
        e.run(&e.alex, LINK_GOAL, link(&by_projects, "projectId", &secret)).await;
        e.run(&e.alex, LINK_GOAL, link(&by_projects, "projectId", &open)).await;
        e.run(&e.alex, LINK_GOAL, link(&by_tasks, "taskId", &a)).await;
        e.run(&e.alex, LINK_GOAL, link(&by_tasks, "taskId", &b)).await;
        e.run(&e.alex, LINK_GOAL, link(&by_tasks, "taskId", &c)).await;

        // A member of the private project: secret 50 %, open 0 % → 25 %;
        // tasks 1 of 3 done → 33.3 %.
        let g = e.run(&e.alex, GOAL, json!({ "id": by_projects })).await;
        assert_eq!(g["goal"]["progress"], json!(25.0));
        assert_eq!(g["goal"]["projects"].as_array().unwrap().len(), 2);
        let g = e.run(&e.alex, GOAL, json!({ "id": by_tasks })).await;
        assert_eq!(g["goal"]["progress"], json!(33.3));

        // Sam can't see the private project: it is left out of the lists and
        // the averages (open 0 % → 0 %; C not done → 0 %).
        let g = e.run(&e.sam, GOAL, json!({ "id": by_projects })).await;
        assert_eq!(g["goal"]["projects"], json!([{ "projectId": open }]));
        assert_eq!(g["goal"]["progress"], json!(0.0));
        let g = e.run(&e.sam, GOAL, json!({ "id": by_tasks })).await;
        assert_eq!(g["goal"]["tasks"], json!([{ "taskId": c }]));
        assert_eq!(g["goal"]["progress"], json!(0.0));
        // Completing the hidden task B changes nothing for sam; completing C does.
        sqlx::query("UPDATE tasks SET completed = true, completed_at = now() WHERE id = $1")
            .bind(&b)
            .execute(&e.db)
            .await
            .unwrap();
        let g = e.run(&e.sam, GOAL, json!({ "id": by_tasks })).await;
        assert_eq!(g["goal"]["progress"], json!(0.0));
        let list = e
            .run(&e.sam, "query($w: ID!) { goals(workspaceId: $w) { id progress } }", json!({ "w": e.ws }))
            .await;
        for gl in list["goals"].as_array().unwrap() {
            if gl["id"] == json!(by_tasks) || gl["id"] == json!(by_projects) {
                assert_eq!(gl["progress"], json!(0.0));
            }
        }

        // Live updates are recomputed for each subscriber: alex's change
        // doesn't send sam alex's view of the goal.
        let sub = "subscription($w: ID!) { goalChanged(workspaceId: $w, requestId: \"sam\") { id goal { progress tasks { taskId } projects { projectId } } } }";
        let mut stream = subscribe(&e.schema, &e.sam, sub, json!({ "w": e.ws }));
        let mut alex_stream = subscribe(&e.schema, &e.alex, sub, json!({ "w": e.ws }));
        let (ev, alex_ev, _) = tokio::join!(
            tokio::time::timeout(Duration::from_secs(10), stream.next()),
            tokio::time::timeout(Duration::from_secs(10), alex_stream.next()),
            async {
                tokio::time::sleep(Duration::from_millis(300)).await;
                e.run(&e.alex, LINK_GOAL, link(&by_projects, "projectId", &secret)).await;
            }
        );
        let ev = ev.expect("event").expect("stream");
        assert!(ev.errors.is_empty(), "{:?}", ev.errors);
        let ev = ev.data.into_json().unwrap();
        assert_eq!(ev["goalChanged"]["id"], json!(by_projects));
        assert_eq!(ev["goalChanged"]["goal"]["projects"], json!([{ "projectId": open }]));
        assert_eq!(ev["goalChanged"]["goal"]["progress"], json!(0.0));
        let ev = alex_ev.expect("event").expect("stream").data.into_json().unwrap();
        assert_eq!(ev["goalChanged"]["goal"]["projects"].as_array().unwrap().len(), 2);
        // Secret: both tasks done now (100 %), open 0 %.
        assert_eq!(ev["goalChanged"]["goal"]["progress"], json!(50.0));

        // Portfolios likewise.
        let pf = e
            .run(
                &e.alex,
                CREATE_PORTFOLIO,
                json!({ "input": { "workspaceId": e.ws, "name": "Mixed", "projectIds": [secret, open], "requestId": "r" } }),
            )
            .await;
        let pf = s(&pf["createPortfolio"]["id"]);
        let psub = "subscription($w: ID!) { portfolioChanged(workspaceId: $w, requestId: \"sam\") { id portfolio { progress projects { projectId } } } }";
        let mut pstream = subscribe(&e.schema, &e.sam, psub, json!({ "w": e.ws }));
        let (ev, _) = tokio::join!(
            tokio::time::timeout(Duration::from_secs(10), pstream.next()),
            async {
                tokio::time::sleep(Duration::from_millis(300)).await;
                e.run(
                    &e.alex,
                    "mutation($input: UpdatePortfolioInput!) { updatePortfolio(input: $input) { id } }",
                    json!({ "input": { "id": pf, "name": "Mixed 2", "requestId": "r" } }),
                )
                .await;
            }
        );
        let ev = ev.expect("event").expect("stream").data.into_json().unwrap();
        assert_eq!(ev["portfolioChanged"]["portfolio"]["projects"], json!([{ "projectId": open }]));
        assert_eq!(ev["portfolioChanged"]["portfolio"]["progress"], json!(0.0));
    })
    .await;
}
