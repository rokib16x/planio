//! Integration tests for the planning domain: privacy (every read path),
//! archive, trash and undo, duplication, exports, the iCalendar feed,
//! timeline dates and dependencies, task actions, dashboard, status updates
//! and key resources, the CSV import and the live `projectChanged` signal.
//!
//! They need a Postgres server: set `PLANIO_TEST_DATABASE_URL` (e.g.
//! `postgres://planio:planio@localhost:5433/`). Each test creates a
//! `planio_plan_*` database, seeds the demo data and drops it afterwards.
//! Without the variable the tests are skipped.

use std::{future::Future, panic::AssertUnwindSafe, time::Duration};

use async_graphql::{Request, Response, Variables};
use futures::{FutureExt, StreamExt};
use planio_api::{PlanioSchema, Viewer, build_schema};
use planio_core::{db::Db, events::EventBus, repo::planning, seed};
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
    let name = format!("planio_plan_{}", planio_core::id::new_id("").to_lowercase());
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

/// A subscription as a WebSocket client runs it: the viewer is connection
/// (session) data, which is what the visibility filter reads.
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

fn req(viewer: &str, query: &str, vars: Value) -> Request {
    Request::new(query)
        .variables(Variables::from_json(vars))
        .data(Viewer {
            teammate_id: Some(viewer.to_owned()),
        })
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

    /// A new project created by `viewer` (optionally private), with `alex` as
    /// a member, a second section and two tasks with dates.
    async fn project(&self, private: bool) -> Fixture {
        let p = self
            .run(
                &self.demo,
                "mutation($input: CreateProjectInput!) { createProject(input: $input) { id isPrivate } }",
                json!({ "input": { "workspaceId": self.ws, "createdBy": self.demo, "name": "Launch",
                                    "isPrivate": private, "requestId": "r" } }),
            )
            .await;
        let project = p["createProject"]["id"].as_str().unwrap().to_owned();
        assert_eq!(p["createProject"]["isPrivate"], json!(private));
        self.run(
            &self.demo,
            "mutation($input: CreateProjectTeammateInput!) { createProjectTeammate(input: $input) { id } }",
            json!({ "input": { "projectId": project, "teammateId": self.alex, "role": "", "isOwner": false, "requestId": "r" } }),
        )
        .await;
        let s1: String =
            sqlx::query_scalar("SELECT id FROM project_task_sections WHERE project_id = $1")
                .bind(&project)
                .fetch_one(&self.db)
                .await
                .unwrap();
        let s2 = planio_core::id::new_id("0AY");
        sqlx::query(
            "INSERT INTO project_task_sections (id, name, project_id) VALUES ($1, 'Later', $2)",
        )
        .bind(&s2)
        .bind(&project)
        .execute(&self.db)
        .await
        .unwrap();
        let t1 = self
            .timeline_task(
                &project,
                &s1,
                "Design",
                Some("2026-11-02T00:00:00Z"),
                Some("2026-11-06T00:00:00Z"),
            )
            .await;
        let t2 = self
            .timeline_task(&project, &s2, "Build", None, Some("2026-11-20T00:00:00Z"))
            .await;
        Fixture {
            project,
            s1,
            s2,
            t1,
            t2,
        }
    }

    async fn timeline_task(
        &self,
        project: &str,
        section: &str,
        name: &str,
        start: Option<&str>,
        due: Option<&str>,
    ) -> String {
        self.run(
            &self.demo,
            "mutation($input: CreateTimelineTaskInput!) { createTimelineTask(input: $input) { id name startDate dueDate projectTaskSectionId } }",
            json!({ "input": { "projectId": project, "projectTaskSectionId": section, "name": name,
                               "startDate": start, "dueDate": due, "workspaceId": self.ws, "requestId": "r" } }),
        )
        .await["createTimelineTask"]["id"]
            .as_str()
            .unwrap()
            .to_owned()
    }
}

struct Fixture {
    project: String,
    s1: String,
    s2: String,
    t1: String,
    t2: String,
}

fn ids(v: &Value, path: &[&str]) -> Vec<String> {
    let mut cur = v;
    for p in path {
        cur = &cur[p];
    }
    match cur {
        Value::Array(a) => a
            .iter()
            .map(|x| {
                x.get("node")
                    .unwrap_or(x)
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned()
            })
            .collect(),
        _ => vec![],
    }
}

#[tokio::test]
async fn private_projects_are_hidden_from_non_members_everywhere() {
    with_env(|e| async move {
        let f = e.project(true).await;
        let (sam, alex) = (e.sam.as_str(), e.alex.as_str());

        // Direct `x(where:)`, `xs`, `node(s)` and id lookups.
        let q = r#"query($p: ID!, $t: ID!, $ws: ID!) {
            project(where: { id: $p }) { id }
            projects(where: { workspaceID: $ws }) { totalCount edges { node { id } } }
            projectTasks(where: { projectID: $p }) { totalCount }
            projectTaskSections(where: { projectID: $p }) { totalCount }
            projectTeammates(where: { projectID: $p }) { totalCount }
            tasks(where: { id: $t }) { totalCount }
            pnode: node(id: $p) { id }
            tnode: node(id: $t) { id }
            nodes(ids: [$p, $t]) { id }
        }"#;
        let vars = json!({ "p": f.project, "t": f.t1, "ws": e.ws });
        let d = e.run(sam, q, vars.clone()).await;
        assert_eq!(d["project"], Value::Null);
        assert!(!ids(&d, &["projects", "edges"]).contains(&f.project));
        for k in ["projectTasks", "projectTaskSections", "projectTeammates", "tasks"] {
            assert_eq!(d[k]["totalCount"], json!(0), "{k}");
        }
        assert_eq!(d["pnode"], Value::Null);
        assert_eq!(d["tnode"], Value::Null);
        assert_eq!(d["nodes"], json!([null, null]));

        // Members see everything.
        let d = e.run(alex, q, vars.clone()).await;
        assert_eq!(d["project"]["id"], json!(f.project));
        assert_eq!(d["projectTasks"]["totalCount"], json!(2));
        assert_eq!(d["tnode"]["id"], json!(f.t1));

        // Edges: the workspace's projects, a teammate's tasks.
        let q = r#"query($ws: ID!) { workspace(where: { id: $ws }) { projects { id } } }"#;
        let d = e.run(sam, q, json!({ "ws": e.ws })).await;
        assert!(!ids(&d, &["workspace", "projects"]).contains(&f.project));
        let d = e.run(alex, q, json!({ "ws": e.ws })).await;
        assert!(ids(&d, &["workspace", "projects"]).contains(&f.project));

        // Search / mentions.
        let q = r#"query($ws: ID!, $q: String!) { mentions(where: { workspaceId: $ws, query: $q }) { id title } }"#;
        for term in ["Launch", "Design"] {
            let d = e.run(sam, q, json!({ "ws": e.ws, "q": term })).await;
            assert!(
                !d["mentions"].as_array().unwrap().iter().any(|m| m["title"] == json!(term)),
                "sam found {term}"
            );
            let d = e.run(alex, q, json!({ "ws": e.ws, "q": term })).await;
            assert!(d["mentions"].as_array().unwrap().iter().any(|m| m["title"] == json!(term)));
        }

        // Planning reads.
        for q in [
            "query($p: ID!) { projectTimeline(projectId: $p) { projectId } }",
            "query($p: ID!) { projectDashboard(projectId: $p) { total } }",
            "query($p: ID!) { exportProject(projectId: $p, format: CSV) { content } }",
            "query($p: ID!) { projectStatusUpdates(projectId: $p) { id } }",
            "query($p: ID!) { projectKeyResources(projectId: $p) { brief } }",
        ] {
            assert_eq!(e.err(sam, q, json!({ "p": f.project })).await, "NOT_FOUND", "{q}");
            e.run(alex, q, json!({ "p": f.project })).await;
        }
        assert_eq!(
            e.err(sam, "query($t: ID!) { taskPrint(taskId: $t) { name } }", json!({ "t": f.t1 })).await,
            "NOT_FOUND"
        );

        // Writes.
        assert_eq!(
            e.err(
                sam,
                "mutation($input: UpdateTaskInput!) { updateTask(input: $input) { id } }",
                json!({ "input": { "id": f.t1, "name": "x", "workspaceId": e.ws, "requestId": "r" } }),
            )
            .await,
            "NOT_FOUND"
        );
        assert_eq!(
            e.err(
                sam,
                "mutation($input: UpdateProjectInput!) { updateProject(input: $input) { id } }",
                json!({ "input": { "id": f.project, "name": "x", "workspaceId": e.ws, "requestId": "r" } }),
            )
            .await,
            "NOT_FOUND"
        );
        assert_eq!(
            e.err(
                sam,
                "mutation($input: CreateProjectTaskSectionInput!) { createProjectTaskSection(input: $input) { id } }",
                json!({ "input": { "projectId": f.project, "workspaceId": e.ws, "requestId": "r" } }),
            )
            .await,
            "NOT_FOUND"
        );

        // Subscriptions: sam does not get the private task's updates; alex does.
        let listen = |viewer: &str, wait: Duration| {
            let mut stream = subscribe(
                &e.schema,
                viewer,
                "subscription($ws: ID!) { taskUpdated(workspaceId: $ws, requestId: \"listener\") { id name } }",
                json!({ "ws": e.ws }),
            );
            tokio::spawn(async move {
                tokio::time::timeout(wait, stream.next())
                    .await
                    .ok()
                    .flatten()
                    .map(|r| r.data.into_json().unwrap())
            })
        };
        let alex_l = listen(alex, Duration::from_secs(10));
        let sam_l = listen(sam, Duration::from_millis(1500));
        tokio::time::sleep(Duration::from_millis(400)).await;
        e.run(
            &e.demo,
            "mutation($input: UpdateTaskInput!) { updateTask(input: $input) { id } }",
            json!({ "input": { "id": f.t1, "name": "Secret design", "workspaceId": e.ws, "requestId": "actor" } }),
        )
        .await;
        let got = alex_l.await.unwrap().expect("alex gets the update");
        assert_eq!(got["taskUpdated"]["name"], json!("Secret design"));
        assert_eq!(sam_l.await.unwrap(), None, "sam must not get the update");

        // A task assigned to sam is visible to sam, the rest of the project is not.
        sqlx::query("UPDATE tasks SET assignee_id = $2 WHERE id = $1")
            .bind(&f.t2)
            .bind(sam)
            .execute(&e.db)
            .await
            .unwrap();
        let d = e
            .run(sam, "query($t: ID!) { node(id: $t) { id ... on Task { projectTasks { id } } } }", json!({ "t": f.t2 }))
            .await;
        assert_eq!(d["node"]["id"], json!(f.t2));
        assert_eq!(d["node"]["projectTasks"], json!([]));

        // Making it public shows it.
        e.run(
            &e.demo,
            "mutation($input: SetProjectPrivacyInput!) { setProjectPrivacy(input: $input) { isPrivate } }",
            json!({ "input": { "id": f.project, "isPrivate": false, "requestId": "r" } }),
        )
        .await;
        let d = e
            .run(sam, "query($p: ID!) { project(where: { id: $p }) { id } }", json!({ "p": f.project }))
            .await;
        assert_eq!(d["project"]["id"], json!(f.project));
    })
    .await;
}

#[tokio::test]
async fn privacy_members_and_last_member() {
    with_env(|e| async move {
        let f = e.project(false).await;
        // Making it private adds the viewer as a member.
        let d = e
            .run(
                &e.sam,
                "mutation($input: SetProjectPrivacyInput!) { setProjectPrivacy(input: $input) { isPrivate projectTeammates { teammateId } } }",
                json!({ "input": { "id": f.project, "isPrivate": true, "requestId": "r" } }),
            )
            .await;
        let members: Vec<String> = d["setProjectPrivacy"]["projectTeammates"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["teammateId"].as_str().unwrap().to_owned())
            .collect();
        assert!(members.contains(&e.sam));
        // Remove alex: alex loses access.
        let pt: String = sqlx::query_scalar(
            "SELECT id FROM project_teammates WHERE project_id = $1 AND teammate_id = $2",
        )
        .bind(&f.project)
        .bind(&e.alex)
        .fetch_one(&e.db)
        .await
        .unwrap();
        e.run(
            &e.demo,
            "mutation($input: DeleteProjectTeammateInput!) { deleteProjectTeammate(input: $input) { id } }",
            json!({ "input": { "id": pt, "requestId": "r" } }),
        )
        .await;
        let d = e
            .run(&e.alex, "query($p: ID!) { project(where: { id: $p }) { id } }", json!({ "p": f.project }))
            .await;
        assert_eq!(d["project"], Value::Null);
        // Down to one member: it cannot be removed.
        sqlx::query("DELETE FROM project_teammates WHERE project_id = $1 AND teammate_id <> $2")
            .bind(&f.project)
            .bind(&e.demo)
            .execute(&e.db)
            .await
            .unwrap();
        let last: String = sqlx::query_scalar("SELECT id FROM project_teammates WHERE project_id = $1")
            .bind(&f.project)
            .fetch_one(&e.db)
            .await
            .unwrap();
        assert_eq!(
            e.err(
                &e.demo,
                "mutation($input: DeleteProjectTeammateInput!) { deleteProjectTeammate(input: $input) { id } }",
                json!({ "input": { "id": last, "requestId": "r" } }),
            )
            .await,
            "BAD_USER_INPUT"
        );
    })
    .await;
}

#[tokio::test]
async fn archive_makes_projects_read_only() {
    with_env(|e| async move {
        let f = e.project(false).await;
        let d = e
            .run(
                &e.demo,
                "mutation($input: ProjectActionInput!) { archiveProject(input: $input) { id archivedAt } }",
                json!({ "input": { "id": f.project, "requestId": "r" } }),
            )
            .await;
        assert!(d["archiveProject"]["archivedAt"].is_string());
        let d = e
            .run(&e.alex, "query($ws: ID!) { archivedProjects(workspaceId: $ws) { id } }", json!({ "ws": e.ws }))
            .await;
        assert_eq!(ids(&d, &["archivedProjects"]), vec![f.project.clone()]);
        // Still readable…
        e.run(&e.alex, "query($p: ID!) { projectTimeline(projectId: $p) { projectId } }", json!({ "p": f.project }))
            .await;
        // …but read-only.
        assert_eq!(
            e.err(
                &e.demo,
                "mutation($input: UpdateProjectInput!) { updateProject(input: $input) { id } }",
                json!({ "input": { "id": f.project, "name": "x", "workspaceId": e.ws, "requestId": "r" } }),
            )
            .await,
            "FORBIDDEN"
        );
        assert_eq!(
            e.err(
                &e.demo,
                "mutation($input: SetTaskDatesInput!) { setTaskDates(input: $input) { id } }",
                json!({ "input": { "taskId": f.t1, "workspaceId": e.ws, "clearDueDate": true, "requestId": "r" } }),
            )
            .await,
            "FORBIDDEN"
        );
        assert_eq!(
            e.err(
                &e.demo,
                "mutation($input: CreateTimelineTaskInput!) { createTimelineTask(input: $input) { id } }",
                json!({ "input": { "projectId": f.project, "projectTaskSectionId": f.s1, "name": "x", "workspaceId": e.ws, "requestId": "r" } }),
            )
            .await,
            "FORBIDDEN"
        );
        e.run(
            &e.demo,
            "mutation($input: ProjectActionInput!) { unarchiveProject(input: $input) { id archivedAt } }",
            json!({ "input": { "id": f.project, "requestId": "r" } }),
        )
        .await;
        e.run(
            &e.demo,
            "mutation($input: SetTaskDatesInput!) { setTaskDates(input: $input) { id } }",
            json!({ "input": { "taskId": f.t1, "workspaceId": e.ws, "clearDueDate": true, "requestId": "r" } }),
        )
        .await;
    })
    .await;
}

#[tokio::test]
async fn delete_undo_and_purge() {
    with_env(|e| async move {
        let f = e.project(false).await;
        let d = e
            .run(
                &e.demo,
                "mutation($input: ProjectActionInput!) { deleteProject(input: $input) { id deletedAt purgeAt } }",
                json!({ "input": { "id": f.project, "requestId": "r" } }),
            )
            .await;
        assert!(d["deleteProject"]["purgeAt"].as_str().unwrap() > d["deleteProject"]["deletedAt"].as_str().unwrap());
        // Hidden from everyone, listed in the trash.
        for v in [&e.demo, &e.sam] {
            let d = e
                .run(v, "query($p: ID!) { project(where: { id: $p }) { id } }", json!({ "p": f.project }))
                .await;
            assert_eq!(d["project"], Value::Null);
        }
        let d = e
            .run(&e.demo, "query($ws: ID!) { trashedProjects(workspaceId: $ws) { id name } }", json!({ "ws": e.ws }))
            .await;
        assert_eq!(ids(&d, &["trashedProjects"]), vec![f.project.clone()]);
        // Undo.
        e.run(
            &e.demo,
            "mutation($input: ProjectActionInput!) { undeleteProject(input: $input) { id } }",
            json!({ "input": { "id": f.project, "requestId": "r" } }),
        )
        .await;
        let d = e
            .run(&e.sam, "query($p: ID!) { project(where: { id: $p }) { id } projectTasks(where: { projectID: $p }) { totalCount } }", json!({ "p": f.project }))
            .await;
        assert_eq!(d["project"]["id"], json!(f.project));
        assert_eq!(d["projectTasks"]["totalCount"], json!(2));
        // Trash again; the sweep only purges after 30 days.
        e.run(
            &e.demo,
            "mutation($input: ProjectActionInput!) { deleteProject(input: $input) { id } }",
            json!({ "input": { "id": f.project, "requestId": "r" } }),
        )
        .await;
        let now = chrono::Utc::now();
        assert_eq!(planning::projects::purge_deleted(&e.db, now).await.unwrap(), 0);
        let later = now + chrono::Duration::days(31);
        assert_eq!(planning::projects::purge_deleted(&e.db, later).await.unwrap(), 1);
        let left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM projects WHERE id = $1")
            .bind(&f.project)
            .fetch_one(&e.db)
            .await
            .unwrap();
        assert_eq!(left, 0);
        // The tasks stay.
        let tasks: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM tasks WHERE id = ANY($1)")
            .bind(vec![f.t1.clone(), f.t2.clone()])
            .fetch_one(&e.db)
            .await
            .unwrap();
        assert_eq!(tasks, 2);
    })
    .await;
}

#[tokio::test]
async fn duplicate_project_with_options() {
    with_env(|e| async move {
        let f = e.project(false).await;
        e.run(
            &e.demo,
            "mutation($input: CreateTaskDependencyInput!) { createTaskDependency(input: $input) { id } }",
            json!({ "input": { "taskId": f.t2, "dependsOnTaskId": f.t1, "workspaceId": e.ws, "requestId": "r" } }),
        )
        .await;
        let d = e
            .run(
                &e.demo,
                "mutation($input: DuplicateProjectInput!) { duplicateProject(input: $input) { id name projectTeammates { teammateId isOwner } } }",
                json!({ "input": { "id": f.project, "name": "Launch copy", "tasks": true, "members": true,
                                   "descriptions": true, "dates": true, "shiftDays": 7, "requestId": "r" } }),
            )
            .await;
        let copy = d["duplicateProject"]["id"].as_str().unwrap().to_owned();
        assert_ne!(copy, f.project);
        assert_eq!(d["duplicateProject"]["name"], json!("Launch copy"));
        let members = d["duplicateProject"]["projectTeammates"].as_array().unwrap();
        assert!(members.iter().any(|m| m["teammateId"] == json!(e.demo) && m["isOwner"] == json!(true)));
        assert!(members.iter().any(|m| m["teammateId"] == json!(e.alex)));
        let t = e
            .run(
                &e.demo,
                "query($p: ID!) { projectTimeline(projectId: $p) { sections { name } tasks { name startDate dueDate } dependencies { id } } }",
                json!({ "p": copy }),
            )
            .await;
        let t = &t["projectTimeline"];
        let names: Vec<&str> = t["sections"].as_array().unwrap().iter().map(|s| s["name"].as_str().unwrap()).collect();
        assert_eq!(names, vec!["Untitled Section", "Later"]);
        let design = t["tasks"].as_array().unwrap().iter().find(|x| x["name"] == json!("Design")).unwrap();
        assert_eq!(design["startDate"], json!("2026-11-09T00:00:00Z"));
        assert_eq!(design["dueDate"], json!("2026-11-13T00:00:00Z"));
        assert_eq!(t["dependencies"].as_array().unwrap().len(), 1);

        // Without tasks or members: one default section, only the owner.
        let d = e
            .run(
                &e.demo,
                "mutation($input: DuplicateProjectInput!) { duplicateProject(input: $input) { id projectTeammates { teammateId } } }",
                json!({ "input": { "id": f.project, "name": "Empty copy", "requestId": "r" } }),
            )
            .await;
        assert_eq!(d["duplicateProject"]["projectTeammates"].as_array().unwrap().len(), 1);
        let empty = d["duplicateProject"]["id"].as_str().unwrap().to_owned();
        let d = e
            .run(&e.demo, "query($p: ID!) { projectTimeline(projectId: $p) { sections { name } tasks { id } } }", json!({ "p": empty }))
            .await;
        assert_eq!(d["projectTimeline"]["tasks"], json!([]));
        assert_eq!(d["projectTimeline"]["sections"].as_array().unwrap().len(), 1);
        // A non-member cannot duplicate a private project.
        let p = e.project(true).await;
        assert_eq!(
            e.err(
                &e.sam,
                "mutation($input: DuplicateProjectInput!) { duplicateProject(input: $input) { id } }",
                json!({ "input": { "id": p.project, "name": "Steal", "tasks": true, "requestId": "r" } }),
            )
            .await,
            "NOT_FOUND"
        );
    })
    .await;
}

#[tokio::test]
async fn exports_csv_and_json() {
    with_env(|e| async move {
        let f = e.project(false).await;
        // A subtask that shows under its parent.
        sqlx::query(
            "INSERT INTO tasks (id, created_by, name, description, task_parent_id) VALUES ($1, $2, 'Wireframes, v2', '{}'::jsonb, $3)",
        )
        .bind(planio_core::id::new_id("0BA"))
        .bind(&e.demo)
        .bind(&f.t1)
        .execute(&e.db)
        .await
        .unwrap();
        let d = e
            .run(
                &e.alex,
                "query($p: ID!) { exportProject(projectId: $p, format: CSV) { filename mimeType content } }",
                json!({ "p": f.project }),
            )
            .await;
        let file = &d["exportProject"];
        assert_eq!(file["filename"], json!("Launch.csv"));
        assert!(file["mimeType"].as_str().unwrap().starts_with("text/csv"));
        let content = file["content"].as_str().unwrap();
        let rows = planning::text::parse_csv(content);
        assert_eq!(rows[0], planning::export::CSV_HEADER.to_vec());
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[1][1], "Design");
        assert_eq!(rows[1][2], "Untitled Section");
        assert_eq!(rows[1][5], "2026-11-02");
        assert_eq!(rows[1][6], "2026-11-06");
        assert_eq!(rows[2][1], "Wireframes, v2");
        assert_eq!(rows[2][11], f.t1);
        assert_eq!(rows[3][1], "Build");
        assert_eq!(rows[3][2], "Later");

        let d = e
            .run(
                &e.alex,
                "query($p: ID!) { exportProject(projectId: $p, format: JSON) { filename mimeType content } }",
                json!({ "p": f.project }),
            )
            .await;
        assert_eq!(d["exportProject"]["mimeType"], json!("application/json"));
        let doc: Value = serde_json::from_str(d["exportProject"]["content"].as_str().unwrap()).unwrap();
        assert_eq!(doc["format"], json!("planio.project.v1"));
        assert_eq!(doc["project"]["name"], json!("Launch"));
        let sections = doc["sections"].as_array().unwrap();
        assert_eq!(sections.len(), 2);
        assert_eq!(sections[0]["tasks"][0]["name"], json!("Design"));
        assert_eq!(sections[0]["tasks"][0]["startDate"], json!("2026-11-02"));
        assert_eq!(sections[0]["tasks"][0]["subtasks"][0]["name"], json!("Wireframes, v2"));
        assert_eq!(sections[1]["tasks"][0]["name"], json!("Build"));

        // The CSV imports back into another project.
        let other = e.project(false).await;
        let d = e
            .run(
                &e.demo,
                "mutation($input: ImportProjectCsvInput!) { importProjectCsv(input: $input) { tasksCreated sectionsCreated } }",
                json!({ "input": { "projectId": other.project, "csv": content, "requestId": "r" } }),
            )
            .await;
        assert_eq!(d["importProjectCsv"]["tasksCreated"], json!(3));
        assert_eq!(d["importProjectCsv"]["sectionsCreated"], json!(0));
        let t = e
            .run(&e.demo, "query($p: ID!) { projectTimeline(projectId: $p) { tasks { name dueDate } } }", json!({ "p": other.project }))
            .await;
        assert_eq!(t["projectTimeline"]["tasks"].as_array().unwrap().len(), 5);
    })
    .await;
}

#[tokio::test]
async fn csv_import_assignees_sections_and_validation() {
    with_env(|e| async move {
        let f = e.project(false).await;
        let alex_email: String = sqlx::query_scalar("SELECT email FROM teammates WHERE id = $1")
            .bind(&e.alex)
            .fetch_one(&e.db)
            .await
            .unwrap();
        let csv = format!(
            "name,section,assignee,due date,completed,description\r\nA,New one,{alex_email},2026-12-01,yes,\"Line 1\nLine 2\"\r\nB,,,,,\r\n,ignored,,,,\r\n"
        );
        let d = e
            .run(
                &e.demo,
                "mutation($input: ImportProjectCsvInput!) { importProjectCsv(input: $input) { tasksCreated sectionsCreated } }",
                json!({ "input": { "projectId": f.project, "csv": csv, "requestId": "r" } }),
            )
            .await;
        assert_eq!(d["importProjectCsv"]["tasksCreated"], json!(2));
        assert_eq!(d["importProjectCsv"]["sectionsCreated"], json!(1));
        let (assignee, completed, due): (Option<String>, bool, Option<chrono::DateTime<chrono::Utc>>) =
            sqlx::query_as("SELECT assignee_id, completed, due_date FROM tasks t JOIN project_tasks pt ON pt.task_id = t.id WHERE pt.project_id = $1 AND t.name = 'A'")
                .bind(&f.project)
                .fetch_one(&e.db)
                .await
                .unwrap();
        assert_eq!(assignee.as_deref(), Some(e.alex.as_str()));
        assert!(completed);
        assert_eq!(due.unwrap().date_naive().to_string(), "2026-12-01");
        assert_eq!(
            e.err(
                &e.demo,
                "mutation($input: ImportProjectCsvInput!) { importProjectCsv(input: $input) { tasksCreated } }",
                json!({ "input": { "projectId": f.project, "csv": "foo,bar\n1,2\n", "requestId": "r" } }),
            )
            .await,
            "BAD_USER_INPUT"
        );
    })
    .await;
}

#[tokio::test]
async fn ical_feed_tokens() {
    with_env(|e| async move {
        let f = e.project(false).await;
        let d = e
            .run(
                &e.alex,
                "mutation($input: ProjectCalendarFeedInput!) { regenerateProjectCalendarFeed(input: $input) { path } }",
                json!({ "input": { "projectId": f.project } }),
            )
            .await;
        let path = d["regenerateProjectCalendarFeed"]["path"].as_str().unwrap().to_owned();
        let token = path.strip_prefix("/ical/").unwrap().strip_suffix(".ics").unwrap().to_owned();
        assert_eq!(token.len(), 64);
        let d = e
            .run(&e.alex, "query($p: ID!) { projectCalendarFeed(projectId: $p) { path } }", json!({ "p": f.project }))
            .await;
        assert_eq!(d["projectCalendarFeed"]["path"], json!(path));
        let now = chrono::Utc::now();
        let cal = planning::ical::feed(&e.db, &token, "https://planio.test", now)
            .await
            .unwrap()
            .expect("feed");
        assert!(cal.starts_with("BEGIN:VCALENDAR\r\nVERSION:2.0\r\n"));
        assert!(cal.ends_with("END:VCALENDAR\r\n"));
        assert_eq!(cal.matches("BEGIN:VEVENT").count(), 2);
        assert!(cal.contains("SUMMARY:Design\r\n"));
        assert!(cal.contains("DTSTART;VALUE=DATE:20261102\r\n"));
        assert!(cal.contains("DTEND;VALUE=DATE:20261107\r\n"));
        assert!(cal.contains(&format!("UID:{}@planio", f.t1)));
        assert!(cal.replace("\r\n ", "").contains(&format!(
            "https://planio.test/projects/{}/list/task/{}",
            f.project, f.t1
        )));
        assert!(cal.split("\r\n").all(|l| l.len() <= 75));
        // Regenerating replaces the URL; the old one stops working.
        let d = e
            .run(
                &e.alex,
                "mutation($input: ProjectCalendarFeedInput!) { regenerateProjectCalendarFeed(input: $input) { path } }",
                json!({ "input": { "projectId": f.project } }),
            )
            .await;
        let new_path = d["regenerateProjectCalendarFeed"]["path"].as_str().unwrap().to_owned();
        assert_ne!(new_path, path);
        assert!(planning::ical::feed(&e.db, &token, "", now).await.unwrap().is_none());
        let token2 = new_path.strip_prefix("/ical/").unwrap().strip_suffix(".ics").unwrap().to_owned();
        assert!(planning::ical::feed(&e.db, &token2, "", now).await.unwrap().is_some());
        // Losing access (private, not a member) disables the feed.
        sqlx::query("UPDATE projects SET is_private = true WHERE id = $1")
            .bind(&f.project)
            .execute(&e.db)
            .await
            .unwrap();
        sqlx::query("DELETE FROM project_teammates WHERE project_id = $1 AND teammate_id = $2")
            .bind(&f.project)
            .bind(&e.alex)
            .execute(&e.db)
            .await
            .unwrap();
        assert!(planning::ical::feed(&e.db, &token2, "", now).await.unwrap().is_none());
        sqlx::query("UPDATE projects SET is_private = false WHERE id = $1")
            .bind(&f.project)
            .execute(&e.db)
            .await
            .unwrap();
        // Revoking.
        let d = e
            .run(
                &e.alex,
                "mutation($input: ProjectCalendarFeedInput!) { revokeProjectCalendarFeed(input: $input) }",
                json!({ "input": { "projectId": f.project } }),
            )
            .await;
        assert_eq!(d["revokeProjectCalendarFeed"], json!(true));
        assert!(planning::ical::feed(&e.db, &token2, "", now).await.unwrap().is_none());
        assert!(planning::ical::feed(&e.db, "not-hex", "", now).await.unwrap().is_none());
    })
    .await;
}

#[tokio::test]
async fn timeline_dates_kinds_and_dependencies() {
    with_env(|e| async move {
        let f = e.project(false).await;
        let set = "mutation($input: SetTaskDatesInput!) { setTaskDates(input: $input) { id startDate dueDate } }";
        let d = e
            .run(
                &e.alex,
                set,
                json!({ "input": { "taskId": f.t1, "workspaceId": e.ws, "startDate": "2026-11-10T00:00:00Z",
                                   "dueDate": "2026-11-12T00:00:00Z", "requestId": "r" } }),
            )
            .await;
        assert_eq!(d["setTaskDates"]["startDate"], json!("2026-11-10T00:00:00Z"));
        assert_eq!(d["setTaskDates"]["dueDate"], json!("2026-11-12T00:00:00Z"));
        // Start after due is refused; clearing works.
        assert_eq!(
            e.err(
                &e.alex,
                set,
                json!({ "input": { "taskId": f.t1, "workspaceId": e.ws, "startDate": "2026-11-20T00:00:00Z", "requestId": "r" } }),
            )
            .await,
            "BAD_USER_INPUT"
        );
        let d = e
            .run(&e.alex, set, json!({ "input": { "taskId": f.t1, "workspaceId": e.ws, "clearStartDate": true, "requestId": "r" } }))
            .await;
        assert_eq!(d["setTaskDates"]["startDate"], Value::Null);
        assert_eq!(d["setTaskDates"]["dueDate"], json!("2026-11-12T00:00:00Z"));

        // Milestones have no start date.
        e.run(&e.alex, set, json!({ "input": { "taskId": f.t1, "workspaceId": e.ws, "startDate": "2026-11-11T00:00:00Z", "requestId": "r" } }))
            .await;
        let d = e
            .run(
                &e.alex,
                "mutation($input: SetTaskKindInput!) { setTaskKind(input: $input) { taskKind startDate dueDate } }",
                json!({ "input": { "taskId": f.t1, "workspaceId": e.ws, "kind": "MILESTONE", "requestId": "r" } }),
            )
            .await;
        assert_eq!(d["setTaskKind"]["taskKind"], json!("MILESTONE"));
        assert_eq!(d["setTaskKind"]["startDate"], Value::Null);

        // Dependencies, with cycle detection.
        let dep = "mutation($input: CreateTaskDependencyInput!) { createTaskDependency(input: $input) { id taskId dependsOnTaskId } }";
        let d = e
            .run(&e.alex, dep, json!({ "input": { "taskId": f.t2, "dependsOnTaskId": f.t1, "workspaceId": e.ws, "requestId": "r" } }))
            .await;
        let dep_id = d["createTaskDependency"]["id"].as_str().unwrap().to_owned();
        assert_eq!(
            e.err(&e.alex, dep, json!({ "input": { "taskId": f.t1, "dependsOnTaskId": f.t2, "workspaceId": e.ws, "requestId": "r" } }))
                .await,
            "BAD_USER_INPUT"
        );
        assert_eq!(
            e.err(&e.alex, dep, json!({ "input": { "taskId": f.t2, "dependsOnTaskId": f.t1, "workspaceId": e.ws, "requestId": "r" } }))
                .await,
            "CONFLICT"
        );
        let d = e
            .run(
                &e.alex,
                "query($t: ID!) { taskDependencies(taskId: $t) { blockedBy { id name } blocking { id } } }",
                json!({ "t": f.t2 }),
            )
            .await;
        assert_eq!(d["taskDependencies"]["blockedBy"][0]["id"], json!(f.t1));
        let d = e
            .run(&e.alex, "query($p: ID!) { projectTimeline(projectId: $p) { tasks { id taskKind } dependencies { id } } }", json!({ "p": f.project }))
            .await;
        assert_eq!(d["projectTimeline"]["dependencies"][0]["id"], json!(dep_id));
        e.run(
            &e.alex,
            "mutation($input: DeleteTaskDependencyInput!) { deleteTaskDependency(input: $input) { id } }",
            json!({ "input": { "id": dep_id, "workspaceId": e.ws, "requestId": "r" } }),
        )
        .await;
        let d = e
            .run(&e.alex, "query($t: ID!) { taskDependencies(taskId: $t) { blockedBy { id } } }", json!({ "t": f.t2 }))
            .await;
        assert_eq!(d["taskDependencies"]["blockedBy"], json!([]));
        // Drawing a task needs a section of the project.
        assert_eq!(
            e.err(
                &e.demo,
                "mutation($input: CreateTimelineTaskInput!) { createTimelineTask(input: $input) { id } }",
                json!({ "input": { "projectId": f.project, "projectTaskSectionId": "0AYnope", "name": "x", "workspaceId": e.ws, "requestId": "r" } }),
            )
            .await,
            "BAD_USER_INPUT"
        );
        let _ = f.s2;
    })
    .await;
}

#[tokio::test]
async fn task_actions() {
    with_env(|e| async move {
        let f = e.project(false).await;
        let ws = &e.ws;
        // A subtask and a tag on t1.
        let sub = planio_core::id::new_id("0BA");
        sqlx::query("INSERT INTO tasks (id, created_by, name, description, task_parent_id) VALUES ($1, $2, 'Sub', '{}'::jsonb, $3)")
            .bind(&sub)
            .bind(&e.demo)
            .bind(&f.t1)
            .execute(&e.db)
            .await
            .unwrap();
        // Duplicate with subtasks, dates and projects.
        let d = e
            .run(
                &e.alex,
                "mutation($input: DuplicateTaskInput!) { duplicateTask(input: $input) { id name dueDate subTasks { name } projectTasks { projectId projectTaskSectionId } } }",
                json!({ "input": { "taskId": f.t1, "workspaceId": ws, "name": "Design (copy)", "subtasks": true,
                                   "dates": true, "projects": true, "requestId": "r" } }),
            )
            .await;
        let copy = &d["duplicateTask"];
        assert_eq!(copy["name"], json!("Design (copy)"));
        assert_eq!(copy["dueDate"], json!("2026-11-06T00:00:00Z"));
        assert_eq!(copy["subTasks"], json!([{ "name": "Sub" }]));
        assert_eq!(copy["projectTasks"][0]["projectTaskSectionId"], json!(f.s1));
        let copy_id = copy["id"].as_str().unwrap().to_owned();
        // It sits right after the original.
        let d = e
            .run(&e.alex, "query($p: ID!) { projectTimeline(projectId: $p) { tasks { id } } }", json!({ "p": f.project }))
            .await;
        let order = ids(&d, &["projectTimeline", "tasks"]);
        assert_eq!(&order[..2], &[f.t1.clone(), copy_id.clone()]);

        // Follow-up.
        let d = e
            .run(
                &e.alex,
                "mutation($input: CreateFollowUpTaskInput!) { createFollowUpTask(input: $input) { id name assigneeId projectTasks { projectId } } }",
                json!({ "input": { "taskId": f.t2, "workspaceId": ws, "name": "Check build", "assigneeId": e.alex, "requestId": "r" } }),
            )
            .await;
        assert_eq!(d["createFollowUpTask"]["assigneeId"], json!(e.alex));
        assert_eq!(d["createFollowUpTask"]["projectTasks"][0]["projectId"], json!(f.project));

        // Make the copy a subtask of t2: it leaves the project.
        let d = e
            .run(
                &e.alex,
                "mutation($input: MakeSubtaskInput!) { makeSubtask(input: $input) { taskParentId projectTasks { id } } }",
                json!({ "input": { "taskId": copy_id, "parentTaskId": f.t2, "workspaceId": ws, "requestId": "r" } }),
            )
            .await;
        assert_eq!(d["makeSubtask"]["taskParentId"], json!(f.t2));
        assert_eq!(d["makeSubtask"]["projectTasks"], json!([]));
        // No cycles.
        assert_eq!(
            e.err(
                &e.alex,
                "mutation($input: MakeSubtaskInput!) { makeSubtask(input: $input) { id } }",
                json!({ "input": { "taskId": f.t2, "parentTaskId": copy_id, "workspaceId": ws, "requestId": "r" } }),
            )
            .await,
            "BAD_USER_INPUT"
        );

        // Merge t2 into t1: t2's subtasks move, t2 goes to the trash.
        let d = e
            .run(
                &e.alex,
                "mutation($input: MergeTasksInput!) { mergeTasks(input: $input) { id subTasks { id } } }",
                json!({ "input": { "taskId": f.t2, "intoTaskId": f.t1, "workspaceId": ws, "requestId": "r" } }),
            )
            .await;
        let subs = ids(&d, &["mergeTasks", "subTasks"]);
        assert!(subs.contains(&copy_id) && subs.contains(&sub));
        let trashed: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM deleted_tasks WHERE task_id = $1")
            .bind(&f.t2)
            .fetch_one(&e.db)
            .await
            .unwrap();
        assert_eq!(trashed, 1);

        // Convert t1 to a project: its subtasks become the project's tasks.
        let d = e
            .run(
                &e.alex,
                "mutation($input: ConvertTaskToProjectInput!) { convertTaskToProject(input: $input) { id name } }",
                json!({ "input": { "taskId": f.t1, "workspaceId": ws, "requestId": "r" } }),
            )
            .await;
        assert_eq!(d["convertTaskToProject"]["name"], json!("Design"));
        let converted = d["convertTaskToProject"]["id"].as_str().unwrap().to_owned();
        let d = e
            .run(&e.alex, "query($p: ID!) { projectTimeline(projectId: $p) { tasks { id } } }", json!({ "p": converted }))
            .await;
        let moved = ids(&d, &["projectTimeline", "tasks"]);
        assert!(moved.contains(&sub) && moved.contains(&copy_id));

        // Print view.
        let d = e
            .run(&e.alex, "query($t: ID!) { taskPrint(taskId: $t) { name subtasks { name } } }", json!({ "t": sub }))
            .await;
        assert_eq!(d["taskPrint"]["name"], json!("Sub"));
    })
    .await;
}

#[tokio::test]
async fn dashboard_status_and_key_resources() {
    with_env(|e| async move {
        let f = e.project(false).await;
        e.run(
            &e.demo,
            "mutation($input: UpdateTaskInput!) { updateTask(input: $input) { id } }",
            json!({ "input": { "id": f.t1, "completed": true, "completedAt": "2026-11-05T10:00:00Z", "workspaceId": e.ws, "requestId": "r" } }),
        )
        .await;
        sqlx::query("UPDATE tasks SET assignee_id = $2 WHERE id = $1")
            .bind(&f.t2)
            .bind(&e.alex)
            .execute(&e.db)
            .await
            .unwrap();
        // The dashboard is asked about a fixed "today"; pin creation times
        // before it so the burn-up doesn't depend on when the test runs.
        sqlx::query("UPDATE tasks SET created_at = '2026-11-01T00:00:00Z' WHERE id = ANY($1)")
            .bind(vec![f.t1.clone(), f.t2.clone()])
            .execute(&e.db)
            .await
            .unwrap();
        let d = e
            .run(
                &e.demo,
                r#"query($p: ID!) { projectDashboard(projectId: $p, today: "2026-11-21") {
                    total completed incomplete overdue
                    bySection { label incomplete completed }
                    byAssignee { key label incomplete completed }
                    burnup { date total completed }
                    upcoming { name } } }"#,
                json!({ "p": f.project }),
            )
            .await;
        let b = &d["projectDashboard"];
        assert_eq!((b["total"].as_i64(), b["completed"].as_i64(), b["incomplete"].as_i64()), (Some(2), Some(1), Some(1)));
        // Build was due on the 20th.
        assert_eq!(b["overdue"], json!(1));
        assert_eq!(
            b["bySection"],
            json!([{ "label": "Untitled Section", "incomplete": 0, "completed": 1 },
                   { "label": "Later", "incomplete": 1, "completed": 0 }])
        );
        assert_eq!(b["byAssignee"][0]["key"], json!(e.alex));
        let burnup = b["burnup"].as_array().unwrap();
        let last = burnup.last().unwrap();
        assert_eq!(last["date"], json!("2026-11-21"));
        assert_eq!((last["total"].as_i64(), last["completed"].as_i64()), (Some(2), Some(1)));
        assert_eq!(b["upcoming"], json!([]));

        // Status updates.
        let d = e
            .run(
                &e.alex,
                "mutation($input: CreateProjectStatusUpdateInput!) { createProjectStatusUpdate(input: $input) { id status note authorId } }",
                json!({ "input": { "projectId": f.project, "status": "AT_RISK", "note": "Build is late", "requestId": "r" } }),
            )
            .await;
        let su = d["createProjectStatusUpdate"]["id"].as_str().unwrap().to_owned();
        assert_eq!(d["createProjectStatusUpdate"]["status"], json!("AT_RISK"));
        let d = e
            .run(&e.demo, "query($p: ID!) { projectTimeline(projectId: $p) { statusUpdate { status note } } }", json!({ "p": f.project }))
            .await;
        assert_eq!(d["projectTimeline"]["statusUpdate"]["note"], json!("Build is late"));
        // Only the author deletes it.
        assert_eq!(
            e.err(
                &e.demo,
                "mutation($input: DeleteProjectStatusUpdateInput!) { deleteProjectStatusUpdate(input: $input) { id } }",
                json!({ "input": { "id": su, "requestId": "r" } }),
            )
            .await,
            "FORBIDDEN"
        );
        e.run(
            &e.alex,
            "mutation($input: DeleteProjectStatusUpdateInput!) { deleteProjectStatusUpdate(input: $input) { id } }",
            json!({ "input": { "id": su, "requestId": "r" } }),
        )
        .await;

        // Brief and links.
        e.run(
            &e.demo,
            "mutation($input: SetProjectBriefInput!) { setProjectBrief(input: $input) { brief } }",
            json!({ "input": { "projectId": f.project, "brief": "Ship it.", "requestId": "r" } }),
        )
        .await;
        e.run(
            &e.demo,
            "mutation($input: CreateProjectLinkInput!) { createProjectLink(input: $input) { id title } }",
            json!({ "input": { "projectId": f.project, "title": "Spec", "url": "https://example.com/spec", "requestId": "r" } }),
        )
        .await;
        assert_eq!(
            e.err(
                &e.demo,
                "mutation($input: CreateProjectLinkInput!) { createProjectLink(input: $input) { id } }",
                json!({ "input": { "projectId": f.project, "url": "javascript:alert(1)", "requestId": "r" } }),
            )
            .await,
            "BAD_USER_INPUT"
        );
        let d = e
            .run(&e.alex, "query($p: ID!) { projectKeyResources(projectId: $p) { brief links { title url } } }", json!({ "p": f.project }))
            .await;
        assert_eq!(d["projectKeyResources"]["brief"], json!("Ship it."));
        assert_eq!(d["projectKeyResources"]["links"], json!([{ "title": "Spec", "url": "https://example.com/spec" }]));
    })
    .await;
}

#[tokio::test]
async fn project_changed_signal() {
    with_env(|e| async move {
        let f = e.project(false).await;
        let listen = |request_id: &str, wait: Duration| {
            let mut stream = subscribe(
                &e.schema,
                &e.alex,
                "subscription($p: ID!, $r: String!) { projectChanged(projectId: $p, requestId: $r) { projectId topic } }",
                json!({ "p": f.project, "r": request_id }),
            );
            tokio::spawn(async move {
                tokio::time::timeout(wait, stream.next())
                    .await
                    .ok()
                    .flatten()
                    .map(|r| {
                        assert!(r.errors.is_empty(), "{:?}", r.errors);
                        r.data.into_json().unwrap()
                    })
            })
        };
        let hit = listen("listener", Duration::from_secs(10));
        let miss = listen("actor", Duration::from_millis(1500));
        tokio::time::sleep(Duration::from_millis(400)).await;
        e.run(
            &e.demo,
            "mutation($input: SetTaskDatesInput!) { setTaskDates(input: $input) { id } }",
            json!({ "input": { "taskId": f.t2, "workspaceId": e.ws, "startDate": "2026-11-18T00:00:00Z", "requestId": "actor" } }),
        )
        .await;
        let got = hit.await.unwrap().expect("listener gets the change");
        assert_eq!(got["projectChanged"]["projectId"], json!(f.project));
        assert_eq!(got["projectChanged"]["topic"], json!("taskUpdated"));
        assert_eq!(miss.await.unwrap(), None);
        // A private project's signal is refused to non-members.
        let p = e.project(true).await;
        let mut stream = subscribe(
            &e.schema,
            &e.sam,
            "subscription($p: ID!) { projectChanged(projectId: $p, requestId: \"x\") { projectId } }",
            json!({ "p": p.project }),
        );
        let first = stream.next().await.unwrap();
        assert_eq!(code(&first), "NOT_FOUND");
    })
    .await;
}

#[tokio::test]
async fn templates_and_default_view() {
    with_env(|e| async move {
        let f = e.project(false).await;
        let d = e
            .run(
                &e.demo,
                "mutation($input: SetProjectTemplateInput!) { setProjectTemplate(input: $input) { isTemplate } }",
                json!({ "input": { "id": f.project, "isTemplate": true, "requestId": "r" } }),
            )
            .await;
        assert_eq!(d["setProjectTemplate"]["isTemplate"], json!(true));
        // A project made from the template is a plain project.
        let d = e
            .run(
                &e.alex,
                "mutation($input: DuplicateProjectInput!) { duplicateProject(input: $input) { id isTemplate } }",
                json!({ "input": { "id": f.project, "name": "From template", "tasks": true, "requestId": "r" } }),
            )
            .await;
        assert_eq!(d["duplicateProject"]["isTemplate"], json!(false));
        let d = e
            .run(
                &e.demo,
                "mutation($input: SetProjectDefaultViewInput!) { setProjectDefaultView(input: $input) { defaultView } }",
                json!({ "input": { "id": f.project, "view": "timeline", "requestId": "r" } }),
            )
            .await;
        assert_eq!(d["setProjectDefaultView"]["defaultView"], json!("timeline"));
        assert_eq!(
            e.err(
                &e.demo,
                "mutation($input: SetProjectDefaultViewInput!) { setProjectDefaultView(input: $input) { id } }",
                json!({ "input": { "id": f.project, "view": "nope", "requestId": "r" } }),
            )
            .await,
            "BAD_USER_INPUT"
        );
    })
    .await;
}

#[tokio::test]
async fn collab_reads_respect_privacy_and_status_updates() {
    with_env(|e| async move {
        use planio_core::repo::collab::portfolios::project_summaries;
        let private = e.project(true).await;
        let public = e.project(false).await;
        let ids = vec![private.project.clone(), public.project.clone()];
        // Portfolios and goals only summarize projects the viewer may see.
        let sam: Vec<String> = project_summaries(&e.db, &e.sam, &ids)
            .await
            .unwrap()
            .into_iter()
            .map(|s| s.project_id)
            .collect();
        assert_eq!(sam, vec![public.project.clone()]);
        let alex = project_summaries(&e.db, &e.alex, &ids).await.unwrap();
        assert_eq!(alex.len(), 2);
        // The latest status update is the portfolio status.
        e.run(
            &e.demo,
            "mutation($input: CreateProjectStatusUpdateInput!) { createProjectStatusUpdate(input: $input) { id } }",
            json!({ "input": { "projectId": public.project, "status": "OFF_TRACK", "requestId": "r" } }),
        )
        .await;
        let s = project_summaries(&e.db, &e.sam, std::slice::from_ref(&public.project))
            .await
            .unwrap();
        assert_eq!(s[0].status, "OFF_TRACK");
        // Advanced search / workspace calendar only see visible tasks.
        let visible: Vec<String> = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
            "SELECT task_id FROM ({}) v",
            planio_core::repo::collab::VISIBLE_TASKS
        )))
        .bind(&e.ws)
        .bind(&e.sam)
        .fetch_all(&e.db)
        .await
        .unwrap();
        assert!(!visible.contains(&private.t1));
        assert!(visible.contains(&public.t1));
    })
    .await;
}

#[tokio::test]
async fn media_respects_privacy() {
    with_env(|e| async move {
        use planio_core::repo::media::links;
        let f = e.project(true).await;
        sqlx::query(
            "INSERT INTO task_links (id, task_id, workspace_id, url, created_by) VALUES ($1, $2, $3, 'https://example.com', $4)",
        )
        .bind(planio_core::id::new_id("0ZZ"))
        .bind(&f.t1)
        .bind(&e.ws)
        .bind(&e.demo)
        .execute(&e.db)
        .await
        .unwrap();
        // The Files views (workspaceTaskLinks) and the task's links.
        assert!(links::for_workspace(&e.db, &e.sam, &e.ws, None, None).await.unwrap().is_empty());
        assert_eq!(links::for_workspace(&e.db, &e.alex, &e.ws, None, None).await.unwrap().len(), 1);
        assert!(links::for_task(&e.db, &e.sam, &f.t1).await.is_err());
        assert_eq!(links::for_task(&e.db, &e.alex, &f.t1).await.unwrap().len(), 1);
        // Comments and other social reads of the task.
        let mut conn = e.db.acquire().await.unwrap();
        assert!(
            planio_core::repo::social::task_workspace(&mut conn, &e.sam, &f.t1, None)
                .await
                .is_err()
        );
        assert!(
            planio_core::repo::social::task_workspace(&mut conn, &e.alex, &f.t1, None)
                .await
                .is_ok()
        );
    })
    .await;
}
