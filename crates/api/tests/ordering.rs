//! Persistent manual order (`move*` mutations), end to end through the
//! GraphQL schema: moves within and between sections (top, middle, bottom),
//! renumbering when a gap runs out, sections, subtasks, membership checks and
//! delivery of the `*Updated` events to other request ids.
//!
//! Needs a Postgres server: set `PLANIO_TEST_DATABASE_URL` to a URL whose user
//! may create databases. Each test creates a `planio_ordering_*` database,
//! loads the demo seed and drops it. Without the variable the tests are skipped.

use std::{future::Future, panic::AssertUnwindSafe, time::Duration};

use async_graphql::{Request, Response, Variables};
use futures::{FutureExt, Stream, StreamExt};
use planio_api::{PlanioSchema, Viewer, build_schema};
use planio_core::{db::Db, events::EventBus};
use serde_json::{Value, json};

// ---- harness ---------------------------------------------------------------

struct TestDb {
    admin: String,
    name: String,
    db: Db,
}

impl TestDb {
    async fn new() -> Option<Self> {
        let Ok(admin) = std::env::var("PLANIO_TEST_DATABASE_URL") else {
            eprintln!("PLANIO_TEST_DATABASE_URL not set; skipped");
            return None;
        };
        let name = format!(
            "planio_ordering_{}",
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

async fn with_db<F, Fut>(f: F)
where
    F: FnOnce(Api) -> Fut,
    Fut: Future<Output = ()>,
{
    let Some(tdb) = TestDb::new().await else {
        return;
    };
    let viewer: String =
        sqlx::query_scalar("SELECT id FROM teammates WHERE email = 'demo@planio.dev'")
            .fetch_one(&tdb.db)
            .await
            .unwrap();
    // The demo user's main workspace (the one holding its My Tasks rows).
    let workspace: String = sqlx::query_scalar(
        "SELECT workspace_id FROM teammate_tasks WHERE teammate_id = $1 GROUP BY workspace_id ORDER BY count(*) DESC LIMIT 1",
    )
    .bind(&viewer)
    .fetch_one(&tdb.db)
    .await
    .unwrap();
    let api = Api {
        schema: build_schema(tdb.db.clone(), EventBus::new()),
        db: tdb.db.clone(),
        viewer,
        workspace,
    };
    let res = AssertUnwindSafe(f(api)).catch_unwind().await;
    tdb.drop().await;
    if let Err(e) = res {
        std::panic::resume_unwind(e);
    }
}

#[derive(Clone)]
struct Api {
    schema: PlanioSchema,
    db: Db,
    viewer: String,
    workspace: String,
}

const MINE: &str = "req-mine";

impl Api {
    fn as_viewer(&self, viewer: &str) -> Self {
        Self {
            viewer: viewer.to_owned(),
            ..self.clone()
        }
    }

    fn request(&self, query: &str, vars: Value) -> Request {
        Request::new(query)
            .variables(Variables::from_json(vars))
            .data(Viewer {
                teammate_id: Some(self.viewer.clone()),
            })
    }

    async fn try_exec(&self, query: &str, vars: Value) -> Response {
        self.schema.execute(self.request(query, vars)).await
    }

    async fn exec(&self, query: &str, vars: Value) -> Value {
        let resp = self.try_exec(query, vars).await;
        assert!(resp.errors.is_empty(), "{query}\nerrors: {:?}", resp.errors);
        resp.data.into_json().unwrap()
    }

    /// The error code of a request that must fail.
    async fn error_code(&self, query: &str, vars: Value) -> String {
        let resp = self.try_exec(query, vars).await;
        let e = resp
            .errors
            .first()
            .unwrap_or_else(|| panic!("{query}: expected an error"));
        let code = e
            .extensions
            .as_ref()
            .and_then(|x| x.get("code"))
            .expect("error code");
        match code {
            async_graphql::Value::String(s) => s.clone(),
            other => other.to_string(),
        }
    }

    async fn subscribe(
        &self,
        query: &str,
        vars: Value,
    ) -> impl Stream<Item = Response> + Unpin + use<> {
        let mut s = self
            .schema
            .execute_stream(self.request(query, vars))
            .boxed();
        if let Ok(Some(resp)) = tokio::time::timeout(Duration::from_millis(100), s.next()).await {
            panic!("subscription ended early: {:?}", resp.errors);
        }
        s
    }

    /// Ids of one list in display order.
    async fn list(&self, table: &str, scope_sql: &str, binds: Vec<String>) -> Vec<String> {
        let sql = format!(
            r#"SELECT id FROM "{table}" WHERE {scope_sql} ORDER BY position, created_at, id"#
        );
        let mut q = sqlx::query_scalar::<_, String>(sqlx::AssertSqlSafe(sql));
        for b in binds {
            q = q.bind(b);
        }
        q.fetch_all(&self.db).await.unwrap()
    }

    async fn teammate_tasks(&self, section: &str) -> Vec<String> {
        self.list(
            "teammate_tasks",
            "teammate_task_section_id = $1",
            vec![section.to_owned()],
        )
        .await
    }
}

async fn next_event(s: &mut (impl Stream<Item = Response> + Unpin)) -> Value {
    let resp = tokio::time::timeout(Duration::from_secs(5), s.next())
        .await
        .expect("no event within 5s")
        .expect("stream ended");
    assert!(
        resp.errors.is_empty(),
        "subscription errors: {:?}",
        resp.errors
    );
    resp.data.into_json().unwrap()
}

async fn no_event(s: &mut (impl Stream<Item = Response> + Unpin)) {
    if let Ok(Some(resp)) = tokio::time::timeout(Duration::from_millis(300), s.next()).await {
        panic!("unexpected event: {:?}", resp.data);
    }
}

/// `mine` subscribes with the mutations' request id (must not get its own
/// echo), `other` with another one (must get every event).
struct Pair<S> {
    mine: S,
    other: S,
}

async fn pair(
    api: &Api,
    query: &str,
    mut vars: Value,
) -> Pair<impl Stream<Item = Response> + Unpin + use<>> {
    vars["requestId"] = json!(MINE);
    let mine = api.subscribe(query, vars.clone()).await;
    vars["requestId"] = json!("req-other");
    let other = api.subscribe(query, vars).await;
    Pair { mine, other }
}

impl<S: Stream<Item = Response> + Unpin> Pair<S> {
    async fn check(&mut self, field: &str) -> Value {
        let ev = next_event(&mut self.other).await;
        no_event(&mut self.mine).await;
        ev[field].clone()
    }
}

fn moved(list: &[String], id: &str, to: usize) -> Vec<String> {
    let mut v: Vec<String> = list.iter().filter(|x| *x != id).cloned().collect();
    v.insert(to, id.to_owned());
    v
}

const MOVE_TT: &str = "mutation($input: MoveTeammateTaskInput!) { moveTeammateTask(input: $input) { id position teammateTaskSectionId } }";
const MOVE_PT: &str = "mutation($input: MoveProjectTaskInput!) { moveProjectTask(input: $input) { id position projectTaskSectionId } }";
const MOVE_TTS: &str = "mutation($input: MoveTeammateTaskSectionInput!) { moveTeammateTaskSection(input: $input) { id position } }";
const MOVE_PTS: &str = "mutation($input: MoveProjectTaskSectionInput!) { moveProjectTaskSection(input: $input) { id position } }";
const MOVE_SUB: &str = "mutation($input: MoveSubtaskInput!) { moveSubtask(input: $input) { id position taskParentId } }";

// ---- tests -------------------------------------------------------------------

#[tokio::test]
async fn teammate_tasks() {
    with_db(|api| async move {
        let ws = api.workspace.clone();
        let me = api.viewer.clone();
        let sections = api
            .list("teammate_task_sections", "teammate_id = $1 AND workspace_id = $2", vec![me.clone(), ws.clone()])
            .await;
        // The section with the most tasks, and another one.
        let mut by_size = vec![];
        for s in &sections {
            by_size.push((api.teammate_tasks(s).await.len(), s.clone()));
        }
        by_size.sort();
        let (n, s1) = by_size.last().cloned().unwrap();
        assert!(n >= 4, "seed has a section with at least 4 tasks");
        let s2 = by_size.iter().rev().find(|(n, s)| *n > 0 && *s != s1).map(|(_, s)| s.clone()).unwrap();

        // The GraphQL edge lists the section's rows in position order.
        let d = api
            .exec(
                "query($id: ID!) { node(id: $id) { ... on TeammateTaskSection { position teammateTasks { id position } } } }",
                json!({ "id": s1 }),
            )
            .await;
        let edge: Vec<String> =
            d["node"]["teammateTasks"].as_array().unwrap().iter().map(|t| t["id"].as_str().unwrap().to_owned()).collect();
        assert_eq!(edge, api.teammate_tasks(&s1).await);

        let mut sub = pair(
            &api,
            "subscription($teammateId: ID!, $workspaceId: ID!, $requestId: String!) { \
               teammateTaskUpdated(teammateId: $teammateId, workspaceId: $workspaceId, requestId: $requestId) { \
                 id position teammateTaskSectionId } }",
            json!({ "teammateId": me, "workspaceId": ws }),
        )
        .await;
        let input = |id: &str, section: &str, after: Option<&str>, before: Option<&str>| {
            json!({ "input": { "id": id, "teammateTaskSectionId": section, "afterId": after, "beforeId": before,
                               "workspaceId": ws, "requestId": MINE } })
        };

        // bottom -> top
        let list = api.teammate_tasks(&s1).await;
        let last = list.last().unwrap().clone();
        let d = api.exec(MOVE_TT, input(&last, &s1, None, Some(&list[0]))).await;
        let rows = d["moveTeammateTask"].as_array().unwrap();
        assert_eq!(rows.len(), 1, "a move writes one row");
        assert_eq!(rows[0]["id"], json!(last));
        assert_eq!(api.teammate_tasks(&s1).await, moved(&list, &last, 0));
        let ev = sub.check("teammateTaskUpdated").await;
        assert_eq!(ev["id"], json!(last));
        assert_eq!(ev["position"], rows[0]["position"]);

        // top -> middle (after the second row)
        let list = api.teammate_tasks(&s1).await;
        api.exec(MOVE_TT, input(&list[0], &s1, Some(&list[2]), None)).await;
        assert_eq!(api.teammate_tasks(&s1).await, moved(&list, &list[0], 2));
        sub.check("teammateTaskUpdated").await;

        // middle -> bottom (no neighbour)
        let list = api.teammate_tasks(&s1).await;
        api.exec(MOVE_TT, input(&list[1], &s1, None, None)).await;
        assert_eq!(api.teammate_tasks(&s1).await, moved(&list, &list[1], list.len() - 1));
        sub.check("teammateTaskUpdated").await;

        // into another section, after its first row
        let list = api.teammate_tasks(&s1).await;
        let other = api.teammate_tasks(&s2).await;
        let d = api.exec(MOVE_TT, input(&list[0], &s2, Some(&other[0]), None)).await;
        assert_eq!(d["moveTeammateTask"][0]["teammateTaskSectionId"], json!(s2));
        assert_eq!(api.teammate_tasks(&s2).await, moved(&other, &list[0], 1));
        assert_eq!(api.teammate_tasks(&s1).await, list[1..].to_vec());
        let ev = sub.check("teammateTaskUpdated").await;
        assert_eq!(ev["teammateTaskSectionId"], json!(s2));

        // a neighbour from another section is refused
        let list = api.teammate_tasks(&s1).await;
        let other = api.teammate_tasks(&s2).await;
        assert_eq!(api.error_code(MOVE_TT, input(&list[0], &s1, Some(&other[0]), None)).await, "BAD_USER_INPUT");

        // Renumbering: keep moving into the gap right after the first row
        // until it is too small; the list is renumbered 1, 2, 3, … in order.
        let mut renumbered = false;
        for i in 0..40 {
            let list = api.teammate_tasks(&s1).await;
            let id = list[if i % 2 == 0 { 2 } else { 3 }].clone();
            let d = api.exec(MOVE_TT, input(&id, &s1, Some(&list[0]), None)).await;
            assert_eq!(api.teammate_tasks(&s1).await, moved(&list, &id, 1));
            let rows = d["moveTeammateTask"].as_array().unwrap().clone();
            for _ in &rows {
                sub.check("teammateTaskUpdated").await;
            }
            if rows.len() > 1 {
                renumbered = true;
                let positions: Vec<f64> = sqlx::query_scalar(
                    "SELECT position FROM teammate_tasks WHERE teammate_task_section_id = $1 ORDER BY position",
                )
                .bind(&s1)
                .fetch_all(&api.db)
                .await
                .unwrap();
                let expected: Vec<f64> = (1..=positions.len()).map(|n| n as f64).collect();
                assert_eq!(positions, expected);
                break;
            }
        }
        assert!(renumbered, "the gap ran out and the section was renumbered");

        // updateTeammateTask still moves between sections (to the end).
        let list = api.teammate_tasks(&s1).await;
        api.exec(
            "mutation($input: UpdateTeammateTaskInput!) { updateTeammateTask(input: $input) { id } }",
            json!({ "input": { "id": list[0], "teammateTaskSectionId": s2, "workspaceId": ws, "requestId": MINE } }),
        )
        .await;
        assert_eq!(api.teammate_tasks(&s2).await.last(), Some(&list[0]));
        sub.check("teammateTaskUpdated").await;

        // New rows go to the end.
        let d = api
            .exec(
                "mutation($input: CreateTeammateTaskInput!) { createTeammateTask(input: $input) { id } }",
                json!({ "input": { "teammateId": me, "teammateTaskSectionId": s1, "workspaceId": ws, "requestId": MINE } }),
            )
            .await;
        assert_eq!(api.teammate_tasks(&s1).await.last().unwrap(), d["createTeammateTask"]["id"].as_str().unwrap());
    })
    .await;
}

#[tokio::test]
async fn sections_and_project_tasks() {
    with_db(|api| async move {
        let ws = api.workspace.clone();
        let me = api.viewer.clone();

        // My Tasks sections
        let mut sub = pair(
            &api,
            "subscription($teammateId: ID!, $workspaceId: ID!, $requestId: String!) { \
               teammateTaskSectionUpdated(teammateId: $teammateId, workspaceId: $workspaceId, requestId: $requestId) { id position } }",
            json!({ "teammateId": me, "workspaceId": ws }),
        )
        .await;
        let tts = || api.list("teammate_task_sections", "teammate_id = $1 AND workspace_id = $2", vec![me.clone(), ws.clone()]);
        let list = tts().await;
        assert!(list.len() >= 2);
        let last = list.last().unwrap().clone();
        api.exec(MOVE_TTS, json!({ "input": { "id": last, "beforeId": list[0], "workspaceId": ws, "requestId": MINE } }))
            .await;
        assert_eq!(tts().await, moved(&list, &last, 0));
        assert_eq!(sub.check("teammateTaskSectionUpdated").await["id"], json!(last));

        // Project sections
        let project: String = sqlx::query_scalar(
            "SELECT p.id FROM projects p JOIN project_task_sections s ON s.project_id = p.id \
             WHERE p.workspace_id = $1 GROUP BY p.id ORDER BY count(*) DESC, p.id LIMIT 1",
        )
        .bind(&ws)
        .fetch_one(&api.db)
        .await
        .unwrap();
        let mut psub = pair(
            &api,
            "subscription($workspaceId: ID!, $requestId: String!) { \
               projectTaskSectionUpdated(workspaceId: $workspaceId, requestId: $requestId) { id position } }",
            json!({ "workspaceId": ws }),
        )
        .await;
        let pts = || api.list("project_task_sections", "project_id = $1", vec![project.clone()]);
        let list = pts().await;
        assert!(list.len() >= 3);
        api.exec(MOVE_PTS, json!({ "input": { "id": list[0], "afterId": list[1], "workspaceId": ws, "requestId": MINE } }))
            .await;
        assert_eq!(pts().await, moved(&list, &list[0], 1));
        assert_eq!(psub.check("projectTaskSectionUpdated").await["id"], json!(list[0]));

        // Project tasks: within and between sections
        let mut tsub = pair(
            &api,
            "subscription($workspaceId: ID!, $requestId: String!) { \
               projectTaskUpdated(workspaceId: $workspaceId, requestId: $requestId) { id position projectTaskSectionId } }",
            json!({ "workspaceId": ws }),
        )
        .await;
        let sections = pts().await;
        let rows = |s: String| {
            let api = api.clone();
            async move { api.list("project_tasks", "project_task_section_id = $1", vec![s.clone()]).await }
        };
        let mut full = vec![];
        for s in &sections {
            if rows(s.clone()).await.len() >= 2 {
                full.push(s.clone());
            }
        }
        assert!(full.len() >= 2, "two project sections with tasks");
        let (a, b) = (full[0].clone(), full[1].clone());
        let list = rows(a.clone()).await;
        let last = list.last().unwrap().clone();
        api.exec(
            MOVE_PT,
            json!({ "input": { "id": last, "projectTaskSectionId": a, "beforeId": list[0], "workspaceId": ws, "requestId": MINE } }),
        )
        .await;
        assert_eq!(rows(a.clone()).await, moved(&list, &last, 0));
        assert_eq!(tsub.check("projectTaskUpdated").await["id"], json!(last));
        let other = rows(b.clone()).await;
        let d = api
            .exec(
                MOVE_PT,
                json!({ "input": { "id": last, "projectTaskSectionId": b, "afterId": other.last().unwrap(), "workspaceId": ws, "requestId": MINE } }),
            )
            .await;
        assert_eq!(d["moveProjectTask"][0]["projectTaskSectionId"], json!(b));
        assert_eq!(rows(b.clone()).await, moved(&other, &last, other.len()));
        // The section's `projectTasks` edge follows the order.
        let d = api
            .exec(
                "query($id: ID!) { node(id: $id) { ... on ProjectTaskSection { projectTasks { id } } } }",
                json!({ "id": b }),
            )
            .await;
        let edge: Vec<String> =
            d["node"]["projectTasks"].as_array().unwrap().iter().map(|s| s["id"].as_str().unwrap().to_owned()).collect();
        assert_eq!(edge, rows(b.clone()).await);
        assert_eq!(tsub.check("projectTaskUpdated").await["projectTaskSectionId"], json!(b));

        // A section of another project is refused.
        let foreign: String = sqlx::query_scalar("SELECT id FROM project_task_sections WHERE project_id <> $1 LIMIT 1")
            .bind(&project)
            .fetch_one(&api.db)
            .await
            .unwrap();
        assert_eq!(
            api.error_code(
                MOVE_PT,
                json!({ "input": { "id": last, "projectTaskSectionId": foreign, "workspaceId": ws, "requestId": MINE } }),
            )
            .await,
            "BAD_USER_INPUT"
        );
    })
    .await;
}

#[tokio::test]
async fn subtasks() {
    with_db(|api| async move {
        let ws = api.workspace.clone();
        let parent: String = sqlx::query_scalar(
            "SELECT p.id FROM tasks p JOIN tasks c ON c.task_parent_id = p.id JOIN teammate_tasks tt ON tt.task_id = p.id \
             WHERE tt.workspace_id = $1 GROUP BY p.id HAVING count(DISTINCT c.id) >= 3 ORDER BY p.id LIMIT 1",
        )
        .bind(&ws)
        .fetch_one(&api.db)
        .await
        .unwrap();
        let subs = || api.list("tasks", "task_parent_id = $1", vec![parent.clone()]);
        let mut sub = pair(
            &api,
            "subscription($workspaceId: ID!, $requestId: String!) { \
               taskUpdated(workspaceId: $workspaceId, requestId: $requestId) { id position taskParentId } }",
            json!({ "workspaceId": ws }),
        )
        .await;

        let list = subs().await;
        let last = list.last().unwrap().clone();
        let d = api
            .exec(MOVE_SUB, json!({ "input": { "id": last, "beforeId": list[0], "workspaceId": ws, "requestId": MINE } }))
            .await;
        assert_eq!(d["moveSubtask"][0]["taskParentId"], json!(parent));
        assert_eq!(subs().await, moved(&list, &last, 0));
        assert_eq!(sub.check("taskUpdated").await["id"], json!(last));

        let list = subs().await;
        api.exec(MOVE_SUB, json!({ "input": { "id": list[0], "afterId": list[1], "workspaceId": ws, "requestId": MINE } }))
            .await;
        assert_eq!(subs().await, moved(&list, &list[0], 1));
        sub.check("taskUpdated").await;

        // `subTasks` lists them in that order.
        let d = api
            .exec("query($id: ID!) { node(id: $id) { ... on Task { subTasks { id position } } } }", json!({ "id": parent }))
            .await;
        let edge: Vec<String> =
            d["node"]["subTasks"].as_array().unwrap().iter().map(|s| s["id"].as_str().unwrap().to_owned()).collect();
        assert_eq!(edge, subs().await);

        // A subtask of another parent as neighbour, and a top-level task, are refused.
        let foreign: String = sqlx::query_scalar(
            "SELECT id FROM tasks WHERE task_parent_id IS NOT NULL AND task_parent_id <> $1 LIMIT 1",
        )
        .bind(&parent)
        .fetch_one(&api.db)
        .await
        .unwrap();
        assert_eq!(
            api.error_code(MOVE_SUB, json!({ "input": { "id": list[0], "afterId": foreign, "workspaceId": ws, "requestId": MINE } }))
                .await,
            "BAD_USER_INPUT"
        );
        assert_eq!(
            api.error_code(MOVE_SUB, json!({ "input": { "id": parent, "workspaceId": ws, "requestId": MINE } })).await,
            "BAD_USER_INPUT"
        );

        // New subtasks go to the end.
        let d = api
            .exec(
                "mutation($input: CreateTaskInput!) { createTask(input: $input) { id } }",
                json!({ "input": { "createdBy": api.viewer, "taskParentId": parent, "isNew": true,
                                   "workspaceId": ws, "requestId": MINE } }),
            )
            .await;
        assert_eq!(subs().await.last().unwrap(), d["createTask"]["id"].as_str().unwrap());
    })
    .await;
}

#[tokio::test]
async fn membership() {
    with_db(|api| async move {
        let ws = api.workspace.clone();
        let outsider: String = planio_core::id::new_id("0AC");
        sqlx::query("INSERT INTO teammates (id, name, email, image) VALUES ($1, 'Outsider', 'outsider@example.com', '')")
            .bind(&outsider)
            .execute(&api.db)
            .await
            .unwrap();
        let out = api.as_viewer(&outsider);

        let (tt, section): (String, String) = sqlx::query_as(
            "SELECT id, teammate_task_section_id FROM teammate_tasks WHERE workspace_id = $1 ORDER BY id LIMIT 1",
        )
        .bind(&ws)
        .fetch_one(&api.db)
        .await
        .unwrap();
        let (pt, psection): (String, String) = sqlx::query_as(
            "SELECT pt.id, pt.project_task_section_id FROM project_tasks pt JOIN projects p ON p.id = pt.project_id \
             WHERE p.workspace_id = $1 ORDER BY pt.id LIMIT 1",
        )
        .bind(&ws)
        .fetch_one(&api.db)
        .await
        .unwrap();
        let tts: String = sqlx::query_scalar("SELECT teammate_task_section_id FROM teammate_tasks WHERE id = $1")
            .bind(&tt)
            .fetch_one(&api.db)
            .await
            .unwrap();
        let subtask: String = sqlx::query_scalar(
            "SELECT c.id FROM tasks c JOIN teammate_tasks tt ON tt.task_id = c.task_parent_id WHERE tt.workspace_id = $1 LIMIT 1",
        )
        .bind(&ws)
        .fetch_one(&api.db)
        .await
        .unwrap();
        let before: Vec<(String, f64)> = sqlx::query_as("SELECT id, position FROM teammate_tasks ORDER BY id")
            .fetch_all(&api.db)
            .await
            .unwrap();

        let r = |extra: Value| {
            let mut input = json!({ "workspaceId": ws, "requestId": MINE });
            input.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            json!({ "input": input })
        };
        assert_eq!(out.error_code(MOVE_TT, r(json!({ "id": tt, "teammateTaskSectionId": section }))).await, "FORBIDDEN");
        assert_eq!(out.error_code(MOVE_PT, r(json!({ "id": pt, "projectTaskSectionId": psection }))).await, "FORBIDDEN");
        assert_eq!(out.error_code(MOVE_TTS, r(json!({ "id": tts }))).await, "FORBIDDEN");
        assert_eq!(out.error_code(MOVE_PTS, r(json!({ "id": psection }))).await, "FORBIDDEN");
        assert_eq!(out.error_code(MOVE_SUB, r(json!({ "id": subtask }))).await, "FORBIDDEN");

        // A member naming another workspace than the row's is refused too.
        let other_ws: String = planio_core::id::new_id("0AD");
        sqlx::query("INSERT INTO workspaces (id, created_by, name, description) VALUES ($1, $2, 'Other', '{}')")
            .bind(&other_ws)
            .bind(&outsider)
            .execute(&api.db)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO workspace_teammates (id, workspace_id, teammate_id, role, is_owner) VALUES ($1, $2, $3, 'Member', true)",
        )
        .bind(planio_core::id::new_id("0AL"))
        .bind(&other_ws)
        .bind(&outsider)
        .execute(&api.db)
        .await
        .unwrap();
        let wrong = json!({ "input": { "id": tt, "teammateTaskSectionId": section, "workspaceId": other_ws, "requestId": MINE } });
        assert_eq!(out.error_code(MOVE_TT, wrong).await, "FORBIDDEN");

        // Nothing moved.
        let after: Vec<(String, f64)> = sqlx::query_as("SELECT id, position FROM teammate_tasks ORDER BY id")
            .fetch_all(&api.db)
            .await
            .unwrap();
        assert_eq!(before, after);
    })
    .await;
}
