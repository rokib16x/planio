//! Sections and list settings, end to end through the GraphQL schema.
//!
//! Needs a Postgres server: set `PLANIO_TEST_DATABASE_URL` to a URL whose user
//! may create databases (e.g. `postgres://planio:planio@localhost:5433/postgres`).
//! Each test creates a `planio_sections_*` database, loads the demo seed and
//! drops the database at the end. Without the variable the tests are skipped.
//!
//! `app_documents` also runs the app's documents for these operations
//! (`tests/documents`).

mod documents;

use std::{
    collections::{BTreeMap, BTreeSet},
    future::Future,
    panic::AssertUnwindSafe,
    time::Duration,
};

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
            "planio_sections_{}",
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

/// Run a scenario against a fresh seeded database, dropping it even if the scenario panics.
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
    let workspace: String = sqlx::query_scalar(
        "SELECT workspace_id FROM workspace_teammates WHERE teammate_id = $1 ORDER BY id LIMIT 1",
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

impl Api {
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

    /// Execute and return `data`, failing on any GraphQL error.
    async fn exec(&self, query: &str, vars: Value) -> Value {
        let resp = self.try_exec(query, vars).await;
        assert!(resp.errors.is_empty(), "{query}\nerrors: {:?}", resp.errors);
        resp.data.into_json().unwrap()
    }

    /// Start a subscription and poll it once so it is registered on the bus.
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

    async fn scalar(&self, sql: &str, bind: &str) -> String {
        sqlx::query_scalar(sqlx::AssertSqlSafe(sql.to_owned()))
            .bind(bind)
            .fetch_one(&self.db)
            .await
            .unwrap()
    }

    async fn count(&self, sql: &str, bind: &str) -> i64 {
        sqlx::query_scalar(sqlx::AssertSqlSafe(sql.to_owned()))
            .bind(bind)
            .fetch_one(&self.db)
            .await
            .unwrap()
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

/// Two subscribers to one topic: `mine` uses the mutation's request id (its
/// own echo must be filtered), `other` a different one (must receive it).
struct Pair<S> {
    mine: S,
    other: S,
}

const MINE: &str = "req-mine";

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
    /// The `other` subscriber gets the event (returned), `mine` does not.
    async fn check(&mut self, field: &str) -> Value {
        let ev = next_event(&mut self.other).await;
        no_event(&mut self.mine).await;
        ev[field].clone()
    }
}

/// Every row of the given tables, as JSON (timestamps at full precision).
async fn snapshot(db: &Db, tables: &[&str]) -> BTreeMap<String, Vec<Value>> {
    let mut out = BTreeMap::new();
    for t in tables {
        let rows: Value = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
            r#"SELECT coalesce(jsonb_agg(to_jsonb(t) ORDER BY t.id), '[]'::jsonb) FROM "{t}" t"#
        )))
        .fetch_one(db)
        .await
        .unwrap();
        out.insert((*t).to_owned(), serde_json::from_value(rows).unwrap());
    }
    out
}

const TRASH_TABLES: &[&str] = &[
    "tasks",
    "teammate_tasks",
    "project_tasks",
    "task_activity_tasks",
    "workspace_activity_tasks",
    "deleted_tasks",
    "deleted_teammate_tasks",
    "deleted_project_tasks",
    "deleted_task_activity_tasks",
    "deleted_workspace_activity_tasks",
];

/// Replace every occurrence of `from` with `to` in a snapshot.
fn rename(
    snap: &BTreeMap<String, Vec<Value>>,
    from: &str,
    to: &str,
) -> BTreeMap<String, Vec<Value>> {
    serde_json::from_str(&serde_json::to_string(snap).unwrap().replace(from, to)).unwrap()
}

/// Drop `updated_at` from rows of `table` whose id is in `ids`.
/// Drop `updated_at` and `position` of the given rows, after checking that
/// they keep their relative order (`position`): moving tasks to the kept
/// section and back renumbers them at the end of each section, in order.
fn without_updated_at(
    snap: &mut BTreeMap<String, Vec<Value>>,
    table: &str,
    ids: &BTreeSet<String>,
) -> Vec<String> {
    let rows = snap.get_mut(table).unwrap();
    let mut order: Vec<(f64, String)> = rows
        .iter()
        .filter(|r| ids.contains(r["id"].as_str().unwrap()))
        .map(|r| {
            (
                r["position"].as_f64().unwrap(),
                r["created_at"].as_str().unwrap().to_owned() + r["id"].as_str().unwrap(),
            )
        })
        .collect();
    order.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    for row in rows.iter_mut() {
        if ids.contains(row["id"].as_str().unwrap()) {
            let o = row.as_object_mut().unwrap();
            o.remove("updated_at");
            o.remove("position");
        }
    }
    order.into_iter().map(|(_, k)| k).collect()
}

fn str_ids(v: &Value) -> Vec<String> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_str().unwrap().to_owned())
        .collect()
}

// ---- teammate task sections -------------------------------------------------

const TTS_FIELDS: &str = "id name assigned teammateId workspaceId createdAt updatedAt";

fn tts_sub(field: &str, selection: &str) -> String {
    format!(
        "subscription($teammateId: ID!, $workspaceId: ID!, $requestId: String!) {{ \
           {field}(teammateId: $teammateId, workspaceId: $workspaceId, requestId: $requestId) {{ {selection} }} }}"
    )
}

#[tokio::test]
async fn teammate_task_sections() {
    with_db(|api| async move {
        let tm = api.viewer.clone();
        let ws = api.workspace.clone();
        let sub_vars = json!({ "teammateId": tm, "workspaceId": ws });

        // create
        let mut created = pair(&api, &tts_sub("teammateTaskSectionCreated", "id name"), sub_vars.clone()).await;
        let d = api
            .exec(
                &format!("mutation($input: CreateTeammateTaskSectionInput!) {{ createTeammateTaskSection(input: $input) {{ {TTS_FIELDS} }} }}"),
                json!({ "input": { "teammateId": tm, "workspaceId": ws, "requestId": MINE } }),
            )
            .await;
        let new = d["createTeammateTaskSection"].clone();
        assert_eq!(new["name"], "");
        assert_eq!(new["assigned"], false);
        assert_eq!(created.check("teammateTaskSectionCreated").await["id"], new["id"]);
        let new_id = new["id"].as_str().unwrap().to_owned();

        // update
        let mut updated = pair(&api, &tts_sub("teammateTaskSectionUpdated", "id name"), sub_vars.clone()).await;
        let d = api
            .exec(
                "mutation($input: UpdateTeammateTaskSectionInput!) { updateTeammateTaskSection(input: $input) { id name } }",
                json!({ "input": { "id": new_id, "workspaceId": ws, "name": "Later", "requestId": MINE } }),
            )
            .await;
        assert_eq!(d["updateTeammateTaskSection"]["name"], "Later");
        assert_eq!(updated.check("teammateTaskSectionUpdated").await["name"], "Later");

        // delete (empty section)
        let mut deleted = pair(&api, &tts_sub("teammateTaskSectionDeleted", "id"), sub_vars.clone()).await;
        let d = api
            .exec(
                "mutation($input: DeleteTeammateTaskSectionInput!) { deleteTeammateTaskSection(input: $input) { id name } }",
                json!({ "input": { "id": new_id, "workspaceId": ws, "requestId": MINE } }),
            )
            .await;
        assert_eq!(d["deleteTeammateTaskSection"]["id"], json!(new_id));
        assert_eq!(deleted.check("teammateTaskSectionDeleted").await["id"], json!(new_id));
        assert_eq!(api.count("SELECT count(*) FROM teammate_task_sections WHERE id = $1", &new_id).await, 0);

        // A section with tasks: "Today", plus some tasks that have activity rows
        // so the trash round trip covers every table.
        let today = api
            .scalar(
                "SELECT id FROM teammate_task_sections WHERE teammate_id = $1 AND NOT assigned ORDER BY id LIMIT 1",
                &tm,
            )
            .await;
        sqlx::query(
            "UPDATE teammate_tasks SET teammate_task_section_id = $1 WHERE id IN ( \
               SELECT tt.id FROM teammate_tasks tt WHERE tt.teammate_id = $2 AND tt.teammate_task_section_id <> $1 \
               AND EXISTS (SELECT 1 FROM workspace_activity_tasks w WHERE w.task_id = tt.task_id) ORDER BY tt.id LIMIT 2)",
        )
        .bind(&today)
        .bind(&tm)
        .execute(&api.db)
        .await
        .unwrap();
        let today_row: Value = sqlx::query_scalar("SELECT to_jsonb(s) FROM teammate_task_sections s WHERE id = $1")
            .bind(&today)
            .fetch_one(&api.db)
            .await
            .unwrap();
        let n_tasks = api.count("SELECT count(*) FROM teammate_tasks WHERE teammate_task_section_id = $1", &today).await;
        assert!(n_tasks >= 3, "seed should give Today some tasks");

        // a non-member cannot touch it
        let stranger = Api { viewer: "0AC00000000000000000000000000".into(), ..api.clone() };
        let resp = stranger
            .try_exec(
                "mutation($input: DeleteTeammateTaskSectionAndDeleteTasksInput!) { deleteTeammateTaskSectionAndDeleteTasks(input: $input) { taskIds } }",
                json!({ "input": { "id": today, "workspaceId": ws, "requestId": "x" } }),
            )
            .await;
        assert_eq!(resp.errors[0].extensions.as_ref().unwrap().get("code"), Some(&async_graphql::Value::from("FORBIDDEN")));

        // delete and delete tasks -> undelete and delete tasks: every row comes back
        let before = snapshot(&api.db, TRASH_TABLES).await;
        let mut del_del = pair(
            &api,
            &tts_sub("teammateTaskSectionDeletedAndDeleteTasks", "teammateTaskSection { id } teammateTaskIds taskIds"),
            sub_vars.clone(),
        )
        .await;
        let d = api
            .exec(
                &format!(
                    "mutation($input: DeleteTeammateTaskSectionAndDeleteTasksInput!) {{ \
                       deleteTeammateTaskSectionAndDeleteTasks(input: $input) {{ teammateTaskSection {{ {TTS_FIELDS} }} teammateTaskIds taskIds }} }}"
                ),
                json!({ "input": { "id": today, "workspaceId": ws, "requestId": MINE } }),
            )
            .await;
        let p = &d["deleteTeammateTaskSectionAndDeleteTasks"];
        assert_eq!(p["teammateTaskIds"].as_array().unwrap().len() as i64, n_tasks);
        let task_ids = str_ids(&p["taskIds"]);
        assert_eq!(del_del.check("teammateTaskSectionDeletedAndDeleteTasks").await["taskIds"], p["taskIds"]);
        let mid = snapshot(&api.db, TRASH_TABLES).await;
        assert_eq!(mid["deleted_tasks"].len(), task_ids.len());
        assert_eq!(mid["deleted_teammate_tasks"].len() as i64, n_tasks);
        assert!(!mid["deleted_project_tasks"].is_empty());
        assert!(!mid["deleted_workspace_activity_tasks"].is_empty());
        assert!(!mid["deleted_task_activity_tasks"].is_empty());
        assert_eq!(api.count("SELECT count(*) FROM teammate_task_sections WHERE id = $1", &today).await, 0);

        let section = &p["teammateTaskSection"];
        let mut undel_del = pair(
            &api,
            &tts_sub("teammateTaskSectionUndeletedAndDeleteTasks", "teammateTaskSection { id } teammateTasks { id }"),
            sub_vars.clone(),
        )
        .await;
        let d = api
            .exec(
                &format!(
                    "mutation($input: UndeleteTeammateTaskSectionAndDeleteTasksInput!) {{ \
                       undeleteTeammateTaskSectionAndDeleteTasks(input: $input) {{ \
                         teammateTaskSection {{ {TTS_FIELDS} teammateTasks {{ id }} }} teammateTasks {{ id teammateTaskSectionId }} }} }}"
                ),
                json!({ "input": {
                    "name": section["name"], "createdAt": section["createdAt"], "updatedAt": section["updatedAt"],
                    "teammateId": tm, "workspaceId": ws,
                    "deletedTeammateTaskIds": p["teammateTaskIds"], "deletedTaskIds": p["taskIds"], "requestId": MINE,
                } }),
            )
            .await;
        let u = &d["undeleteTeammateTaskSectionAndDeleteTasks"];
        let restored_id = u["teammateTaskSection"]["id"].as_str().unwrap().to_owned();
        assert_eq!(u["teammateTasks"].as_array().unwrap().len() as i64, n_tasks);
        assert_eq!(u["teammateTaskSection"]["teammateTasks"].as_array().unwrap().len() as i64, n_tasks);
        assert_eq!(
            undel_del.check("teammateTaskSectionUndeletedAndDeleteTasks").await["teammateTaskSection"]["id"],
            json!(restored_id)
        );
        // The section is recreated (new id, same fields; the API's dates have
        // whole seconds); every other row is restored exactly.
        let after = snapshot(&api.db, TRASH_TABLES).await;
        assert_eq!(rename(&after, &restored_id, &today), before);
        let restored_row: Value = sqlx::query_scalar(
            "SELECT to_jsonb(s) - 'id' FROM (SELECT id, name, assigned, teammate_id, workspace_id, \
               date_trunc('second', created_at) AS c, date_trunc('second', updated_at) AS u \
             FROM teammate_task_sections WHERE id = $1) s",
        )
        .bind(&restored_id)
        .fetch_one(&api.db)
        .await
        .unwrap();
        assert_eq!(restored_row["name"], today_row["name"]);
        assert_eq!(restored_row["assigned"], today_row["assigned"]);
        assert_eq!(restored_row["teammate_id"], today_row["teammate_id"]);
        let secs = |v: &Value| v.as_str().unwrap()[..19].to_owned();
        assert_eq!(secs(&restored_row["c"]), secs(&today_row["created_at"]));
        assert_eq!(secs(&restored_row["u"]), secs(&today_row["updated_at"]));
        let today = restored_id;

        // delete and keep tasks -> undelete and keep tasks
        let assigned = api
            .scalar("SELECT id FROM teammate_task_sections WHERE teammate_id = $1 AND assigned", &tm)
            .await;
        let before = snapshot(&api.db, &["teammate_tasks", "project_tasks"]).await;
        let mut del_keep = pair(
            &api,
            &tts_sub("teammateTaskSectionDeletedAndKeepTasks", "teammateTaskSection { id } keptTeammateTaskSection { id } teammateTaskIds"),
            sub_vars.clone(),
        )
        .await;
        let d = api
            .exec(
                &format!(
                    "mutation($input: DeleteTeammateTaskSectionAndKeepTasksInput!) {{ \
                       deleteTeammateTaskSectionAndKeepTasks(input: $input) {{ teammateTaskSection {{ {TTS_FIELDS} }} \
                         keptTeammateTaskSection {{ id }} teammateTaskIds }} }}"
                ),
                json!({ "input": { "id": today, "workspaceId": ws, "requestId": MINE } }),
            )
            .await;
        let p = &d["deleteTeammateTaskSectionAndKeepTasks"];
        assert_eq!(p["keptTeammateTaskSection"]["id"], json!(assigned));
        let kept = str_ids(&p["teammateTaskIds"]);
        assert_eq!(kept.len() as i64, n_tasks);
        assert_eq!(del_keep.check("teammateTaskSectionDeletedAndKeepTasks").await["teammateTaskIds"], p["teammateTaskIds"]);
        assert_eq!(
            api.count("SELECT count(*) FROM teammate_tasks WHERE teammate_task_section_id = $1", &assigned).await,
            api.count("SELECT count(*) FROM teammate_tasks WHERE teammate_id = $1", &tm).await
        );

        let section = &p["teammateTaskSection"];
        let mut undel_keep = pair(
            &api,
            &tts_sub("teammateTaskSectionUndeletedAndKeepTasks", "teammateTaskSection { id } teammateTaskIds"),
            sub_vars.clone(),
        )
        .await;
        let d = api
            .exec(
                "mutation($input: UndeleteTeammateTaskSectionAndKeepTasksInput!) { \
                   undeleteTeammateTaskSectionAndKeepTasks(input: $input) { teammateTaskSection { id name } teammateTaskIds } }",
                json!({ "input": {
                    "name": section["name"], "createdAt": section["createdAt"], "updatedAt": section["updatedAt"],
                    "teammateId": tm, "keptTeammateTaskIds": p["teammateTaskIds"], "workspaceId": ws, "requestId": MINE,
                } }),
            )
            .await;
        let u = &d["undeleteTeammateTaskSectionAndKeepTasks"];
        let restored_id = u["teammateTaskSection"]["id"].as_str().unwrap().to_owned();
        assert_eq!(u["teammateTaskIds"], p["teammateTaskIds"]);
        assert_eq!(undel_keep.check("teammateTaskSectionUndeletedAndKeepTasks").await["teammateTaskIds"], p["teammateTaskIds"]);
        // Moving the kept tasks back bumps their `updated_at` and renumbers
        // `position` (same order); everything else is restored.
        let kept: BTreeSet<String> = kept.into_iter().collect();
        let mut after = rename(&snapshot(&api.db, &["teammate_tasks", "project_tasks"]).await, &restored_id, &today);
        let mut before = before;
        let order_after = without_updated_at(&mut after, "teammate_tasks", &kept);
        let order_before = without_updated_at(&mut before, "teammate_tasks", &kept);
        assert_eq!(order_after, order_before, "kept tasks keep their order");
        assert_eq!(after, before);

        // deleting a section that still has tasks is rejected, and the default section is protected
        let resp = api
            .try_exec(
                "mutation($input: DeleteTeammateTaskSectionInput!) { deleteTeammateTaskSection(input: $input) { id } }",
                json!({ "input": { "id": restored_id, "workspaceId": ws, "requestId": MINE } }),
            )
            .await;
        assert!(!resp.errors.is_empty());
        let resp = api
            .try_exec(
                "mutation($input: DeleteTeammateTaskSectionAndKeepTasksInput!) { deleteTeammateTaskSectionAndKeepTasks(input: $input) { teammateTaskIds } }",
                json!({ "input": { "id": assigned, "workspaceId": ws, "requestId": MINE } }),
            )
            .await;
        assert!(!resp.errors.is_empty());
    })
    .await;
}

// ---- project task sections --------------------------------------------------

const PTS_FIELDS: &str = "id name projectId createdAt updatedAt";

fn pts_sub(field: &str, selection: &str) -> String {
    format!(
        "subscription($workspaceId: ID!, $requestId: String!) {{ \
           {field}(workspaceId: $workspaceId, requestId: $requestId) {{ {selection} }} }}"
    )
}

#[tokio::test]
async fn project_task_sections() {
    with_db(|api| async move {
        let ws = api.workspace.clone();
        let sub_vars = json!({ "workspaceId": ws });
        // The section whose tasks have the most join rows elsewhere.
        let section_id = api
            .scalar(
                "SELECT s.id FROM project_task_sections s JOIN projects p ON p.id = s.project_id \
                 WHERE p.workspace_id = $1 ORDER BY \
                   (SELECT count(*) FROM project_tasks pt JOIN teammate_tasks tt ON tt.task_id = pt.task_id \
                     WHERE pt.project_task_section_id = s.id) + \
                   (SELECT count(*) FROM project_tasks pt JOIN task_activity_tasks a ON a.task_id = pt.task_id \
                     WHERE pt.project_task_section_id = s.id) DESC, s.id LIMIT 1",
                &ws,
            )
            .await;
        let project_id = api.scalar("SELECT project_id FROM project_task_sections WHERE id = $1", &section_id).await;
        let n_tasks = api.count("SELECT count(*) FROM project_tasks WHERE project_task_section_id = $1", &section_id).await;
        assert!(n_tasks > 0);

        // projectTaskSectionsByTaskId
        let task_id = api.scalar("SELECT task_id FROM project_tasks WHERE project_task_section_id = $1 LIMIT 1", &section_id).await;
        let d = api
            .exec(
                "query($taskId: ID!, $where: ProjectTaskSectionWhereInput) { projectTaskSectionsByTaskId(taskId: $taskId, where: $where) { id projectId } }",
                json!({ "taskId": task_id }),
            )
            .await;
        let all = d["projectTaskSectionsByTaskId"].as_array().unwrap();
        assert_eq!(all.len() as i64, api.count("SELECT count(*) FROM project_task_sections WHERE project_id = $1", &project_id).await);
        assert!(all.iter().all(|s| s["projectId"] == json!(project_id)));
        let d = api
            .exec(
                "query($taskId: ID!, $where: ProjectTaskSectionWhereInput) { projectTaskSectionsByTaskId(taskId: $taskId, where: $where) { id } }",
                json!({ "taskId": task_id, "where": { "id": section_id } }),
            )
            .await;
        assert_eq!(d["projectTaskSectionsByTaskId"], json!([{ "id": section_id }]));

        // create / update / delete
        let mut created = pair(&api, &pts_sub("projectTaskSectionCreated", "id"), sub_vars.clone()).await;
        let d = api
            .exec(
                &format!("mutation($input: CreateProjectTaskSectionInput!) {{ createProjectTaskSection(input: $input) {{ {PTS_FIELDS} }} }}"),
                json!({ "input": { "projectId": project_id, "workspaceId": ws, "requestId": MINE } }),
            )
            .await;
        let new_id = d["createProjectTaskSection"]["id"].as_str().unwrap().to_owned();
        assert_eq!(d["createProjectTaskSection"]["name"], "");
        assert_eq!(created.check("projectTaskSectionCreated").await["id"], json!(new_id));

        let mut updated = pair(&api, &pts_sub("projectTaskSectionUpdated", "id name"), sub_vars.clone()).await;
        let d = api
            .exec(
                "mutation($input: UpdateProjectTaskSectionInput!) { updateProjectTaskSection(input: $input) { id name } }",
                json!({ "input": { "id": new_id, "name": "QA", "workspaceId": ws, "requestId": MINE } }),
            )
            .await;
        assert_eq!(d["updateProjectTaskSection"]["name"], "QA");
        assert_eq!(updated.check("projectTaskSectionUpdated").await["name"], "QA");

        let mut deleted = pair(&api, &pts_sub("projectTaskSectionDeleted", "id"), sub_vars.clone()).await;
        api.exec(
            "mutation($input: DeleteProjectTaskSectionInput!) { deleteProjectTaskSection(input: $input) { id } }",
            json!({ "input": { "id": new_id, "workspaceId": ws, "requestId": MINE } }),
        )
        .await;
        assert_eq!(deleted.check("projectTaskSectionDeleted").await["id"], json!(new_id));

        // delete and delete tasks -> undelete and delete tasks
        let before = snapshot(&api.db, TRASH_TABLES).await;
        let mut del_del = pair(
            &api,
            &pts_sub("projectTaskSectionDeletedAndDeleteTasks", "projectTaskSection { id } projectTaskIds taskIds"),
            sub_vars.clone(),
        )
        .await;
        let d = api
            .exec(
                &format!(
                    "mutation($input: DeleteProjectTaskSectionAndDeleteTasksInput!) {{ \
                       deleteProjectTaskSectionAndDeleteTasks(input: $input) {{ projectTaskSection {{ {PTS_FIELDS} }} projectTaskIds taskIds }} }}"
                ),
                json!({ "input": { "id": section_id, "workspaceId": ws, "requestId": MINE } }),
            )
            .await;
        let p = &d["deleteProjectTaskSectionAndDeleteTasks"];
        assert_eq!(p["projectTaskIds"].as_array().unwrap().len() as i64, n_tasks);
        assert_eq!(del_del.check("projectTaskSectionDeletedAndDeleteTasks").await["taskIds"], p["taskIds"]);
        let mid = snapshot(&api.db, TRASH_TABLES).await;
        assert_eq!(mid["deleted_project_tasks"].len() as i64, n_tasks);
        assert!(!mid["deleted_teammate_tasks"].is_empty());
        assert!(!mid["deleted_task_activity_tasks"].is_empty() || !mid["deleted_workspace_activity_tasks"].is_empty());

        let section = &p["projectTaskSection"];
        let mut undel_del = pair(
            &api,
            &pts_sub("projectTaskSectionUndeletedAndDeleteTasks", "projectTaskSection { id } projectTasks { id }"),
            sub_vars.clone(),
        )
        .await;
        let d = api
            .exec(
                "mutation($input: UndeleteProjectTaskSectionAndDeleteTasksInput!) { \
                   undeleteProjectTaskSectionAndDeleteTasks(input: $input) { \
                     projectTaskSection { id name projectTasks { id } } projectTasks { id projectTaskSectionId } } }",
                json!({ "input": {
                    "name": section["name"], "createdAt": section["createdAt"], "updatedAt": section["updatedAt"],
                    "projectId": project_id, "deletedProjectTaskIds": p["projectTaskIds"], "deletedTaskIds": p["taskIds"],
                    "workspaceId": ws, "requestId": MINE,
                } }),
            )
            .await;
        let u = &d["undeleteProjectTaskSectionAndDeleteTasks"];
        let restored_id = u["projectTaskSection"]["id"].as_str().unwrap().to_owned();
        assert_eq!(u["projectTasks"].as_array().unwrap().len() as i64, n_tasks);
        assert_eq!(u["projectTaskSection"]["name"], section["name"]);
        assert_eq!(
            undel_del.check("projectTaskSectionUndeletedAndDeleteTasks").await["projectTaskSection"]["id"],
            json!(restored_id)
        );
        let after = snapshot(&api.db, TRASH_TABLES).await;
        assert_eq!(rename(&after, &restored_id, &section_id), before);
        let section_id = restored_id;

        // delete and keep tasks -> undelete and keep tasks
        let before = snapshot(&api.db, &["teammate_tasks", "project_tasks"]).await;
        let mut del_keep = pair(
            &api,
            &pts_sub("projectTaskSectionDeletedAndKeepTasks", "projectTaskSection { id } keptProjectTaskSection { id } projectTaskIds"),
            sub_vars.clone(),
        )
        .await;
        let d = api
            .exec(
                &format!(
                    "mutation($input: DeleteProjectTaskSectionAndKeepTasksInput!) {{ \
                       deleteProjectTaskSectionAndKeepTasks(input: $input) {{ projectTaskSection {{ {PTS_FIELDS} }} \
                         keptProjectTaskSection {{ id projectId }} projectTaskIds }} }}"
                ),
                json!({ "input": { "id": section_id, "workspaceId": ws, "requestId": MINE } }),
            )
            .await;
        let p = &d["deleteProjectTaskSectionAndKeepTasks"];
        let kept_section = p["keptProjectTaskSection"]["id"].as_str().unwrap().to_owned();
        assert_ne!(kept_section, section_id);
        assert_eq!(p["keptProjectTaskSection"]["projectId"], json!(project_id));
        let kept = str_ids(&p["projectTaskIds"]);
        assert_eq!(kept.len() as i64, n_tasks);
        assert_eq!(del_keep.check("projectTaskSectionDeletedAndKeepTasks").await["projectTaskIds"], p["projectTaskIds"]);

        let section = &p["projectTaskSection"];
        let mut undel_keep = pair(
            &api,
            &pts_sub("projectTaskSectionUndeletedAndKeepTasks", "projectTaskSection { id } projectTaskIds"),
            sub_vars.clone(),
        )
        .await;
        let d = api
            .exec(
                "mutation($input: UndeleteProjectTaskSectionAndKeepTasksInput!) { \
                   undeleteProjectTaskSectionAndKeepTasks(input: $input) { projectTaskSection { id } projectTaskIds } }",
                json!({ "input": {
                    "name": section["name"], "createdAt": section["createdAt"], "updatedAt": section["updatedAt"],
                    "projectId": project_id, "keptProjectTaskIds": p["projectTaskIds"], "workspaceId": ws, "requestId": MINE,
                } }),
            )
            .await;
        let u = &d["undeleteProjectTaskSectionAndKeepTasks"];
        let restored_id = u["projectTaskSection"]["id"].as_str().unwrap().to_owned();
        assert_eq!(undel_keep.check("projectTaskSectionUndeletedAndKeepTasks").await["projectTaskIds"], p["projectTaskIds"]);
        let kept: BTreeSet<String> = kept.into_iter().collect();
        let mut after = rename(&snapshot(&api.db, &["teammate_tasks", "project_tasks"]).await, &restored_id, &section_id);
        let mut before = before;
        let order_after = without_updated_at(&mut after, "project_tasks", &kept);
        let order_before = without_updated_at(&mut before, "project_tasks", &kept);
        assert_eq!(order_after, order_before, "kept tasks keep their order");
        assert_eq!(after, before);
    })
    .await;
}

// ---- task sections, columns, list statuses, tab status -----------------------

fn by_id_sub(field: &str, selection: &str) -> String {
    format!(
        "subscription($id: ID!, $requestId: String!) {{ {field}(id: $id, requestId: $requestId) {{ {selection} }} }}"
    )
}

#[tokio::test]
async fn list_settings() {
    with_db(|api| async move {
        let tm = api.viewer.clone();
        let ws = api.workspace.clone();

        // task sections
        let d = api
            .exec(
                "mutation($input: CreateTaskSectionInput!) { createTaskSection(input: $input) { id name createdAt updatedAt } }",
                json!({ "input": { "name": "Inbox", "requestId": MINE } }),
            )
            .await;
        let id = d["createTaskSection"]["id"].as_str().unwrap().to_owned();
        let mut sub = pair(&api, &by_id_sub("taskSectionUpdated", "id name"), json!({ "id": id })).await;
        let d = api
            .exec(
                "mutation($input: UpdateTaskSectionInput!) { updateTaskSection(input: $input) { id name } }",
                json!({ "input": { "id": id, "name": "Triage", "requestId": MINE } }),
            )
            .await;
        assert_eq!(d["updateTaskSection"]["name"], "Triage");
        assert_eq!(sub.check("taskSectionUpdated").await["name"], "Triage");

        // teammate task columns
        let task_column = api.scalar("SELECT id FROM task_columns WHERE $1 <> '' ORDER BY id LIMIT 1", "x").await;
        let d = api
            .exec(
                "mutation($input: CreateTeammateTaskColumnInput!) { createTeammateTaskColumn(input: $input) { id teammateId taskColumnId width disabled customizable order } }",
                json!({ "input": { "taskColumnId": task_column, "teammateId": tm, "width": "120px", "disabled": false, "customizable": true, "order": 9, "requestId": MINE } }),
            )
            .await;
        assert_eq!(d["createTeammateTaskColumn"]["width"], "120px");
        assert_eq!(d["createTeammateTaskColumn"]["order"], 9);
        let new_col = d["createTeammateTaskColumn"]["id"].as_str().unwrap().to_owned();
        assert_eq!(api.scalar("SELECT workspace_id FROM teammate_task_columns WHERE id = $1", &new_col).await, ws);

        let mut sub = pair(&api, &by_id_sub("teammateTaskColumnUpdated", "id width disabled"), json!({ "id": new_col })).await;
        let d = api
            .exec(
                "mutation($input: UpdateTeammateTaskColumnInput!) { updateTeammateTaskColumn(input: $input) { id width disabled customizable order } }",
                json!({ "input": { "id": new_col, "width": "200px", "disabled": true, "requestId": MINE } }),
            )
            .await;
        assert_eq!(d["updateTeammateTaskColumn"], json!({ "id": new_col, "width": "200px", "disabled": true, "customizable": true, "order": 9 }));
        assert_eq!(sub.check("teammateTaskColumnUpdated").await["width"], "200px");

        // reorder: the given order becomes 0..n
        let cols: Vec<String> = sqlx::query_scalar(
            r#"SELECT id FROM teammate_task_columns WHERE teammate_id = $1 AND workspace_id = $2 ORDER BY "order" DESC, id"#,
        )
        .bind(&tm)
        .bind(&ws)
        .fetch_all(&api.db)
        .await
        .unwrap();
        assert!(cols.len() >= 3);
        let d = api
            .exec(
                "mutation($input: UpdateTeammateTaskColumnOrderInput!) { updateTeammateTaskColumnOrder(input: $input) { id order } }",
                json!({ "input": { "ids": cols } }),
            )
            .await;
        let expected: Vec<Value> = cols.iter().enumerate().map(|(i, id)| json!({ "id": id, "order": i })).collect();
        assert_eq!(d["updateTeammateTaskColumnOrder"], json!(expected));
        let stored: Vec<String> = sqlx::query_scalar(
            r#"SELECT id FROM teammate_task_columns WHERE teammate_id = $1 AND workspace_id = $2 ORDER BY "order", id"#,
        )
        .bind(&tm)
        .bind(&ws)
        .fetch_all(&api.db)
        .await
        .unwrap();
        assert_eq!(stored, cols);
        assert!(!api.try_exec(
            "mutation($input: UpdateTeammateTaskColumnOrderInput!) { updateTeammateTaskColumnOrder(input: $input) { id } }",
            json!({ "input": { "ids": [] } }),
        ).await.errors.is_empty());

        // teammate task list status
        let completed = api.scalar("SELECT id FROM task_list_completed_status WHERE status_code = $1", "INCOMPLETE").await;
        let sort = api.scalar("SELECT id FROM task_list_sort_status WHERE status_code = $1", "NONE").await;
        let d = api
            .exec(
                "mutation($input: CreateTeammateTaskListStatusInput!) { createTeammateTaskListStatus(input: $input) { id workspaceId teammateId taskListCompletedStatusId taskListSortStatusId } }",
                json!({ "input": { "workspaceId": ws, "teammateId": tm, "taskListCompletedStatusId": completed, "taskListSortStatusId": sort, "requestId": MINE } }),
            )
            .await;
        assert_eq!(d["createTeammateTaskListStatus"]["taskListSortStatusId"], json!(sort));
        let status = api
            .scalar("SELECT id FROM teammate_task_list_status WHERE teammate_id = $1 ORDER BY created_at, id LIMIT 1", &tm)
            .await;
        let mut sub = pair(
            &api,
            &by_id_sub("teammateTaskListStatusUpdated", "id taskListSortStatus { statusCode } taskListCompletedStatus { statusCode }"),
            json!({ "id": status }),
        )
        .await;
        let d = api
            .exec(
                "mutation($input: UpdateTeammateTaskListStatusInput!) { updateTeammateTaskListStatus(input: $input) { id taskListSortStatus { statusCode } taskListCompletedStatus { statusCode } } }",
                json!({ "input": { "id": status, "taskListSortStatusCode": "DUE_DATE", "taskListCompletedStatusCode": "ALL", "workspaceId": ws, "requestId": MINE } }),
            )
            .await;
        assert_eq!(d["updateTeammateTaskListStatus"]["taskListSortStatus"]["statusCode"], "DUE_DATE");
        assert_eq!(d["updateTeammateTaskListStatus"]["taskListCompletedStatus"]["statusCode"], "ALL");
        assert_eq!(sub.check("teammateTaskListStatusUpdated").await["taskListSortStatus"]["statusCode"], "DUE_DATE");

        // teammate task tab status
        let d = api
            .exec(
                "mutation($input: CreateTeammateTaskTabStatusInput!) { createTeammateTaskTabStatus(input: $input) { id statusCode } }",
                json!({ "input": { "workspaceId": ws, "teammateId": tm, "requestId": MINE } }),
            )
            .await;
        assert_eq!(d["createTeammateTaskTabStatus"]["statusCode"], "LIST");
        let tab = api
            .scalar("SELECT id FROM teammate_task_tab_status WHERE teammate_id = $1 ORDER BY created_at, id LIMIT 1", &tm)
            .await;
        let mut sub = pair(&api, &by_id_sub("teammateTaskTabStatusUpdated", "id statusCode"), json!({ "id": tab })).await;
        let d = api
            .exec(
                "mutation($input: UpdateTeammateTaskTabStatusInput!) { updateTeammateTaskTabStatus(input: $input) { id statusCode } }",
                json!({ "input": { "id": tab, "statusCode": "BOARD", "requestId": MINE } }),
            )
            .await;
        assert_eq!(d["updateTeammateTaskTabStatus"]["statusCode"], "BOARD");
        assert_eq!(sub.check("teammateTaskTabStatusUpdated").await["statusCode"], "BOARD");

        // project task columns
        let project = api.scalar("SELECT id FROM projects WHERE workspace_id = $1 ORDER BY id LIMIT 1", &ws).await;
        let d = api
            .exec(
                "mutation($input: CreateProjectTaskColumnInput!) { createProjectTaskColumn(input: $input) { id projectId width order } }",
                json!({ "input": { "taskColumnId": task_column, "projectId": project, "width": "90px", "disabled": false, "customizable": false, "order": 7, "requestId": MINE } }),
            )
            .await;
        let pcol = d["createProjectTaskColumn"]["id"].as_str().unwrap().to_owned();
        assert_eq!(d["createProjectTaskColumn"]["projectId"], json!(project));
        let mut sub = pair(&api, &by_id_sub("projectTaskColumnUpdated", "id order"), json!({ "id": pcol })).await;
        let d = api
            .exec(
                "mutation($input: UpdateProjectTaskColumnInput!) { updateProjectTaskColumn(input: $input) { id width order } }",
                json!({ "input": { "id": pcol, "order": 3, "requestId": MINE } }),
            )
            .await;
        assert_eq!(d["updateProjectTaskColumn"], json!({ "id": pcol, "width": "90px", "order": 3 }));
        assert_eq!(sub.check("projectTaskColumnUpdated").await["order"], 3);

        // project task list status
        let d = api
            .exec(
                "mutation($input: CreateProjectTaskListStatusInput!) { createProjectTaskListStatus(input: $input) { id projectId } }",
                json!({ "input": { "projectId": project, "taskListCompletedStatusId": completed, "taskListSortStatusId": sort, "requestId": MINE } }),
            )
            .await;
        let pls = d["createProjectTaskListStatus"]["id"].as_str().unwrap().to_owned();
        let due = api.scalar("SELECT id FROM task_list_sort_status WHERE status_code = $1", "DUE_DATE").await;
        let mut sub = pair(&api, &by_id_sub("projectTaskListStatusUpdated", "id taskListSortStatusId"), json!({ "id": pls })).await;
        let d = api
            .exec(
                "mutation($input: UpdateProjectTaskListStatusInput!) { updateProjectTaskListStatus(input: $input) { id taskListSortStatusId taskListCompletedStatusId } }",
                json!({ "input": { "id": pls, "taskListSortStatusId": due, "requestId": MINE } }),
            )
            .await;
        assert_eq!(d["updateProjectTaskListStatus"], json!({ "id": pls, "taskListSortStatusId": due, "taskListCompletedStatusId": completed }));
        assert_eq!(sub.check("projectTaskListStatusUpdated").await["taskListSortStatusId"], json!(due));

        // signed out: rejected
        let resp = api
            .schema
            .execute(Request::new("mutation { createTaskSection(input: { name: \"x\", requestId: \"r\" }) { id } }"))
            .await;
        assert_eq!(resp.errors[0].extensions.as_ref().unwrap().get("code"), Some(&async_graphql::Value::from("UNAUTHENTICATED")));
    })
    .await;
}

// ---- the app's documents (tests/documents) ------------------------------------

#[tokio::test]
async fn app_documents() {
    with_db(|api| async move {
        let tm = api.viewer.clone();
        let ws = api.workspace.clone();
        let m = documents::get;

        // Every subscription document validates and registers.
        let subs = [
            "teammate-task-section-created", "teammate-task-section-updated", "teammate-task-section-deleted",
            "teammate-task-section-deleted-and-keep-tasks", "teammate-task-section-deleted-and-delete-tasks",
            "teammate-task-section-undeleted-and-keep-tasks", "teammate-task-section-undeleted-and-delete-tasks",
            "project-task-section-created", "project-task-section-updated", "project-task-section-deleted",
            "project-task-section-deleted-and-keep-tasks", "project-task-section-deleted-and-delete-tasks",
            "project-task-section-undeleted-and-keep-tasks", "project-task-section-undeleted-and-delete-tasks",
        ];
        let mut streams = vec![];
        for s in subs {
            let vars = json!({ "teammateId": tm, "workspaceId": ws, "requestId": "front-sub" });
            streams.push(api.subscribe(&documents::get(s), vars).await);
        }

        // Teammate sections.
        let d = api.exec(&m("create-teammate-task-section"), json!({ "input": { "teammateId": tm, "workspaceId": ws, "requestId": "front" } })).await;
        let id = d["createTeammateTaskSection"]["id"].clone();
        api.exec(&m("update-teammate-task-section"), json!({ "input": { "id": id, "workspaceId": ws, "name": "Front", "requestId": "front" } })).await;
        api.exec(&m("delete-teammate-task-section"), json!({ "input": { "id": id, "workspaceId": ws, "requestId": "front" } })).await;
        let today = api.scalar("SELECT id FROM teammate_task_sections WHERE teammate_id = $1 AND NOT assigned ORDER BY id LIMIT 1", &tm).await;
        let d = api.exec(&m("delete-teammate-task-section-and-keep-tasks"), json!({ "input": { "id": today, "workspaceId": ws, "requestId": "front" } })).await;
        let p = &d["deleteTeammateTaskSectionAndKeepTasks"];
        let s = &p["teammateTaskSection"];
        let d = api
            .exec(&m("undelete-teammate-task-section-and-keep-tasks"), json!({ "input": {
                "name": s["name"], "createdAt": s["createdAt"], "updatedAt": s["updatedAt"], "teammateId": tm,
                "keptTeammateTaskIds": p["teammateTaskIds"], "workspaceId": ws, "requestId": "front" } }))
            .await;
        let today = d["undeleteTeammateTaskSectionAndKeepTasks"]["teammateTaskSection"]["id"].clone();
        let d = api.exec(&m("delete-teammate-task-section-and-delete-tasks"), json!({ "input": { "id": today, "workspaceId": ws, "requestId": "front" } })).await;
        let p = &d["deleteTeammateTaskSectionAndDeleteTasks"];
        let s = &p["teammateTaskSection"];
        let d = api
            .exec(&m("undelete-teammate-task-section-and-delete-tasks"), json!({ "input": {
                "name": s["name"], "createdAt": s["createdAt"], "updatedAt": s["updatedAt"], "teammateId": tm, "workspaceId": ws,
                "deletedTeammateTaskIds": p["teammateTaskIds"], "deletedTaskIds": p["taskIds"], "requestId": "front" } }))
            .await;
        assert!(!d["undeleteTeammateTaskSectionAndDeleteTasks"]["teammateTaskSection"]["teammateTasks"].as_array().unwrap().is_empty());

        // Project sections.
        let section = api
            .scalar(
                "SELECT s.id FROM project_task_sections s JOIN projects p ON p.id = s.project_id WHERE p.workspace_id = $1 \
                 AND EXISTS (SELECT 1 FROM project_tasks pt WHERE pt.project_task_section_id = s.id) ORDER BY s.id LIMIT 1",
                &ws,
            )
            .await;
        let project = api.scalar("SELECT project_id FROM project_task_sections WHERE id = $1", &section).await;
        let d = api.exec(&m("create-project-task-section"), json!({ "input": { "projectId": project, "workspaceId": ws, "requestId": "front" } })).await;
        let id = d["createProjectTaskSection"]["id"].clone();
        api.exec(&m("update-project-task-section"), json!({ "input": { "id": id, "name": "Front", "workspaceId": ws, "requestId": "front" } })).await;
        api.exec(&m("delete-project-task-section"), json!({ "input": { "id": id, "workspaceId": ws, "requestId": "front" } })).await;
        let d = api.exec(&m("delete-project-task-section-and-keep-tasks"), json!({ "input": { "id": section, "workspaceId": ws, "requestId": "front" } })).await;
        let p = &d["deleteProjectTaskSectionAndKeepTasks"];
        let s = &p["projectTaskSection"];
        let d = api
            .exec(&m("undelete-project-task-section-and-keep-tasks"), json!({ "input": {
                "name": s["name"], "createdAt": s["createdAt"], "updatedAt": s["updatedAt"], "projectId": project,
                "keptProjectTaskIds": p["projectTaskIds"], "workspaceId": ws, "requestId": "front" } }))
            .await;
        let section = d["undeleteProjectTaskSectionAndKeepTasks"]["projectTaskSection"]["id"].clone();
        let d = api.exec(&m("delete-project-task-section-and-delete-tasks"), json!({ "input": { "id": section, "workspaceId": ws, "requestId": "front" } })).await;
        let p = &d["deleteProjectTaskSectionAndDeleteTasks"];
        let s = &p["projectTaskSection"];
        let d = api
            .exec(&m("undelete-project-task-section-and-delete-tasks"), json!({ "input": {
                "name": s["name"], "createdAt": s["createdAt"], "updatedAt": s["updatedAt"], "projectId": project,
                "deletedProjectTaskIds": p["projectTaskIds"], "deletedTaskIds": p["taskIds"], "workspaceId": ws, "requestId": "front" } }))
            .await;
        assert!(!d["undeleteProjectTaskSectionAndDeleteTasks"]["projectTaskSection"]["projectTasks"].as_array().unwrap().is_empty());

        // Every subscription saw its event.
        for (name, s) in subs.iter().zip(streams.iter_mut()) {
            let ev = tokio::time::timeout(Duration::from_secs(5), s.next()).await;
            let resp = ev.unwrap_or_else(|_| panic!("{name}: no event")).unwrap();
            assert!(resp.errors.is_empty(), "{name}: {:?}", resp.errors);
        }

        // Settings.
        let col = api.scalar("SELECT id FROM teammate_task_columns WHERE teammate_id = $1 ORDER BY id LIMIT 1", &tm).await;
        api.exec(&m("update-teammate-task-column"), json!({ "input": { "id": col, "width": "150px", "requestId": "front" } })).await;
        let cols: Vec<String> = sqlx::query_scalar("SELECT id FROM teammate_task_columns WHERE teammate_id = $1 ORDER BY id DESC")
            .bind(&tm)
            .fetch_all(&api.db)
            .await
            .unwrap();
        api.exec(&m("update-teammate-task-column-order"), json!({ "input": { "ids": cols } })).await;
        let status = api.scalar("SELECT id FROM teammate_task_list_status WHERE teammate_id = $1 LIMIT 1", &tm).await;
        api.exec(&m("update-teammate-task-list-status"), json!({ "input": { "id": status, "taskListSortStatusCode": "LIKES", "workspaceId": ws, "requestId": "front" } })).await;
        let tab = api.scalar("SELECT id FROM teammate_task_tab_status WHERE teammate_id = $1 LIMIT 1", &tm).await;
        api.exec(&m("update-teammate-task-tab-status"), json!({ "input": { "id": tab, "statusCode": "CALENDAR", "requestId": "front" } })).await;
        let d = api.exec(&documents::get("teammate-task-tab-status"), json!({ "where": { "teammateID": tm, "workspaceID": ws } })).await;
        assert_eq!(d["teammateTaskTabStatus"]["statusCode"], "CALENDAR");
        api.exec(&documents::get("project-task-sections"), json!({ "where": { "projectID": project } })).await;
    })
    .await;
}
