//! Integration tests for the tasks group (`task`, `teammate_task`,
//! `project_task`, `deleted_task`): every mutation, the delete/undelete round
//! trip, one subscription per topic (delivered to other request ids, filtered
//! for the sender's), and the app's documents (`tests/documents`).
//!
//! Needs Postgres: set `PLANIO_TEST_DATABASE_URL` to a server URL whose user may
//! create databases (e.g. `postgres://planio:planio@localhost:5433/postgres`).
//! Each test creates, seeds and drops its own `planio_tasks_*` database.
//! Without the variable the tests are skipped.

mod documents;

use std::{collections::BTreeMap, time::Duration};

use async_graphql::{Request, Variables};
use futures::StreamExt;
use planio_api::{PlanioSchema, Viewer, build_schema};
use planio_core::{db::Db, events::EventBus};
use serde_json::{Value, json};

// ---------------------------------------------------------------------------
// Fixture
// ---------------------------------------------------------------------------

struct TempDb {
    admin: String,
    name: String,
    db: Db,
}

impl TempDb {
    async fn new() -> Option<Self> {
        let admin = std::env::var("PLANIO_TEST_DATABASE_URL").ok()?;
        let name = format!(
            "planio_tasks_{}",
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

/// Seeded ids used by the tests.
struct Ids {
    demo: String,
    alex: String,
    ws: String,
    /// A non-new task of demo's that is in My Tasks, a project and both activity feeds.
    rich_task: String,
    /// Demo's sections in `ws`: (regular, "Recently assigned").
    section: String,
    assigned_section: String,
    /// A project of `ws` and one of its sections.
    project: String,
    project_section: String,
}

struct Ctx {
    t: TempDb,
    schema: PlanioSchema,
    ids: Ids,
}

async fn scalar(db: &Db, sql: &str, binds: &[&str]) -> String {
    let mut q = sqlx::query_scalar::<_, String>(sqlx::AssertSqlSafe(sql.to_owned()));
    for b in binds {
        q = q.bind(*b);
    }
    q.fetch_one(db)
        .await
        .unwrap_or_else(|e| panic!("{sql}: {e}"))
}

async fn count(db: &Db, sql: &str, bind: &str) -> i64 {
    sqlx::query_scalar(sqlx::AssertSqlSafe(sql.to_owned()))
        .bind(bind)
        .fetch_one(db)
        .await
        .unwrap()
}

async fn setup() -> Option<Ctx> {
    let t = TempDb::new().await?;
    let db = &t.db;
    let demo = scalar(
        db,
        "SELECT id FROM teammates WHERE email = $1",
        &[planio_core::seed::teammate::DEMO_EMAIL],
    )
    .await;
    let ws = scalar(
        db,
        "SELECT w.id FROM workspaces w JOIN workspace_teammates wt ON wt.workspace_id = w.id \
         WHERE wt.teammate_id = $1 AND w.name = $2",
        &[&demo, planio_core::seed::workspace::MY_WORKSPACE],
    )
    .await;
    let alex = scalar(
        db,
        "SELECT t.id FROM teammates t JOIN workspace_teammates wt ON wt.teammate_id = t.id \
         WHERE wt.workspace_id = $1 AND t.id <> $2 ORDER BY t.email LIMIT 1",
        &[&ws, &demo],
    )
    .await;
    let rich_task = scalar(
        db,
        "SELECT t.id FROM tasks t WHERE NOT t.is_new \
           AND EXISTS (SELECT 1 FROM teammate_tasks x WHERE x.task_id = t.id AND x.teammate_id = $1 AND x.workspace_id = $2) \
           AND EXISTS (SELECT 1 FROM project_tasks x WHERE x.task_id = t.id) \
           AND EXISTS (SELECT 1 FROM task_activity_tasks x WHERE x.task_id = t.id) \
           AND EXISTS (SELECT 1 FROM workspace_activity_tasks x WHERE x.task_id = t.id) \
         ORDER BY t.id LIMIT 1",
        &[&demo, &ws],
    )
    .await;
    let section = scalar(
        db,
        "SELECT id FROM teammate_task_sections WHERE teammate_id = $1 AND workspace_id = $2 AND NOT assigned ORDER BY id LIMIT 1",
        &[&demo, &ws],
    )
    .await;
    let assigned_section = scalar(
        db,
        "SELECT id FROM teammate_task_sections WHERE teammate_id = $1 AND workspace_id = $2 AND assigned",
        &[&demo, &ws],
    )
    .await;
    let project = scalar(
        db,
        "SELECT p.id FROM projects p WHERE p.workspace_id = $1 \
           AND (SELECT count(*) FROM project_task_sections s WHERE s.project_id = p.id) >= 2 ORDER BY p.id LIMIT 1",
        &[&ws],
    )
    .await;
    let project_section =
        scalar(db, "SELECT id FROM project_task_sections WHERE project_id = $1 ORDER BY created_at, id LIMIT 1", &[&project])
            .await;
    let schema = build_schema(t.db.clone(), EventBus::new());
    let ids = Ids {
        demo,
        alex,
        ws,
        rich_task,
        section,
        assigned_section,
        project,
        project_section,
    };
    Some(Ctx { t, schema, ids })
}

impl Ctx {
    fn viewer(&self) -> Viewer {
        Viewer {
            teammate_id: Some(self.ids.demo.clone()),
        }
    }

    async fn try_exec(&self, doc: &str, vars: Value) -> async_graphql::Response {
        self.schema
            .execute(
                Request::new(doc)
                    .variables(Variables::from_json(vars))
                    .data(self.viewer()),
            )
            .await
    }

    async fn exec(&self, doc: &str, vars: Value) -> Value {
        let res = self.try_exec(doc, vars).await;
        assert!(res.errors.is_empty(), "{doc}\n=> {:?}", res.errors);
        res.data.into_json().unwrap()
    }

    /// Rows related to a task, as JSON, for before/after comparisons.
    async fn snapshot(&self, task_id: &str) -> BTreeMap<&'static str, Vec<Value>> {
        let mut out = BTreeMap::new();
        for table in [
            "teammate_tasks",
            "project_tasks",
            "task_activity_tasks",
            "workspace_activity_tasks",
            "deleted_tasks",
            "deleted_teammate_tasks",
            "deleted_project_tasks",
            "deleted_task_activity_tasks",
            "deleted_workspace_activity_tasks",
        ] {
            let sql = format!("SELECT to_jsonb(x) FROM {table} x WHERE task_id = $1 ORDER BY id");
            let rows: Vec<Value> = sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
                .bind(task_id)
                .fetch_all(&self.t.db)
                .await
                .unwrap();
            out.insert(table, rows);
        }
        out
    }

    /// Subscribe twice to `doc`: one listener with another request id (must
    /// get the event) and one with `ACTOR` (must not). Wait until both are
    /// registered, then call `fire`.
    async fn probe(&self, doc: &str, vars: Value) -> Probe {
        let listen = |request_id: &str, wait: Duration| {
            let mut vars = vars.clone();
            vars["requestId"] = json!(request_id);
            let req = Request::new(doc)
                .variables(Variables::from_json(vars))
                .data(self.viewer());
            let mut stream = self.schema.execute_stream(req);
            tokio::spawn(async move {
                match tokio::time::timeout(wait, stream.next()).await {
                    Ok(Some(res)) => {
                        assert!(
                            res.errors.is_empty(),
                            "subscription errors: {:?}",
                            res.errors
                        );
                        Some(res.data.into_json().unwrap())
                    }
                    _ => None,
                }
            })
        };
        let hit = listen("listener", Duration::from_secs(10));
        let miss = listen(ACTOR, Duration::from_millis(1500));
        // Let both subscriptions run their resolvers and attach to the bus.
        tokio::time::sleep(Duration::from_millis(400)).await;
        Probe { hit, miss }
    }
}

const ACTOR: &str = "actor";

struct Probe {
    hit: tokio::task::JoinHandle<Option<Value>>,
    miss: tokio::task::JoinHandle<Option<Value>>,
}

impl Probe {
    /// The event payload delivered to the other listener; asserts the actor's
    /// own subscription was filtered out.
    async fn received(self) -> Value {
        let hit = self
            .hit
            .await
            .unwrap()
            .expect("event delivered to another request id");
        assert!(
            self.miss.await.unwrap().is_none(),
            "event echoed to its own request id"
        );
        hit
    }
}

// ---------------------------------------------------------------------------
// task
// ---------------------------------------------------------------------------

const DELETE_TASK: &str = r#"mutation($input: DeleteTaskInput!) { deleteTask(input: $input) {
    teammateTask { id taskId teammateId } projectTasks { id projectId } deletedTask { id taskId workspaceId task { id } } } }"#;
const UNDELETE_TASK: &str = r#"mutation($input: UndeleteTaskInput!) { undeleteTask(input: $input) {
    teammateTask { id taskId task { id name } } projectTasks { id projectId } deletedTask { id taskId } } }"#;

#[tokio::test]
async fn delete_undelete_round_trip_restores_every_row() {
    let Some(c) = setup().await else { return };
    let task = c.ids.rich_task.clone();
    let before = c.snapshot(&task).await;
    assert!(before["deleted_tasks"].is_empty());

    let probe = c
        .probe(
            "subscription($workspaceId: ID!, $requestId: String!) { taskDeleted(workspaceId: $workspaceId, requestId: $requestId) { deletedTask { taskId } projectTasks { id } } }",
            json!({ "workspaceId": c.ids.ws }),
        )
        .await;
    let res = c
        .exec(
            DELETE_TASK,
            json!({ "input": { "taskId": task, "workspaceId": c.ids.ws, "requestId": ACTOR } }),
        )
        .await;
    let ev = probe.received().await;
    assert_eq!(ev["taskDeleted"]["deletedTask"]["taskId"], json!(task));
    let payload = &res["deleteTask"];
    assert_eq!(payload["teammateTask"]["taskId"], json!(task));
    assert_eq!(payload["teammateTask"]["teammateId"], json!(c.ids.demo));
    assert_eq!(
        payload["projectTasks"].as_array().unwrap().len(),
        before["project_tasks"].len()
    );
    assert_eq!(payload["deletedTask"]["task"]["id"], json!(task));

    let mid = c.snapshot(&task).await;
    for live in [
        "teammate_tasks",
        "project_tasks",
        "task_activity_tasks",
        "workspace_activity_tasks",
    ] {
        assert!(mid[live].is_empty(), "{live} not detached");
    }
    assert_eq!(mid["deleted_tasks"].len(), 1);
    assert_eq!(
        mid["deleted_teammate_tasks"].len(),
        before["teammate_tasks"].len()
    );
    assert_eq!(
        mid["deleted_project_tasks"].len(),
        before["project_tasks"].len()
    );
    assert_eq!(
        mid["deleted_task_activity_tasks"].len(),
        before["task_activity_tasks"].len()
    );
    assert_eq!(
        mid["deleted_workspace_activity_tasks"].len(),
        before["workspace_activity_tasks"].len()
    );
    // The archived rows keep the ids of the rows they archive.
    assert_eq!(
        mid["deleted_teammate_tasks"][0]["teammate_task_id"],
        before["teammate_tasks"][0]["id"]
    );

    let probe = c
        .probe(
            "subscription($workspaceId: ID!, $requestId: String!) { taskUndeleted(workspaceId: $workspaceId, requestId: $requestId) { teammateTask { id } deletedTask { taskId } } }",
            json!({ "workspaceId": c.ids.ws }),
        )
        .await;
    let res = c
        .exec(
            UNDELETE_TASK,
            json!({ "input": { "taskId": task, "workspaceId": c.ids.ws, "requestId": ACTOR } }),
        )
        .await;
    let ev = probe.received().await;
    assert_eq!(
        ev["taskUndeleted"]["teammateTask"]["id"],
        before["teammate_tasks"][0]["id"]
    );
    assert_eq!(
        res["undeleteTask"]["teammateTask"]["id"],
        before["teammate_tasks"][0]["id"]
    );
    assert_eq!(res["undeleteTask"]["deletedTask"]["taskId"], json!(task));
    assert_eq!(
        res["undeleteTask"]["projectTasks"]
            .as_array()
            .unwrap()
            .len(),
        before["project_tasks"].len()
    );

    // Every row is back with its id and timestamps; the trash is empty.
    assert_eq!(c.snapshot(&task).await, before);

    // Undeleting a task that is not in the trash fails.
    let err = c
        .try_exec(
            UNDELETE_TASK,
            json!({ "input": { "taskId": task, "workspaceId": c.ids.ws, "requestId": ACTOR } }),
        )
        .await;
    assert_eq!(
        err.errors[0].extensions.as_ref().unwrap().get("code"),
        Some(&async_graphql::Value::from("NOT_FOUND"))
    );

    // A brand-new (`isNew`) task is not archived: undelete has nothing to restore.
    let created = c
        .exec(
            "mutation($input: CreateTeammateTaskInput!) { createTeammateTask(input: $input) { id taskId task { isNew } } }",
            json!({ "input": { "teammateId": c.ids.demo, "teammateTaskSectionId": c.ids.section, "workspaceId": c.ids.ws, "requestId": ACTOR } }),
        )
        .await;
    let new_task = created["createTeammateTask"]["taskId"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(created["createTeammateTask"]["task"]["isNew"], json!(true));
    c.exec(
        DELETE_TASK,
        json!({ "input": { "taskId": new_task, "workspaceId": c.ids.ws, "requestId": ACTOR } }),
    )
    .await;
    let snap = c.snapshot(&new_task).await;
    assert!(snap["teammate_tasks"].is_empty());
    assert!(snap["deleted_teammate_tasks"].is_empty());
    assert_eq!(snap["deleted_tasks"].len(), 1);
    let res = c
        .exec(
            UNDELETE_TASK,
            json!({ "input": { "taskId": new_task, "workspaceId": c.ids.ws, "requestId": ACTOR } }),
        )
        .await;
    assert_eq!(res["undeleteTask"]["teammateTask"], Value::Null);

    // Deleting a task nobody has in My Tasks returns an empty teammate task (id "").
    let res = c
        .exec(
            DELETE_TASK,
            json!({ "input": { "taskId": new_task, "workspaceId": c.ids.ws, "requestId": ACTOR } }),
        )
        .await;
    assert_eq!(res["deleteTask"]["teammateTask"]["id"], json!(""));

    // deleteAllTask archives every task (even new ones); undeleteTask restores each.
    let tasks: Vec<String> = sqlx::query_scalar(
        "SELECT task_id FROM teammate_tasks WHERE teammate_id = $1 AND workspace_id = $2 ORDER BY id LIMIT 3",
    )
    .bind(&c.ids.demo)
    .bind(&c.ids.ws)
    .fetch_all(&c.t.db)
    .await
    .unwrap();
    let mut befores = Vec::new();
    for t in &tasks {
        befores.push(c.snapshot(t).await);
    }
    let res = c
        .exec(
            "mutation($input: DeleteAllTaskInput!) { deleteAllTask(input: $input) { teammateTasks { id } projectTasks { id } deletedTasks { id taskId } } }",
            json!({ "input": { "taskIds": tasks, "workspaceId": c.ids.ws, "requestId": ACTOR } }),
        )
        .await;
    assert_eq!(
        res["deleteAllTask"]["teammateTasks"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
    assert_eq!(
        res["deleteAllTask"]["deletedTasks"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
    for (t, before) in tasks.iter().zip(&befores) {
        let mid = c.snapshot(t).await;
        assert!(mid["teammate_tasks"].is_empty());
        assert_eq!(
            mid["deleted_teammate_tasks"].len(),
            before["teammate_tasks"].len()
        );
        c.exec(
            UNDELETE_TASK,
            json!({ "input": { "taskId": t, "workspaceId": c.ids.ws, "requestId": ACTOR } }),
        )
        .await;
        assert_eq!(&c.snapshot(t).await, before);
    }

    c.t.drop().await;
}

#[tokio::test]
async fn create_update_assign_unassign_task() {
    let Some(c) = setup().await else { return };
    let db = &c.t.db;

    // createTask always makes a blank, new task (input name is ignored).
    let res = c
        .exec(
            "mutation($input: CreateTaskInput!) { createTask(input: $input) { id name isNew createdBy description taskParentId } }",
            json!({ "input": { "name": "ignored", "createdBy": c.ids.demo, "taskParentId": c.ids.rich_task, "workspaceId": c.ids.ws, "requestId": ACTOR } }),
        )
        .await;
    let task = &res["createTask"];
    let sub_id = task["id"].as_str().unwrap().to_owned();
    assert_eq!(task["name"], json!(""));
    assert_eq!(task["isNew"], json!(true));
    assert_eq!(task["createdBy"], json!(c.ids.demo));
    assert_eq!(task["taskParentId"], json!(c.ids.rich_task));
    assert_eq!(
        task["description"],
        json!({ "type": "doc", "content": [{ "type": "paragraph", "content": null }] })
    );

    // updateTask: fields, clears, and edges.
    let probe = c
        .probe(
            "subscription($workspaceId: ID!, $requestId: String!) { taskUpdated(workspaceId: $workspaceId, requestId: $requestId) { id name dueDate } }",
            json!({ "workspaceId": c.ids.ws }),
        )
        .await;
    const UPDATE: &str = "mutation($input: UpdateTaskInput!) { updateTask(input: $input) { id name isNew completed completedAt dueDate dueTime assigneeId taskParentId subTasks { id } description } }";
    let res = c
        .exec(
            UPDATE,
            json!({ "input": {
                "id": c.ids.rich_task, "workspaceId": c.ids.ws, "requestId": ACTOR,
                "name": "Renamed", "isNew": false, "completed": true,
                "completedAt": "2026-01-02T03:04:05Z", "dueDate": "2026-02-03T00:00:00Z",
                "description": { "type": "doc", "content": [] },
                "removeSubTaskIDs": [sub_id],
            } }),
        )
        .await;
    let u = &res["updateTask"];
    assert_eq!(u["name"], json!("Renamed"));
    assert_eq!(u["completed"], json!(true));
    assert_eq!(u["completedAt"], json!("2026-01-02T03:04:05Z"));
    assert_eq!(u["dueDate"], json!("2026-02-03T00:00:00Z"));
    assert_eq!(u["description"], json!({ "type": "doc", "content": [] }));
    assert!(
        !u["subTasks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["id"] == json!(sub_id))
    );
    let ev = probe.received().await;
    assert_eq!(ev["taskUpdated"]["name"], json!("Renamed"));

    let res = c
        .exec(
            UPDATE,
            json!({ "input": {
                "id": c.ids.rich_task, "workspaceId": c.ids.ws, "requestId": ACTOR,
                "clearCompletedAt": true, "clearDueDate": true, "clearTeammate": true,
                "addSubTaskIDs": [sub_id],
            } }),
        )
        .await;
    let u = &res["updateTask"];
    assert_eq!(u["completedAt"], json!(""));
    assert_eq!(u["dueDate"], json!(""));
    assert_eq!(u["assigneeId"], json!(""));
    assert!(
        u["subTasks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["id"] == json!(sub_id))
    );
    // A value wins over its clear flag (the clear is applied first, then the value).
    let res = c
        .exec(
            UPDATE,
            json!({ "input": { "id": c.ids.rich_task, "workspaceId": c.ids.ws, "requestId": ACTOR,
                               "clearDueTime": true, "dueTime": "2026-02-03T10:00:00Z" } }),
        )
        .await;
    assert_eq!(res["updateTask"]["dueTime"], json!("2026-02-03T10:00:00Z"));

    // Child edges: move a tag to the new sub task, then remove it.
    let tag_row = scalar(
        db,
        "SELECT id FROM task_tags WHERE task_id <> $1 ORDER BY id LIMIT 1",
        &[&sub_id],
    )
    .await;
    c.exec(UPDATE, json!({ "input": { "id": sub_id, "workspaceId": c.ids.ws, "requestId": ACTOR, "addTaskTagIDs": [tag_row] } }))
        .await;
    assert_eq!(
        count(
            db,
            "SELECT count(*) FROM task_tags WHERE task_id = $1",
            &sub_id
        )
        .await,
        1
    );
    c.exec(UPDATE, json!({ "input": { "id": sub_id, "workspaceId": c.ids.ws, "requestId": ACTOR, "removeTaskTagIDs": [tag_row] } }))
        .await;
    assert_eq!(
        count(
            db,
            "SELECT count(*) FROM task_tags WHERE task_id = $1",
            &sub_id
        )
        .await,
        0
    );

    // assignTask: replaces the My Tasks row with one in the assignee's
    // "Recently assigned" section of the workspace.
    let probe = c
        .probe(
            "subscription($workspaceId: ID!, $requestId: String!) { taskAssigned(workspaceId: $workspaceId, requestId: $requestId) { task { id assigneeId } teammateTask { id teammateId } } }",
            json!({ "workspaceId": c.ids.ws }),
        )
        .await;
    let res = c
        .exec(
            "mutation($input: AssignTaskInput!) { assignTask(input: $input) { task { id assigneeId } teammateTask { id teammateId teammateTaskSectionId workspaceId taskId } } }",
            json!({ "input": { "id": c.ids.rich_task, "assigneeId": c.ids.alex, "workspaceId": c.ids.ws, "requestId": ACTOR } }),
        )
        .await;
    let a = &res["assignTask"];
    assert_eq!(a["task"]["assigneeId"], json!(c.ids.alex));
    assert_eq!(a["teammateTask"]["teammateId"], json!(c.ids.alex));
    assert_eq!(a["teammateTask"]["workspaceId"], json!(c.ids.ws));
    let alex_assigned = scalar(
        db,
        "SELECT id FROM teammate_task_sections WHERE teammate_id = $1 AND workspace_id = $2 AND assigned",
        &[&c.ids.alex, &c.ids.ws],
    )
    .await;
    assert_eq!(
        a["teammateTask"]["teammateTaskSectionId"],
        json!(alex_assigned)
    );
    assert_eq!(
        count(
            db,
            "SELECT count(*) FROM teammate_tasks WHERE task_id = $1",
            &c.ids.rich_task
        )
        .await,
        1
    );
    let ev = probe.received().await;
    assert_eq!(
        ev["taskAssigned"]["teammateTask"]["teammateId"],
        json!(c.ids.alex)
    );

    // Assigning to yourself lands in your own "Recently assigned".
    let res = c
        .exec(
            "mutation($input: AssignTaskInput!) { assignTask(input: $input) { teammateTask { id teammateTaskSectionId } } }",
            json!({ "input": { "id": sub_id, "assigneeId": c.ids.demo, "workspaceId": c.ids.ws, "requestId": ACTOR } }),
        )
        .await;
    assert_eq!(
        res["assignTask"]["teammateTask"]["teammateTaskSectionId"],
        json!(c.ids.assigned_section)
    );

    // unassignTask.
    let tt = a["teammateTask"]["id"].clone();
    let probe = c
        .probe(
            "subscription($workspaceId: ID!, $requestId: String!) { taskUnassigned(workspaceId: $workspaceId, requestId: $requestId) { task { id } teammateTaskId } }",
            json!({ "workspaceId": c.ids.ws }),
        )
        .await;
    let res = c
        .exec(
            "mutation($input: UnassignTaskInput!) { unassignTask(input: $input) { task { id assigneeId } teammateTaskId } }",
            json!({ "input": { "id": c.ids.rich_task, "workspaceId": c.ids.ws, "requestId": ACTOR } }),
        )
        .await;
    assert_eq!(res["unassignTask"]["teammateTaskId"], tt);
    assert_eq!(res["unassignTask"]["task"]["assigneeId"], json!(""));
    assert_eq!(
        count(
            db,
            "SELECT count(*) FROM teammate_tasks WHERE task_id = $1",
            &c.ids.rich_task
        )
        .await,
        0
    );
    let ev = probe.received().await;
    assert_eq!(ev["taskUnassigned"]["teammateTaskId"], tt);

    // Unassigning again: no My Tasks row left.
    let err = c
        .try_exec(
            "mutation($input: UnassignTaskInput!) { unassignTask(input: $input) { teammateTaskId } }",
            json!({ "input": { "id": c.ids.rich_task, "workspaceId": c.ids.ws, "requestId": ACTOR } }),
        )
        .await;
    assert!(!err.errors.is_empty());

    // Authorization: no viewer, and a workspace the viewer is not in.
    let anon = c
        .schema
        .execute(Request::new("mutation { createTask(input: { createdBy: \"x\", workspaceId: \"y\", requestId: \"z\" }) { id } }"))
        .await;
    assert_eq!(
        anon.errors[0].extensions.as_ref().unwrap().get("code"),
        Some(&async_graphql::Value::from("UNAUTHENTICATED"))
    );
    let other_ws = scalar(
        db,
        "SELECT id FROM workspaces w WHERE NOT EXISTS (SELECT 1 FROM workspace_teammates wt WHERE wt.workspace_id = w.id AND wt.teammate_id = $1) \
         UNION ALL SELECT 'none' LIMIT 1",
        &[&c.ids.demo],
    )
    .await;
    let forbidden = c
        .try_exec(UPDATE, json!({ "input": { "id": c.ids.rich_task, "workspaceId": other_ws, "requestId": ACTOR, "name": "x" } }))
        .await;
    assert_eq!(
        forbidden.errors[0].extensions.as_ref().unwrap().get("code"),
        Some(&async_graphql::Value::from("FORBIDDEN"))
    );

    c.t.drop().await;
}

// ---------------------------------------------------------------------------
// teammate_task
// ---------------------------------------------------------------------------

#[tokio::test]
async fn teammate_tasks_and_due_soon() {
    let Some(c) = setup().await else { return };
    let db = &c.t.db;
    let sub_vars = json!({ "teammateId": c.ids.demo, "workspaceId": c.ids.ws });

    let probe = c
        .probe(
            "subscription($teammateId: ID!, $workspaceId: ID!, $requestId: String!) { teammateTaskCreated(teammateId: $teammateId, workspaceId: $workspaceId, requestId: $requestId) { id taskId } }",
            sub_vars.clone(),
        )
        .await;
    let res = c
        .exec(
            "mutation($input: CreateTeammateTaskInput!) { createTeammateTask(input: $input) { id taskId teammateId teammateTaskSectionId workspaceId task { isNew name createdBy assigneeId taskParentId taskFeeds { isFirst teammateId } } } }",
            json!({ "input": { "teammateId": c.ids.demo, "teammateTaskSectionId": c.ids.section, "workspaceId": c.ids.ws, "taskParentId": c.ids.rich_task, "requestId": ACTOR } }),
        )
        .await;
    let tt = &res["createTeammateTask"];
    let tt_id = tt["id"].as_str().unwrap().to_owned();
    let task_id = tt["taskId"].as_str().unwrap().to_owned();
    assert_eq!(tt["teammateTaskSectionId"], json!(c.ids.section));
    assert_eq!(tt["task"]["isNew"], json!(true));
    assert_eq!(tt["task"]["name"], json!(""));
    assert_eq!(tt["task"]["createdBy"], json!(c.ids.demo));
    assert_eq!(tt["task"]["assigneeId"], json!(c.ids.demo));
    assert_eq!(tt["task"]["taskParentId"], json!(c.ids.rich_task));
    assert_eq!(
        tt["task"]["taskFeeds"],
        json!([{ "isFirst": true, "teammateId": c.ids.demo }])
    );
    let ev = probe.received().await;
    assert_eq!(ev["teammateTaskCreated"]["id"], json!(tt_id));

    // Events for another teammate's subscription are not delivered.
    let other = c
        .schema
        .execute_stream(
            Request::new("subscription($t: ID!, $w: ID!) { teammateTaskUpdated(teammateId: $t, workspaceId: $w, requestId: \"listener\") { id } }")
                .variables(Variables::from_json(json!({ "t": c.ids.alex, "w": c.ids.ws })))
                .data(c.viewer()),
        );
    let other = tokio::spawn(async move {
        let mut other = other;
        tokio::time::timeout(Duration::from_millis(1500), other.next())
            .await
            .ok()
            .flatten()
    });

    let probe = c
        .probe(
            "subscription($teammateId: ID!, $workspaceId: ID!, $requestId: String!) { teammateTaskUpdated(teammateId: $teammateId, workspaceId: $workspaceId, requestId: $requestId) { id teammateTaskSectionId } }",
            sub_vars.clone(),
        )
        .await;
    let res = c
        .exec(
            "mutation($input: UpdateTeammateTaskInput!) { updateTeammateTask(input: $input) { id teammateTaskSectionId } }",
            json!({ "input": { "id": tt_id, "teammateTaskSectionId": c.ids.assigned_section, "workspaceId": c.ids.ws, "requestId": ACTOR } }),
        )
        .await;
    assert_eq!(
        res["updateTeammateTask"]["teammateTaskSectionId"],
        json!(c.ids.assigned_section)
    );
    let ev = probe.received().await;
    assert_eq!(
        ev["teammateTaskUpdated"]["teammateTaskSectionId"],
        json!(c.ids.assigned_section)
    );
    assert!(
        other.await.unwrap().is_none(),
        "event leaked to another teammate's subscription"
    );

    // tasksDueSoon: due from today to five days out (Asia/Tokyo days).
    sqlx::query("UPDATE tasks SET due_date = now() + interval '1 day' WHERE id = $1")
        .bind(&task_id)
        .execute(db)
        .await
        .unwrap();
    const DUE_SOON: &str = "query($w: ID!, $t: ID!) { tasksDueSoon(workspaceId: $w, teammateId: $t) { id taskId task { dueDate } } }";
    let res = c
        .exec(DUE_SOON, json!({ "w": c.ids.ws, "t": c.ids.demo }))
        .await;
    let due = res["tasksDueSoon"].as_array().unwrap();
    assert!(due.iter().any(|t| t["id"] == json!(tt_id)));
    sqlx::query("UPDATE tasks SET due_date = now() + interval '7 days' WHERE id = $1")
        .bind(&task_id)
        .execute(db)
        .await
        .unwrap();
    let res = c
        .exec(DUE_SOON, json!({ "w": c.ids.ws, "t": c.ids.demo }))
        .await;
    assert!(
        !res["tasksDueSoon"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["id"] == json!(tt_id))
    );

    let probe = c
        .probe(
            "subscription($teammateId: ID!, $workspaceId: ID!, $requestId: String!) { teammateTaskDeleted(teammateId: $teammateId, workspaceId: $workspaceId, requestId: $requestId) { id } }",
            sub_vars,
        )
        .await;
    let res = c
        .exec(
            "mutation($input: DeleteTeammateTaskInput!) { deleteTeammateTask(input: $input) { id taskId } }",
            json!({ "input": { "id": tt_id, "taskId": task_id, "teammateId": c.ids.demo, "workspaceId": c.ids.ws, "requestId": ACTOR } }),
        )
        .await;
    assert_eq!(res["deleteTeammateTask"]["id"], json!(tt_id));
    assert_eq!(
        count(
            db,
            "SELECT count(*) FROM teammate_tasks WHERE id = $1",
            &tt_id
        )
        .await,
        0
    );
    let ev = probe.received().await;
    assert_eq!(ev["teammateTaskDeleted"]["id"], json!(tt_id));

    c.t.drop().await;
}

// ---------------------------------------------------------------------------
// project_task
// ---------------------------------------------------------------------------

#[tokio::test]
async fn project_tasks() {
    let Some(c) = setup().await else { return };
    let db = &c.t.db;
    let ws = json!({ "workspaceId": c.ids.ws });

    let probe = c
        .probe(
            "subscription($workspaceId: ID!, $requestId: String!) { projectTaskCreated(workspaceId: $workspaceId, requestId: $requestId) { id } }",
            ws.clone(),
        )
        .await;
    let res = c
        .exec(
            "mutation($input: CreateProjectTaskInput!) { createProjectTask(input: $input) { id taskId projectId projectTaskSectionId task { isNew createdBy assigneeId taskFeeds { isFirst teammateId } } } }",
            json!({ "input": { "projectId": c.ids.project, "projectTaskSectionId": c.ids.project_section, "createdBy": c.ids.demo, "workspaceId": c.ids.ws, "requestId": ACTOR } }),
        )
        .await;
    let pt = &res["createProjectTask"];
    let pt_id = pt["id"].as_str().unwrap().to_owned();
    assert_eq!(pt["projectId"], json!(c.ids.project));
    assert_eq!(pt["task"]["isNew"], json!(true));
    assert_eq!(pt["task"]["createdBy"], json!(c.ids.demo));
    assert_eq!(pt["task"]["assigneeId"], json!(""));
    assert_eq!(
        pt["task"]["taskFeeds"],
        json!([{ "isFirst": true, "teammateId": c.ids.demo }])
    );
    assert_eq!(
        probe.received().await["projectTaskCreated"]["id"],
        json!(pt_id)
    );

    // createProjectTaskByTaskId: an existing task lands in the project's first section.
    let other_project = scalar(
        db,
        "SELECT p.id FROM projects p WHERE p.workspace_id = $1 AND p.id <> $2 \
           AND EXISTS (SELECT 1 FROM project_task_sections s WHERE s.project_id = p.id) ORDER BY p.id LIMIT 1",
        &[&c.ids.ws, &c.ids.project],
    )
    .await;
    let first_section = scalar(
        db,
        "SELECT id FROM project_task_sections WHERE project_id = $1 ORDER BY created_at, id LIMIT 1",
        &[&other_project],
    )
    .await;
    let probe = c
        .probe(
            "subscription($workspaceId: ID!, $requestId: String!) { projectTaskCreatedByTaskId(workspaceId: $workspaceId, requestId: $requestId) { id } }",
            ws.clone(),
        )
        .await;
    let res = c
        .exec(
            "mutation($input: CreateProjectTaskByTaskIDInput!) { createProjectTaskByTaskId(input: $input) { id taskId projectId projectTaskSectionId } }",
            json!({ "input": { "projectId": other_project, "taskId": c.ids.rich_task, "workspaceId": c.ids.ws, "requestId": ACTOR } }),
        )
        .await;
    let by = &res["createProjectTaskByTaskId"];
    assert_eq!(by["taskId"], json!(c.ids.rich_task));
    assert_eq!(by["projectTaskSectionId"], json!(first_section));
    assert_eq!(
        probe.received().await["projectTaskCreatedByTaskId"]["id"],
        by["id"]
    );

    // updateProjectTask: move to another section.
    let second_section = scalar(
        db,
        "SELECT id FROM project_task_sections WHERE project_id = $1 AND id <> $2 ORDER BY id LIMIT 1",
        &[&c.ids.project, &c.ids.project_section],
    )
    .await;
    let probe = c
        .probe(
            "subscription($workspaceId: ID!, $requestId: String!) { projectTaskUpdated(workspaceId: $workspaceId, requestId: $requestId) { id projectTaskSectionId } }",
            ws.clone(),
        )
        .await;
    let res = c
        .exec(
            "mutation($input: UpdateProjectTaskInput!) { updateProjectTask(input: $input) { id projectTaskSectionId } }",
            json!({ "input": { "id": pt_id, "projectTaskSectionId": second_section, "workspaceId": c.ids.ws, "requestId": ACTOR } }),
        )
        .await;
    assert_eq!(
        res["updateProjectTask"]["projectTaskSectionId"],
        json!(second_section)
    );
    assert_eq!(
        probe.received().await["projectTaskUpdated"]["projectTaskSectionId"],
        json!(second_section)
    );

    let probe = c
        .probe(
            "subscription($workspaceId: ID!, $requestId: String!) { projectTaskDeleted(workspaceId: $workspaceId, requestId: $requestId) { id } }",
            ws,
        )
        .await;
    let res = c
        .exec(
            "mutation($input: DeleteProjectTaskInput!) { deleteProjectTask(input: $input) { id } }",
            json!({ "input": { "id": pt_id, "workspaceId": c.ids.ws, "requestId": ACTOR } }),
        )
        .await;
    assert_eq!(res["deleteProjectTask"]["id"], json!(pt_id));
    assert_eq!(
        count(
            db,
            "SELECT count(*) FROM project_tasks WHERE id = $1",
            &pt_id
        )
        .await,
        0
    );
    assert_eq!(
        probe.received().await["projectTaskDeleted"]["id"],
        json!(pt_id)
    );

    c.t.drop().await;
}

// ---------------------------------------------------------------------------
// deleted_task
// ---------------------------------------------------------------------------

#[tokio::test]
async fn deleted_tasks() {
    let Some(c) = setup().await else { return };
    let db = &c.t.db;

    let probe = c
        .probe(
            "subscription($workspaceId: ID!, $requestId: String!) { deletedTaskCreated(workspaceId: $workspaceId, requestId: $requestId) { id taskId } }",
            json!({ "workspaceId": c.ids.ws }),
        )
        .await;
    let res = c
        .exec(
            "mutation($input: CreateDeletedTaskInput!) { createDeletedTask(input: $input) { id taskId workspaceId task { id } } }",
            json!({ "input": { "taskId": c.ids.rich_task, "workspaceId": c.ids.ws, "requestId": ACTOR } }),
        )
        .await;
    let d = &res["createDeletedTask"];
    let d_id = d["id"].as_str().unwrap().to_owned();
    assert_eq!(d["taskId"], json!(c.ids.rich_task));
    assert_eq!(d["workspaceId"], json!(c.ids.ws));
    assert_eq!(
        probe.received().await["deletedTaskCreated"]["id"],
        json!(d_id)
    );

    let other_task = scalar(
        db,
        "SELECT id FROM tasks WHERE id <> $1 ORDER BY id LIMIT 1",
        &[&c.ids.rich_task],
    )
    .await;
    let probe = c
        .probe(
            "subscription($id: ID!, $requestId: String!) { deletedTaskUpdated(id: $id, requestId: $requestId) { id taskId } }",
            json!({ "id": d_id }),
        )
        .await;
    let res = c
        .exec(
            "mutation($input: UpdateDeletedTaskInput!) { updateDeletedTask(input: $input) { id taskId } }",
            json!({ "input": { "id": d_id, "taskId": other_task, "requestId": ACTOR } }),
        )
        .await;
    assert_eq!(res["updateDeletedTask"]["taskId"], json!(other_task));
    assert_eq!(
        probe.received().await["deletedTaskUpdated"]["taskId"],
        json!(other_task)
    );

    let res = c
        .exec(
            "mutation($input: UndeleteDeletedTaskInput!) { undeleteDeletedTask(input: $input) { id taskId } }",
            json!({ "input": { "taskId": other_task, "requestId": ACTOR } }),
        )
        .await;
    assert_eq!(
        res["undeleteDeletedTask"],
        json!([{ "id": d_id, "taskId": other_task }])
    );
    assert_eq!(
        count(
            db,
            "SELECT count(*) FROM deleted_tasks WHERE task_id = $1",
            &other_task
        )
        .await,
        0
    );

    c.t.drop().await;
}

// ---------------------------------------------------------------------------
// The app's documents (tests/documents)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn app_documents() {
    let Some(c) = setup().await else { return };
    let ws = c.ids.ws.clone();
    let rq = ACTOR;
    let sub = documents::get;
    let mutation = documents::get;
    let ws_vars = json!({ "workspaceId": ws });

    let res = c
        .exec(
            &documents::get("tasks-due-soon"),
            json!({ "workspaceId": ws, "teammateId": c.ids.demo }),
        )
        .await;
    assert!(!res["tasksDueSoon"].as_array().unwrap().is_empty());

    let res = c
        .exec(
            &mutation("create-teammate-task"),
            json!({ "input": { "teammateId": c.ids.demo, "teammateTaskSectionId": c.ids.section, "workspaceId": ws, "requestId": rq } }),
        )
        .await;
    let tt_id = res["createTeammateTask"]["id"].as_str().unwrap().to_owned();
    let task_id = res["createTeammateTask"]["taskId"]
        .as_str()
        .unwrap()
        .to_owned();
    c.exec(
        &mutation("update-teammate-task"),
        json!({ "input": { "id": tt_id, "teammateTaskSectionId": c.ids.assigned_section, "workspaceId": ws, "requestId": rq } }),
    )
    .await;

    let probe = c.probe(&sub("task-updated"), ws_vars.clone()).await;
    c.exec(&mutation("update-task"), json!({ "input": { "id": task_id, "name": "From the front end", "isNew": false, "workspaceId": ws, "requestId": rq } }))
        .await;
    assert_eq!(
        probe.received().await["taskUpdated"]["name"],
        json!("From the front end")
    );

    let probe = c.probe(&sub("task-assigned"), ws_vars.clone()).await;
    c.exec(&mutation("assign-task"), json!({ "input": { "id": task_id, "assigneeId": c.ids.alex, "workspaceId": ws, "requestId": rq } }))
        .await;
    assert_eq!(
        probe.received().await["taskAssigned"]["teammateTask"]["teammateId"],
        json!(c.ids.alex)
    );

    let probe = c.probe(&sub("task-unassigned"), ws_vars.clone()).await;
    c.exec(
        &mutation("unassign-task"),
        json!({ "input": { "id": task_id, "workspaceId": ws, "requestId": rq } }),
    )
    .await;
    assert_eq!(
        probe.received().await["taskUnassigned"]["task"]["id"],
        json!(task_id)
    );

    let probe = c.probe(&sub("project-task-created"), ws_vars.clone()).await;
    let res = c
        .exec(
            &mutation("create-project-task"),
            json!({ "input": { "projectId": c.ids.project, "projectTaskSectionId": c.ids.project_section, "createdBy": c.ids.demo, "workspaceId": ws, "requestId": rq } }),
        )
        .await;
    let pt_id = res["createProjectTask"]["id"].clone();
    assert_eq!(probe.received().await["projectTaskCreated"]["id"], pt_id);

    let probe = c.probe(&sub("project-task-updated"), ws_vars.clone()).await;
    c.exec(&mutation("update-project-task"), json!({ "input": { "id": pt_id, "projectTaskSectionId": c.ids.project_section, "workspaceId": ws, "requestId": rq } }))
        .await;
    assert_eq!(probe.received().await["projectTaskUpdated"]["id"], pt_id);

    let probe = c.probe(&sub("project-task-deleted"), ws_vars.clone()).await;
    c.exec(
        &mutation("delete-project-task"),
        json!({ "input": { "id": pt_id, "workspaceId": ws, "requestId": rq } }),
    )
    .await;
    assert_eq!(probe.received().await["projectTaskDeleted"]["id"], pt_id);

    c.exec(
        &mutation("create-task"),
        json!({ "input": { "createdBy": c.ids.demo, "workspaceId": ws, "requestId": rq } }),
    )
    .await;

    let probe = c.probe(&sub("task-deleted"), ws_vars.clone()).await;
    c.exec(
        &mutation("delete-task"),
        json!({ "input": { "taskId": c.ids.rich_task, "workspaceId": ws, "requestId": rq } }),
    )
    .await;
    assert_eq!(
        probe.received().await["taskDeleted"]["deletedTask"]["taskId"],
        json!(c.ids.rich_task)
    );

    let probe = c.probe(&sub("task-undeleted"), ws_vars.clone()).await;
    c.exec(
        &mutation("undelete-task"),
        json!({ "input": { "taskId": c.ids.rich_task, "workspaceId": ws, "requestId": rq } }),
    )
    .await;
    assert!(probe.received().await["taskUndeleted"]["teammateTask"]["id"].is_string());

    let res = c
        .exec(
            &mutation("create-deleted-task"),
            json!({ "input": { "taskId": task_id, "workspaceId": ws, "requestId": rq } }),
        )
        .await;
    let d_id = res["createDeletedTask"]["id"].clone();
    c.exec(
        &mutation("update-deleted-task"),
        json!({ "input": { "id": d_id, "workspaceId": ws, "requestId": rq } }),
    )
    .await;
    let res = c
        .exec(
            &mutation("undelete-deleted-task"),
            json!({ "input": { "taskId": task_id, "requestId": rq } }),
        )
        .await;
    assert_eq!(res["undeleteDeletedTask"][0]["id"], d_id);

    // A fresh My Tasks row to remove with deleteTeammateTask.
    let res = c
        .exec(
            &mutation("create-teammate-task"),
            json!({ "input": { "teammateId": c.ids.demo, "teammateTaskSectionId": c.ids.section, "workspaceId": ws, "requestId": rq } }),
        )
        .await;
    let tt = &res["createTeammateTask"];
    c.exec(
        &mutation("delete-teammate-task"),
        json!({ "input": { "id": tt["id"], "taskId": tt["taskId"], "teammateId": c.ids.demo, "workspaceId": ws, "requestId": rq } }),
    )
    .await;

    c.t.drop().await;
}
