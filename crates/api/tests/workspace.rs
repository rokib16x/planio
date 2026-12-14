//! Integration tests for the workspace domain group (workspaces, members,
//! teammates, projects, favorites, lookups, Inbox activities).
//!
//! They need a Postgres server: set `PLANIO_TEST_DATABASE_URL` to a server URL
//! whose user may create databases (e.g. `postgres://planio:planio@localhost:5433/`).
//! Each test creates a `planio_workspace_*` database, seeds it with the demo
//! data and drops it afterwards. Without the variable the tests are skipped.

mod documents;

use std::{future::Future, panic::AssertUnwindSafe, time::Duration};

use async_graphql::{Request, Response, Variables};
use futures::{FutureExt, StreamExt};
use planio_api::{PlanioSchema, Viewer, build_schema};
use planio_core::{db::Db, events::EventBus, onboarding, seed};
use serde_json::{Value, json};

struct Env {
    schema: PlanioSchema,
    db: Db,
    /// Demo user: owner of "My Workspace".
    demo: String,
    /// Members of "My Workspace" (not owners).
    alex: String,
    sam: String,
    /// "My Workspace".
    ws: String,
    /// A teammate with only their own workspace.
    outsider: String,
    outsider_ws: String,
}

/// `(admin url, base url without database)`.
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
        "planio_workspace_{}",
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
            sqlx::query_scalar("SELECT id FROM teammates WHERE email = $1").bind(email).fetch_one(&db).await.unwrap()
        };
        let email = |key: &str| seed::teammate::TEAMMATES.iter().find(|t| t.0 == key).unwrap().3;
        let demo = by_email(seed::teammate::DEMO_EMAIL).await;
        let alex = by_email(email(seed::teammate::ALEX)).await;
        let sam = by_email(email(seed::teammate::SAM)).await;
        let ws: String = sqlx::query_scalar("SELECT id FROM workspaces WHERE name = $1")
            .bind(seed::workspace::MY_WORKSPACE)
            .fetch_one(&db)
            .await
            .unwrap();
        let outsider = planio_core::id::new_id("0AC");
        sqlx::query("INSERT INTO teammates (id, name, email, image) VALUES ($1, 'Outsider', 'outsider@example.com', '')")
            .bind(&outsider)
            .execute(&db)
            .await
            .unwrap();
        let outsider_ws = onboarding::provision_teammate(&db, &outsider, "Outsider").await.unwrap();
        let env = Env {
            schema: build_schema(db.clone(), EventBus::new()),
            db: db.clone(),
            demo,
            alex,
            sam,
            ws,
            outsider,
            outsider_ws,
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

    /// The error code of a failing operation.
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

    async fn scalar(&self, sql: &str, binds: &[&str]) -> String {
        let mut q = sqlx::query_scalar::<_, String>(sqlx::AssertSqlSafe(sql.to_owned()));
        for b in binds {
            q = q.bind(*b);
        }
        q.fetch_one(&self.db).await.unwrap()
    }

    /// Subscribe, run `action` (which should publish first with the
    /// subscription's own request id, then with another one), and return the
    /// first event received.
    async fn event<A: Future>(&self, viewer: &str, sub: &str, vars: Value, action: A) -> Value {
        let mut stream = self.schema.execute_stream(self.req(viewer, sub, vars));
        let (ev, _) = tokio::join!(
            tokio::time::timeout(Duration::from_secs(10), stream.next()),
            async {
                tokio::time::sleep(Duration::from_millis(300)).await;
                action.await
            }
        );
        let resp = ev.expect("no event within 10s").expect("stream ended");
        assert!(resp.errors.is_empty(), "{sub}\n=> {:?}", resp.errors);
        resp.data.into_json().unwrap()
    }

    /// The error code a subscription fails with.
    async fn sub_err(&self, viewer: &str, sub: &str, vars: Value) -> String {
        let mut stream = self.schema.execute_stream(self.req(viewer, sub, vars));
        let resp = tokio::time::timeout(Duration::from_secs(10), stream.next())
            .await
            .expect("no response")
            .expect("stream ended");
        code(&resp)
    }

    /// A task of "My Workspace" (through a project).
    async fn tasks(&self) -> Vec<String> {
        sqlx::query_scalar(
            "SELECT pt.task_id FROM project_tasks pt JOIN projects p ON p.id = pt.project_id \
             WHERE p.workspace_id = $1 ORDER BY pt.task_id LIMIT 2",
        )
        .bind(&self.ws)
        .fetch_all(&self.db)
        .await
        .unwrap()
    }
}

fn s(v: &Value) -> String {
    v.as_str()
        .unwrap_or_else(|| panic!("not a string: {v}"))
        .to_owned()
}

const CREATE_WORKSPACE: &str = "mutation($input: CreateWorkspaceInput!) { createWorkspace(input: $input) { id name createdBy description } }";
const UPDATE_WORKSPACE: &str = "mutation($input: UpdateWorkspaceInput!) { updateWorkspace(input: $input) { id name createdBy } }";
const CREATE_TEAMMATE: &str = "mutation($input: CreateTeammateInput!) { createTeammate(input: $input) { id name email image } }";
const UPDATE_TEAMMATE: &str =
    "mutation($input: UpdateTeammateInput!) { updateTeammate(input: $input) { id name } }";
const CREATE_WT: &str = "mutation($input: CreateWorkspaceTeammateInput!) { \
    createWorkspaceTeammate(input: $input) { id role isOwner workspaceId teammateId } }";
const UPDATE_WT: &str = "mutation($input: UpdateWorkspaceTeammateInput!) { updateWorkspaceTeammate(input: $input) { id role isOwner } }";

#[tokio::test]
async fn workspaces_members_and_teammates() {
    with_env(async |e| {
        // Unauthenticated.
        let resp = e
            .schema
            .execute(Request::new(CREATE_WORKSPACE).variables(Variables::from_json(
                json!({"input": {"name": "x", "createdBy": e.demo, "requestId": "r"}}),
            )))
            .await;
        assert_eq!(code(&resp), "UNAUTHENTICATED");

        // createWorkspace: the creator becomes its owner with My Tasks defaults.
        let d = e
            .run(&e.demo, CREATE_WORKSPACE, json!({"input": {"name": "Side", "createdBy": e.demo, "requestId": "r"}}))
            .await;
        let new_ws = s(&d["createWorkspace"]["id"]);
        assert_eq!(d["createWorkspace"]["name"], "Side");
        assert_eq!(d["createWorkspace"]["description"]["type"], "doc");
        let per = |t: &str| format!("SELECT count(*) FROM {t} WHERE workspace_id = $1 AND teammate_id = $2");
        assert_eq!(e.count(&(per("workspace_teammates") + " AND is_owner"), &[&new_ws, &e.demo]).await, 1);
        assert_eq!(e.count(&per("teammate_task_columns"), &[&new_ws, &e.demo]).await, 4);
        assert_eq!(e.count(&per("teammate_task_sections"), &[&new_ws, &e.demo]).await, 2);
        assert_eq!(e.count(&per("teammate_task_tab_status"), &[&new_ws, &e.demo]).await, 1);
        assert_eq!(e.count(&per("teammate_task_list_status"), &[&new_ws, &e.demo]).await, 1);
        // Only for oneself.
        let input = json!({"input": {"name": "x", "createdBy": e.alex, "requestId": "r"}});
        assert_eq!(e.err(&e.demo, CREATE_WORKSPACE, input).await, "FORBIDDEN");

        // updateWorkspace + workspaceUpdated (own request id filtered).
        let sub = "subscription($id: ID!, $r: String!) { workspaceUpdated(id: $id, requestId: $r) { id name } }";
        let ev = e
            .event(&e.alex, sub, json!({"id": e.ws, "r": "tab-1"}), async {
                e.run(&e.demo, UPDATE_WORKSPACE, json!({"input": {"id": e.ws, "name": "Same", "requestId": "tab-1"}}))
                    .await;
                e.run(&e.demo, UPDATE_WORKSPACE, json!({"input": {"id": e.ws, "name": "Renamed", "requestId": "tab-2"}}))
                    .await;
            })
            .await;
        assert_eq!(ev["workspaceUpdated"]["name"], "Renamed");
        assert_eq!(ev["workspaceUpdated"]["id"], json!(e.ws));
        // Non-members can neither update nor listen.
        let input = json!({"input": {"id": e.ws, "name": "Hijacked", "requestId": "r"}});
        assert_eq!(e.err(&e.outsider, UPDATE_WORKSPACE, input).await, "FORBIDDEN");
        assert_eq!(e.sub_err(&e.outsider, sub, json!({"id": e.ws, "r": "x"})).await, "FORBIDDEN");

        // createTeammate.
        let d = e
            .run(
                &e.demo,
                CREATE_TEAMMATE,
                json!({"input": {"name": "Kim", "image": "/k.png", "email": "kim@example.com", "requestId": "r"}}),
            )
            .await;
        let kim = s(&d["createTeammate"]["id"]);
        let dup = json!({"input": {"name": "Dup", "image": "", "email": "KIM@example.com", "requestId": "r"}});
        assert_eq!(e.err(&e.demo, CREATE_TEAMMATE, dup).await, "CONFLICT");

        // createWorkspaceTeammate: membership + per-teammate rows.
        let input = json!({"input": {"workspaceId": e.ws, "teammateId": kim, "role": "Member", "isOwner": false, "requestId": "r"}});
        // Admins only (see repo::collab::roles).
        assert_eq!(e.err(&e.alex, CREATE_WT, input.clone()).await, "FORBIDDEN");
        let d = e.run(&e.demo, CREATE_WT, input.clone()).await;
        let wt = s(&d["createWorkspaceTeammate"]["id"]);
        assert_eq!(d["createWorkspaceTeammate"]["role"], "Member");
        assert_eq!(d["createWorkspaceTeammate"]["isOwner"], false);
        assert_eq!(e.count(&per("teammate_task_columns"), &[&e.ws, &kim]).await, 4);
        assert_eq!(e.count(&per("teammate_task_sections"), &[&e.ws, &kim]).await, 2);
        assert_eq!(e.count(&per("teammate_task_tab_status"), &[&e.ws, &kim]).await, 1);
        assert_eq!(e.count(&per("teammate_task_list_status"), &[&e.ws, &kim]).await, 1);
        assert_eq!(e.err(&e.demo, CREATE_WT, input).await, "CONFLICT");
        let input = json!({"input": {"workspaceId": e.ws, "teammateId": e.outsider, "role": "", "isOwner": false, "requestId": "r"}});
        assert_eq!(e.err(&e.outsider, CREATE_WT, input).await, "FORBIDDEN");

        // updateWorkspaceTeammate + workspaceTeammateUpdated.
        let sub = "subscription($id: ID!, $r: String!) { workspaceTeammateUpdated(id: $id, requestId: $r) { id role } }";
        let ev = e
            .event(&e.sam, sub, json!({"id": wt, "r": "tab-1"}), async {
                e.run(&e.demo, UPDATE_WT, json!({"input": {"id": wt, "role": "Same", "requestId": "tab-1"}})).await;
                e.run(&e.demo, UPDATE_WT, json!({"input": {"id": wt, "role": "Admin", "requestId": "tab-2"}})).await;
            })
            .await;
        assert_eq!(ev["workspaceTeammateUpdated"]["role"], "Admin");
        let input = json!({"input": {"id": wt, "role": "x", "requestId": "r"}});
        assert_eq!(e.err(&e.outsider, UPDATE_WT, input).await, "FORBIDDEN");
        assert_eq!(e.sub_err(&e.outsider, sub, json!({"id": wt, "r": "x"})).await, "FORBIDDEN");

        // updateTeammate (self only) + teammateUpdated.
        let sub = "subscription($id: ID!, $r: String!) { teammateUpdated(id: $id, requestId: $r) { id name } }";
        let ev = e
            .event(&e.alex, sub, json!({"id": e.demo, "r": "tab-1"}), async {
                e.run(&e.demo, UPDATE_TEAMMATE, json!({"input": {"id": e.demo, "name": "Same", "requestId": "tab-1"}}))
                    .await;
                e.run(&e.demo, UPDATE_TEAMMATE, json!({"input": {"id": e.demo, "name": "Demo 2", "requestId": "tab-2"}}))
                    .await;
            })
            .await;
        assert_eq!(ev["teammateUpdated"]["name"], "Demo 2");
        let input = json!({"input": {"id": e.alex, "name": "x", "requestId": "r"}});
        assert_eq!(e.err(&e.demo, UPDATE_TEAMMATE, input).await, "FORBIDDEN");
    })
    .await;
}

const CREATE_PROJECT: &str = "mutation($input: CreateProjectInput!) { createProject(input: $input) { \
    id name workspaceId createdBy dueDate descriptionTitle projectBaseColorId projectLightColorId projectIconId \
    projectTeammates { teammateId isOwner } } }";
const UPDATE_PROJECT: &str = "mutation($input: UpdateProjectInput!) { updateProject(input: $input) { id name dueDate workspaceId } }";
const CREATE_PT: &str = "mutation($input: CreateProjectTeammateInput!) { \
    createProjectTeammate(input: $input) { id projectId teammateId role isOwner } }";
const UPDATE_PT: &str = "mutation($input: UpdateProjectTeammateInput!) { updateProjectTeammate(input: $input) { id role isOwner } }";
const UPDATE_PT_OWNER: &str = "mutation($input: UpdateProjectTeammateOwnerInput!) { \
    updateProjectTeammateOwner(input: $input) { id projectId teammateId isOwner } }";

#[tokio::test]
async fn projects_and_members() {
    with_env(async |e| {
        // createProject creates the project with all its default rows.
        let input = json!({"input": {
            "workspaceId": e.ws, "createdBy": e.alex, "name": "Launch",
            "dueDate": "2026-12-01T00:00:00Z", "requestId": "r"
        }});
        let d = e.run(&e.demo, CREATE_PROJECT, input).await;
        let p = &d["createProject"];
        let project = s(&p["id"]);
        assert_eq!(p["dueDate"], "2026-12-01T00:00:00Z");
        assert_eq!(p["descriptionTitle"], "");
        for f in ["projectBaseColorId", "projectLightColorId", "projectIconId"] {
            assert!(!s(&p[f]).is_empty(), "{f} defaulted");
        }
        assert_eq!(p["projectTeammates"], json!([{"teammateId": e.alex, "isOwner": true}]));
        let by_project = |t: &str| format!("SELECT count(*) FROM {t} WHERE project_id = $1");
        assert_eq!(e.count(&by_project("project_task_columns"), &[&project]).await, 5);
        assert_eq!(e.count(&by_project("project_task_list_status"), &[&project]).await, 1);
        assert_eq!(e.count(&(by_project("project_task_sections") + " AND name = 'Untitled Section'"), &[&project]).await, 1);
        let status = e
            .scalar(
                "SELECT c.status_code || '/' || s.status_code FROM project_task_list_status l \
                 JOIN task_list_completed_status c ON c.id = l.task_list_completed_status_id \
                 JOIN task_list_sort_status s ON s.id = l.task_list_sort_status_id WHERE l.project_id = $1",
                &[&project],
            )
            .await;
        assert_eq!(status, "INCOMPLETE/NONE");
        // Refusals.
        let input = json!({"input": {"workspaceId": e.ws, "createdBy": e.outsider, "name": "x", "requestId": "r"}});
        assert_eq!(e.err(&e.outsider, CREATE_PROJECT, input.clone()).await, "FORBIDDEN");
        assert_eq!(e.err(&e.demo, CREATE_PROJECT, input).await, "BAD_USER_INPUT");

        // updateProject + projectUpdated (filtered by workspace).
        let sub = "subscription($w: ID!, $r: String!) { projectUpdated(workspaceId: $w, requestId: $r) { id name } }";
        let ev = e
            .event(&e.sam, sub, json!({"w": e.ws, "r": "tab-1"}), async {
                let i = json!({"input": {"id": project, "workspaceId": e.ws, "name": "Same", "requestId": "tab-1"}});
                e.run(&e.demo, UPDATE_PROJECT, i).await;
                let i = json!({"input": {"id": project, "workspaceId": e.ws, "name": "Launch 2", "requestId": "tab-2"}});
                e.run(&e.demo, UPDATE_PROJECT, i).await;
            })
            .await;
        assert_eq!(ev["projectUpdated"], json!({"id": project, "name": "Launch 2"}));
        let i = json!({"input": {"id": project, "workspaceId": e.ws, "clearDueDate": true, "requestId": "r"}});
        assert_eq!(e.run(&e.demo, UPDATE_PROJECT, i).await["updateProject"]["dueDate"], "");
        let i = json!({"input": {"id": project, "workspaceId": e.ws, "name": "x", "requestId": "r"}});
        assert_eq!(e.err(&e.outsider, UPDATE_PROJECT, i).await, "FORBIDDEN");
        let i = json!({"input": {"id": project, "workspaceId": e.outsider_ws, "name": "x", "requestId": "r"}});
        assert_eq!(e.err(&e.demo, UPDATE_PROJECT, i).await, "FORBIDDEN");
        assert_eq!(e.sub_err(&e.outsider, sub, json!({"w": e.ws, "r": "x"})).await, "FORBIDDEN");

        // createProjectTeammate / updateProjectTeammate + projectTeammateUpdated.
        let i = json!({"input": {"projectId": project, "teammateId": e.demo, "role": "", "isOwner": false, "requestId": "r"}});
        let pt = s(&e.run(&e.demo, CREATE_PT, i.clone()).await["createProjectTeammate"]["id"]);
        assert_eq!(e.err(&e.outsider, CREATE_PT, i).await, "FORBIDDEN");
        let sub = "subscription($id: ID!, $r: String!) { projectTeammateUpdated(id: $id, requestId: $r) { id role } }";
        let ev = e
            .event(&e.alex, sub, json!({"id": pt, "r": "tab-1"}), async {
                let i = json!({"input": {"id": pt, "workspaceId": e.ws, "role": "Same", "requestId": "tab-1"}});
                e.run(&e.demo, UPDATE_PT, i).await;
                let i = json!({"input": {"id": pt, "workspaceId": e.ws, "role": "Editor", "requestId": "tab-2"}});
                e.run(&e.demo, UPDATE_PT, i).await;
            })
            .await;
        assert_eq!(ev["projectTeammateUpdated"]["role"], "Editor");
        let i = json!({"input": {"id": pt, "workspaceId": e.ws, "role": "x", "requestId": "r"}});
        assert_eq!(e.err(&e.outsider, UPDATE_PT, i).await, "FORBIDDEN");
        assert_eq!(e.sub_err(&e.outsider, sub, json!({"id": pt, "r": "x"})).await, "FORBIDDEN");

        // updateProjectTeammateOwner: an existing member, then a new one.
        let owners = "SELECT count(*) FROM project_teammates WHERE project_id = $1 AND is_owner";
        let i = json!({"input": {"teammateId": e.demo, "projectId": project, "workspaceId": e.ws, "requestId": "r"}});
        let d = e.run(&e.demo, UPDATE_PT_OWNER, i).await;
        assert_eq!(d["updateProjectTeammateOwner"]["id"], json!(pt));
        assert_eq!(d["updateProjectTeammateOwner"]["isOwner"], true);
        assert_eq!(e.count(owners, &[&project]).await, 1);
        let i = json!({"input": {"teammateId": e.sam, "projectId": project, "workspaceId": e.ws, "requestId": "r"}});
        let d = e.run(&e.demo, UPDATE_PT_OWNER, i).await;
        assert_eq!(d["updateProjectTeammateOwner"]["teammateId"], json!(e.sam));
        assert_eq!(e.count(owners, &[&project]).await, 1);
        assert_eq!(e.count("SELECT count(*) FROM project_teammates WHERE project_id = $1", &[&project]).await, 3);
        let i = json!({"input": {"teammateId": e.sam, "projectId": project, "workspaceId": e.outsider_ws, "requestId": "r"}});
        assert_eq!(e.err(&e.outsider, UPDATE_PT_OWNER, i).await, "BAD_USER_INPUT");
        let i = json!({"input": {"teammateId": e.outsider, "projectId": project, "workspaceId": e.ws, "requestId": "r"}});
        assert_eq!(e.err(&e.outsider, UPDATE_PT_OWNER, i).await, "FORBIDDEN");
    })
    .await;
}

const CREATE_FP: &str = "mutation($input: CreateFavoriteProjectInput!) { createFavoriteProject(input: $input) { id projectId teammateId } }";
const DELETE_FP: &str = "mutation($input: DeleteFavoriteProjectInput!) { deleteFavoriteProject(input: $input) { id projectId teammateId } }";
const CREATE_FW: &str = "mutation($input: CreateFavoriteWorkspaceInput!) { \
    createFavoriteWorkspace(input: $input) { id workspaceId teammateId } }";
const DELETE_FW: &str = "mutation($input: DeleteFavoriteWorkspaceInput!) { \
    deleteFavoriteWorkspace(input: $input) { id workspaceId teammateId } }";
const FP_IDS: &str = "query($t: ID!) { favoriteProjectIds(teammateId: $t) }";
const FW_IDS: &str =
    "query($t: ID!, $w: ID) { favoriteWorkspaceIds(teammateId: $t, workspaceId: $w) }";

#[tokio::test]
async fn favorites() {
    with_env(async |e| {
        let seeded = e.run(&e.demo, FP_IDS, json!({"t": e.demo})).await["favoriteProjectIds"].clone();
        assert_eq!(seeded.as_array().unwrap().len(), 2);
        let cs = e.scalar("SELECT id FROM projects WHERE name = 'Customer Success'", &[]).await;
        let fp = |r: &str| json!({"input": {"projectId": cs, "teammateId": e.demo, "requestId": r}});

        // favoriteProjectIdsUpdated: the own-request create is filtered, the
        // other-request delete arrives with the remaining ids.
        let sub = "subscription($t: ID!, $r: String!) { favoriteProjectIdsUpdated(teammateId: $t, requestId: $r) }";
        let ev = e
            .event(&e.demo, sub, json!({"t": e.demo, "r": "tab-1"}), async {
                e.run(&e.demo, CREATE_FP, fp("tab-1")).await;
                e.run(&e.demo, DELETE_FP, fp("tab-2")).await;
            })
            .await;
        assert_eq!(ev["favoriteProjectIdsUpdated"], seeded);

        // favoriteProjectCreated.
        let sub = "subscription($t: ID!, $r: String!) { favoriteProjectCreated(teammateId: $t, requestId: $r) { id projectId } }";
        let ev = e
            .event(&e.demo, sub, json!({"t": e.demo, "r": "tab-1"}), async {
                e.run(&e.demo, CREATE_FP, fp("tab-2")).await;
            })
            .await;
        assert_eq!(ev["favoriteProjectCreated"]["projectId"], json!(cs));
        // Idempotent create.
        let again = e.run(&e.demo, CREATE_FP, fp("r")).await;
        assert_eq!(again["createFavoriteProject"]["id"], ev["favoriteProjectCreated"]["id"]);
        let ids = e.run(&e.demo, FP_IDS, json!({"t": e.demo})).await;
        assert_eq!(ids["favoriteProjectIds"].as_array().unwrap().len(), 3);
        let total = e
            .run(&e.demo, "query($t: ID!) { favoriteProjects(where: {teammateID: $t}) { totalCount } }", json!({"t": e.demo}))
            .await;
        assert_eq!(total["favoriteProjects"]["totalCount"], 3);

        // Only one's own favorites, and only projects of one's workspaces.
        let other = json!({"input": {"projectId": cs, "teammateId": e.alex, "requestId": "r"}});
        assert_eq!(e.err(&e.demo, CREATE_FP, other.clone()).await, "FORBIDDEN");
        assert_eq!(e.err(&e.demo, DELETE_FP, other).await, "FORBIDDEN");
        assert_eq!(e.err(&e.demo, FP_IDS, json!({"t": e.alex})).await, "FORBIDDEN");
        let outsider = json!({"input": {"projectId": cs, "teammateId": e.outsider, "requestId": "r"}});
        assert_eq!(e.err(&e.outsider, CREATE_FP, outsider).await, "FORBIDDEN");
        assert_eq!(e.sub_err(&e.outsider, sub, json!({"t": e.demo, "r": "x"})).await, "FORBIDDEN");

        // Favorite workspaces.
        assert_eq!(e.run(&e.demo, FW_IDS, json!({"t": e.demo})).await["favoriteWorkspaceIds"], json!([e.ws]));
        assert_eq!(e.run(&e.demo, FW_IDS, json!({"t": e.demo, "w": e.ws})).await["favoriteWorkspaceIds"], json!([e.ws]));
        let fw = |r: &str| json!({"input": {"workspaceId": e.ws, "teammateId": e.demo, "requestId": r}});
        let sub = "subscription($t: ID!, $r: String!) { favoriteWorkspaceIdsUpdated(teammateId: $t, requestId: $r) }";
        let ev = e
            .event(&e.demo, sub, json!({"t": e.demo, "r": "tab-1"}), async {
                e.run(&e.demo, DELETE_FW, fw("tab-1")).await;
                e.run(&e.demo, CREATE_FW, fw("tab-2")).await;
            })
            .await;
        assert_eq!(ev["favoriteWorkspaceIdsUpdated"], json!([e.ws]));
        let ev = e
            .event(&e.demo, sub, json!({"t": e.demo, "r": "tab-1"}), async {
                e.run(&e.demo, DELETE_FW, fw("tab-2")).await;
            })
            .await;
        assert_eq!(ev["favoriteWorkspaceIdsUpdated"], json!([]));
        assert_eq!(e.err(&e.demo, DELETE_FW, fw("r")).await, "NOT_FOUND");
        let total = e
            .run(&e.demo, "query($t: ID!) { favoriteWorkspaces(where: {teammateID: $t}) { totalCount } }", json!({"t": e.demo}))
            .await;
        assert_eq!(total["favoriteWorkspaces"]["totalCount"], 0);
        let outsider = json!({"input": {"workspaceId": e.ws, "teammateId": e.outsider, "requestId": "r"}});
        assert_eq!(e.err(&e.outsider, CREATE_FW, outsider).await, "FORBIDDEN");
        assert_eq!(e.err(&e.demo, FW_IDS, json!({"t": e.alex})).await, "FORBIDDEN");
    })
    .await;
}

#[tokio::test]
async fn lookups() {
    with_env(async |e| {
        let color = e.scalar("SELECT id FROM colors ORDER BY created_at, id LIMIT 1", &[]).await;
        let icon = e.scalar("SELECT id FROM icons ORDER BY created_at, id LIMIT 1", &[]).await;
        // `mutation($input: InputType!) { m(input: $input) { id fields } }`
        let create = |m: &str, input_type: &str, fields: &str| {
            format!("mutation($input: {input_type}!) {{ {m}(input: $input) {{ id {fields} }} }}")
        };

        // Colors + colorUpdated.
        let d = e
            .run(
                &e.demo,
                &create("createColor", "CreateColorInput", "name color hex"),
                json!({"input": {"name": "teal", "color": "teal.400", "hex": "#00ffff", "requestId": "r"}}),
            )
            .await;
        let c = s(&d["createColor"]["id"]);
        let upd = create("updateColor", "UpdateColorInput", "name hex");
        let sub = "subscription($id: ID!, $r: String!) { colorUpdated(id: $id, requestId: $r) { id hex } }";
        let ev = e
            .event(&e.alex, sub, json!({"id": c, "r": "tab-1"}), async {
                e.run(&e.demo, &upd, json!({"input": {"id": c, "hex": "#000000", "requestId": "tab-1"}})).await;
                e.run(&e.demo, &upd, json!({"input": {"id": c, "hex": "#111111", "requestId": "tab-2"}})).await;
            })
            .await;
        assert_eq!(ev["colorUpdated"]["hex"], "#111111");

        // Icons + iconUpdated.
        let d = e
            .run(
                &e.demo,
                &create("createIcon", "CreateIconInput", "name icon"),
                json!({"input": {"name": "star", "icon": "BsStar", "requestId": "r"}}),
            )
            .await;
        let i = s(&d["createIcon"]["id"]);
        let upd = create("updateIcon", "UpdateIconInput", "icon");
        let sub = "subscription($id: ID!, $r: String!) { iconUpdated(id: $id, requestId: $r) { id icon } }";
        let ev = e
            .event(&e.alex, sub, json!({"id": i, "r": "tab-1"}), async {
                e.run(&e.demo, &upd, json!({"input": {"id": i, "icon": "Same", "requestId": "tab-1"}})).await;
                e.run(&e.demo, &upd, json!({"input": {"id": i, "icon": "BsStarFill", "requestId": "tab-2"}})).await;
            })
            .await;
        assert_eq!(ev["iconUpdated"]["icon"], "BsStarFill");

        // Project base/light colors and icons + their subscriptions.
        for (entity, field, selection, value) in [
            ("ProjectBaseColor", "colorId", "color { id }", &color),
            ("ProjectLightColor", "colorId", "color { id }", &color),
            ("ProjectIcon", "iconId", "icon { id }", &icon),
        ] {
            let lower = format!("{}{}", entity[..1].to_lowercase(), &entity[1..]);
            let d = e
                .run(
                    &e.demo,
                    &create(&format!("create{entity}"), &format!("Create{entity}Input"), selection),
                    json!({"input": {field: value, "requestId": "r"}}),
                )
                .await;
            let edge = selection.split_whitespace().next().unwrap();
            assert_eq!(d[format!("create{entity}")][edge]["id"], json!(value), "{entity}");
            let id = s(&d[format!("create{entity}")]["id"]);
            let upd = create(&format!("update{entity}"), &format!("Update{entity}Input"), "updatedAt");
            let sub = format!(
                "subscription($id: ID!, $r: String!) {{ {lower}Updated(id: $id, requestId: $r) {{ id {selection} }} }}"
            );
            let ev = e
                .event(&e.alex, &sub, json!({"id": id, "r": "tab-1"}), async {
                    e.run(&e.demo, &upd, json!({"input": {"id": id, field: value, "requestId": "tab-1"}})).await;
                    e.run(&e.demo, &upd, json!({"input": {"id": id, field: value, "requestId": "tab-2"}})).await;
                })
                .await;
            assert_eq!(ev[format!("{lower}Updated")]["id"], json!(id), "{entity}");
        }

        // Enum-typed lookups (no subscriptions in the SDL).
        for (entity, field, created, updated, extra) in [
            ("FileType", "typeCode", "IMAGE", "PDF", None),
            ("TaskPriority", "priorityType", "HIGH", "LOW", Some(("colorId", color.clone()))),
            ("TaskColumn", "type", "CUSTOM", "PROJECTS", None),
            ("TaskListCompletedStatus", "statusCode", "ALL", "COMPLETED", None),
            ("TaskListSortStatus", "statusCode", "LIKES", "PRIORITY", None),
            ("ActivityType", "typeCode", "TASK", "WORKSPACE", None),
        ] {
            let doc = format!(
                "mutation($name: String!) {{ create{entity}(input: {{name: $name, {field}: {created}{}}}) {{ id name {field} }} }}",
                extra.as_ref().map(|(k, v)| format!(", {k}: \"{v}\"")).unwrap_or_default()
            );
            let d = e.run(&e.demo, &doc, json!({"name": format!("New {entity}")})).await;
            let row = &d[format!("create{entity}")];
            assert_eq!(row[field], created, "{entity}");
            let id = s(&row["id"]);
            let doc = format!("mutation($id: ID!) {{ update{entity}(input: {{id: $id, {field}: {updated}}}) {{ id {field} }} }}");
            let d = e.run(&e.demo, &doc, json!({"id": id})).await;
            assert_eq!(d[format!("update{entity}")][field], updated, "{entity}");
            // Not an instance admin: refused.
            assert_eq!(e.err(&e.alex, &doc, json!({"id": id})).await, "FORBIDDEN", "{entity}");
        }
        let doc = create("createColor", "CreateColorInput", "name");
        let i = json!({"input": {"name": "x", "color": "x", "hex": "#fff", "requestId": "r"}});
        assert_eq!(e.err(&e.alex, &doc, i).await, "FORBIDDEN");
        // Lookups are shared by every tenant: owning one's own workspace (as
        // every sign-up does) isn't enough; instance admins only (security review).
        let doc = create("updateIcon", "UpdateIconInput", "name");
        let i = json!({"input": {"id": icon, "name": "renamed", "requestId": "r"}});
        assert_eq!(e.err(&e.outsider, &doc, i.clone()).await, "FORBIDDEN");
        let d = e.run(&e.demo, &doc, i).await;
        assert_eq!(d["updateIcon"]["name"], "renamed");
    })
    .await;
}

const ACTIVITIES: &str =
    "query($w: ID!) { activities(where: {workspaceId: $w}) { id type updatedAt } }";
const ARCHIVED: &str =
    "query($w: ID!) { archivedActivities(where: {workspaceId: $w}) { id type updatedAt } }";

fn check_sorted(entries: &[Value]) {
    let times: Vec<&str> = entries
        .iter()
        .map(|a| a["updatedAt"].as_str().unwrap())
        .collect();
    let mut sorted = times.clone();
    sorted.sort();
    assert_eq!(times, sorted, "ordered by updatedAt");
}

#[tokio::test]
async fn activities() {
    with_env(async |e| {
        let ws = e.ws.clone();
        // activities: task + workspace activities that have tasks.
        let d = e.run(&e.demo, ACTIVITIES, json!({"w": ws})).await;
        let list = d["activities"].as_array().unwrap().clone();
        let expected_task = e
            .count(
                "SELECT count(*) FROM task_activities a WHERE workspace_id = $1 \
                 AND EXISTS (SELECT 1 FROM task_activity_tasks t WHERE t.task_activity_id = a.id)",
                &[&ws],
            )
            .await;
        let expected_ws = e
            .count(
                "SELECT count(*) FROM workspace_activities a WHERE workspace_id = $1 \
                 AND EXISTS (SELECT 1 FROM workspace_activity_tasks t WHERE t.workspace_activity_id = a.id)",
                &[&ws],
            )
            .await;
        assert_eq!(expected_task, 4);
        assert!(expected_ws > 0);
        let by_type = |l: &[Value], t: &str| l.iter().filter(|a| a["type"] == t).count() as i64;
        assert_eq!(by_type(&list, "TASK"), expected_task);
        assert_eq!(by_type(&list, "WORKSPACE"), expected_ws);
        assert_eq!(list.len() as i64, expected_task + expected_ws);
        check_sorted(&list);

        // archivedActivities: every archived activity of the workspace.
        let d = e.run(&e.demo, ARCHIVED, json!({"w": ws})).await;
        let archived = d["archivedActivities"].as_array().unwrap().clone();
        let n_task = e.count("SELECT count(*) FROM archived_task_activities WHERE workspace_id = $1", &[&ws]).await;
        let n_ws = e.count("SELECT count(*) FROM archived_workspace_activities WHERE workspace_id = $1", &[&ws]).await;
        assert!(n_task > 0 && n_ws > 0);
        assert_eq!(by_type(&archived, "TASK"), n_task);
        assert_eq!(by_type(&archived, "WORKSPACE"), n_ws);
        check_sorted(&archived);

        // Non-members are refused.
        assert_eq!(e.err(&e.outsider, ACTIVITIES, json!({"w": ws})).await, "FORBIDDEN");
        assert_eq!(e.err(&e.outsider, ARCHIVED, json!({"w": ws})).await, "FORBIDDEN");
        // The outsider's own workspace has none.
        assert_eq!(e.run(&e.outsider, ACTIVITIES, json!({"w": e.outsider_ws})).await["activities"], json!([]));

        let task_type = e.scalar("SELECT id FROM activity_types WHERE type_code = 'TASK'", &[]).await;
        let ws_type = e.scalar("SELECT id FROM activity_types WHERE type_code = 'WORKSPACE'", &[]).await;
        let tasks = e.tasks().await;
        let m = |name: &str, input_type: &str, fields: &str| {
            format!("mutation($input: {input_type}!) {{ {name}(input: $input) {{ id {fields} }} }}")
        };

        // Task activities (workspace inferred from the viewer and the teammate).
        for (entity, link, parent_field) in [
            ("TaskActivity", "TaskActivityTask", "taskActivityId"),
            ("ArchivedTaskActivity", "ArchivedTaskActivityTask", "archivedTaskActivityId"),
        ] {
            let table = if entity == "TaskActivity" { "task_activities" } else { "archived_task_activities" };
            let doc = m(&format!("create{entity}"), &format!("Create{entity}Input"), "teammateId activityTypeId");
            let input = json!({"input": {"activityTypeId": task_type, "teammateId": e.alex}});
            let id = s(&e.run(&e.demo, &doc, input).await[format!("create{entity}")]["id"]);
            let sql = format!("SELECT workspace_id FROM {table} WHERE id = $1");
            assert_eq!(e.scalar(&sql, &[&id]).await, ws, "{entity}");
            let input = json!({"input": {"activityTypeId": task_type, "teammateId": e.outsider}});
            assert_eq!(e.err(&e.demo, &doc, input).await, "BAD_USER_INPUT", "{entity}");

            let doc = m(&format!("update{entity}"), &format!("Update{entity}Input"), "teammateId");
            let d = e.run(&e.demo, &doc, json!({"input": {"id": id, "teammateId": e.sam}})).await;
            assert_eq!(d[format!("update{entity}")]["teammateId"], json!(e.sam));
            assert_eq!(e.err(&e.outsider, &doc, json!({"input": {"id": id}})).await, "FORBIDDEN");

            let doc = m(&format!("create{link}"), &format!("Create{link}Input"), "taskId");
            let d = e.run(&e.demo, &doc, json!({"input": {parent_field: id, "taskId": tasks[0]}})).await;
            let link_id = s(&d[format!("create{link}")]["id"]);
            let input = json!({"input": {parent_field: id, "taskId": "0BAnope"}});
            assert_eq!(e.err(&e.demo, &doc, input).await, "BAD_USER_INPUT");
            let input = json!({"input": {parent_field: id, "taskId": tasks[0]}});
            assert_eq!(e.err(&e.outsider, &doc, input).await, "FORBIDDEN");

            let doc = m(&format!("update{link}"), &format!("Update{link}Input"), "taskId");
            let d = e.run(&e.demo, &doc, json!({"input": {"id": link_id, "taskId": tasks[1]}})).await;
            assert_eq!(d[format!("update{link}")]["taskId"], json!(tasks[1]));
            assert_eq!(e.err(&e.outsider, &doc, json!({"input": {"id": link_id}})).await, "FORBIDDEN");
        }
        // The new task activity now has a task, so it is in the Inbox.
        let d = e.run(&e.demo, ACTIVITIES, json!({"w": ws})).await;
        assert_eq!(d["activities"].as_array().unwrap().len(), list.len() + 1);

        // Workspace activities: creating needs a project the input cannot carry.
        for (entity, link, parent_field, table) in [
            ("WorkspaceActivity", "WorkspaceActivityTask", "workspaceActivityId", "workspace_activities"),
            (
                "ArchivedWorkspaceActivity",
                "ArchivedWorkspaceActivityTask",
                "archivedWorkspaceActivityId",
                "archived_workspace_activities",
            ),
        ] {
            let doc = m(&format!("create{entity}"), &format!("Create{entity}Input"), "teammateId");
            let input = json!({"input": {"activityTypeId": ws_type, "teammateId": e.alex}});
            assert_eq!(e.err(&e.demo, &doc, input).await, "BAD_USER_INPUT", "{entity}");

            let id = e.scalar(&format!("SELECT id FROM {table} WHERE workspace_id = $1 ORDER BY id LIMIT 1"), &[&ws]).await;
            let doc = m(&format!("update{entity}"), &format!("Update{entity}Input"), "teammateId");
            let d = e.run(&e.demo, &doc, json!({"input": {"id": id, "teammateId": e.alex}})).await;
            assert_eq!(d[format!("update{entity}")]["teammateId"], json!(e.alex));
            assert_eq!(e.err(&e.outsider, &doc, json!({"input": {"id": id}})).await, "FORBIDDEN");

            let doc = m(&format!("create{link}"), &format!("Create{link}Input"), "taskId");
            let d = e.run(&e.demo, &doc, json!({"input": {parent_field: id, "taskId": tasks[0]}})).await;
            let link_id = s(&d[format!("create{link}")]["id"]);
            let doc = m(&format!("update{link}"), &format!("Update{link}Input"), "taskId");
            let d = e.run(&e.demo, &doc, json!({"input": {"id": link_id, "taskId": tasks[1]}})).await;
            assert_eq!(d[format!("update{link}")]["taskId"], json!(tasks[1]));
            assert_eq!(e.err(&e.outsider, &doc, json!({"input": {"id": link_id}})).await, "FORBIDDEN");
        }
    })
    .await;
}

// ---------------------------------------------------------------------------
// The app's documents (tests/documents) for this group's operations.

#[tokio::test]
async fn app_documents() {
    let doc = documents::get;
    with_env(async |e| {
        let ws = e.ws.clone();
        let project = e.scalar("SELECT id FROM projects WHERE name = 'App Development'", &[]).await;
        let cs = e.scalar("SELECT id FROM projects WHERE name = 'Customer Success'", &[]).await;
        let pt = e
            .scalar("SELECT id FROM project_teammates WHERE project_id = $1 AND teammate_id = $2", &[&project, &e.alex])
            .await;

        // Queries.
        let d = e.run(&e.demo, &doc("workspace"), json!({"where": {"id": ws}})).await;
        assert_eq!(d["workspace"]["id"], json!(ws));
        let d = e.run(&e.demo, &doc("workspace-with-projects"), json!({"where": {"id": ws}})).await;
        assert!(!d["workspace"]["projects"].as_array().unwrap().is_empty());
        let d = e.run(&e.demo, &doc("favorite-project-ids"), json!({"teammateId": e.demo})).await;
        assert_eq!(d["favoriteProjectIds"].as_array().unwrap().len(), 2);
        let d = e
            .run(&e.demo, &doc("favorite-workspace-ids"), json!({"teammateId": e.demo, "workspaceId": ws}))
            .await;
        assert_eq!(d["favoriteWorkspaceIds"], json!([ws]));
        for (file, field) in [
            ("project-base-colors", "projectBaseColors"),
            ("project-light-colors", "projectLightColors"),
            ("project-icons", "projectIcons"),
        ] {
            let d = e.run(&e.demo, &doc(file), json!({})).await;
            assert!(!d[field]["edges"].as_array().unwrap().is_empty(), "{file}");
        }
        let d = e
            .run(&e.demo, &doc("workspace-teammates"), json!({"where": {"workspaceID": ws}}))
            .await;
        assert_eq!(d["workspaceTeammates"]["edges"].as_array().unwrap().len(), 3);
        let d = e.run(&e.demo, &doc("inbox-activity-page"), json!({"workspaceId": ws})).await;
        assert!(!d["activities"].as_array().unwrap().is_empty());
        let d = e.run(&e.demo, &doc("inbox-archive-page"), json!({"workspaceId": ws})).await;
        assert!(!d["archivedActivities"].as_array().unwrap().is_empty());

        // Mutations and their subscriptions.
        let ev = e
            .event(&e.alex, &doc("workspace-updated"), json!({"id": ws, "requestId": "tab-1"}), async {
                let i = json!({"input": {"id": ws, "name": "Front end", "requestId": "tab-2"}});
                e.run(&e.demo, &doc("update-workspace"), i).await;
            })
            .await;
        assert_eq!(ev["workspaceUpdated"]["name"], "Front end");
        let ev = e
            .event(
                &e.alex,
                &doc("project-updated"),
                json!({"workspaceId": ws, "requestId": "tab-1"}),
                async {
                    let i = json!({"input": {"id": project, "workspaceId": ws, "name": "App Dev", "requestId": "tab-2"}});
                    e.run(&e.demo, &doc("update-project"), i).await;
                },
            )
            .await;
        assert_eq!(ev["projectUpdated"]["name"], "App Dev");
        let i = json!({"input": {"id": pt, "workspaceId": ws, "isOwner": false, "requestId": "r"}});
        let d = e.run(&e.demo, &doc("update-project-teammate"), i).await;
        assert_eq!(d["updateProjectTeammate"]["id"], json!(pt));
        let i = json!({"input": {"teammateId": e.alex, "projectId": project, "workspaceId": ws, "requestId": "r"}});
        let d = e.run(&e.demo, &doc("update-project-teammate-owner"), i).await;
        assert_eq!(d["updateProjectTeammateOwner"]["isOwner"], true);

        let fp = json!({"input": {"projectId": cs, "teammateId": e.demo, "requestId": "tab-2"}});
        let ev = e
            .event(
                &e.demo,
                &doc("favorite-project-ids-updated"),
                json!({"teammateId": e.demo, "requestId": "tab-1"}),
                async {
                    e.run(&e.demo, &doc("create-favorite-project"), fp.clone()).await;
                },
            )
            .await;
        assert_eq!(ev["favoriteProjectIdsUpdated"].as_array().unwrap().len(), 3);
        let d = e.run(&e.demo, &doc("delete-favorite-project"), fp).await;
        assert_eq!(d["deleteFavoriteProject"]["projectId"], json!(cs));

        let fw = json!({"input": {"workspaceId": ws, "teammateId": e.demo, "requestId": "tab-2"}});
        let ev = e
            .event(
                &e.demo,
                &doc("favorite-workspace-ids-updated"),
                json!({"teammateId": e.demo, "requestId": "tab-1"}),
                async {
                    e.run(&e.demo, &doc("delete-favorite-workspace"), fw.clone()).await;
                },
            )
            .await;
        assert_eq!(ev["favoriteWorkspaceIdsUpdated"], json!([]));
        let d = e.run(&e.demo, &doc("create-favorite-workspace"), fw).await;
        assert_eq!(d["createFavoriteWorkspace"]["workspaceId"], json!(ws));
    })
    .await;
}

#[tokio::test]
async fn workspace_features_and_onboarding() {
    with_env(async |e| {
        const GET: &str = "query($w: ID!) { workspaceFeatures(workspaceId: $w) { enabled onboarded canManage } }";
        const SET: &str = "mutation($w: ID!, $e: [String!]!) { setWorkspaceFeatures(workspaceId: $w, enabled: $e) { enabled onboarded canManage } }";

        // The seeded demo workspace shows everything and skips onboarding.
        let d = e.run(&e.demo, GET, json!({ "w": e.ws })).await;
        assert_eq!(d["workspaceFeatures"]["onboarded"], true);
        assert_eq!(d["workspaceFeatures"]["canManage"], true);
        assert_eq!(d["workspaceFeatures"]["enabled"].as_array().unwrap().len(), 6);

        // Members see the choice but may not change it.
        let d = e.run(&e.alex, GET, json!({ "w": e.ws })).await;
        assert_eq!(d["workspaceFeatures"]["canManage"], false);
        assert_eq!(e.err(&e.alex, SET, json!({ "w": e.ws, "e": [] })).await, "FORBIDDEN");
        // Non-members see nothing.
        assert_eq!(e.err(&e.outsider, GET, json!({ "w": e.ws })).await, "FORBIDDEN");

        // A new sign-up's workspace waits for onboarding with only the core on.
        let d = e.run(&e.outsider, GET, json!({ "w": e.outsider_ws })).await;
        assert_eq!(d["workspaceFeatures"]["onboarded"], false);
        assert_eq!(d["workspaceFeatures"]["enabled"], json!([]));

        // Finishing onboarding keeps known bundles once, in a fixed order.
        let d = e
            .run(&e.outsider, SET, json!({ "w": e.outsider_ws, "e": ["team", "bogus", "views", "team"] }))
            .await;
        assert_eq!(d["setWorkspaceFeatures"]["onboarded"], true);
        assert_eq!(d["setWorkspaceFeatures"]["enabled"], json!(["views", "team"]));

        // Turning everything off is allowed and stays onboarded.
        let d = e.run(&e.outsider, SET, json!({ "w": e.outsider_ws, "e": [] })).await;
        assert_eq!(d["setWorkspaceFeatures"]["enabled"], json!([]));
        assert_eq!(d["setWorkspaceFeatures"]["onboarded"], true);
    })
    .await;
}
