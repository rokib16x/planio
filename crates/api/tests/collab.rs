//! Integration tests for the collab group: roles, invites, leave / remove /
//! delete workspace, portfolios, goals, advanced search + saved searches,
//! workspace messages and the Inbox additions.
//!
//! They need a Postgres server: set `PLANIO_TEST_DATABASE_URL` (e.g.
//! `postgres://planio:planio@localhost:5433/`). Each test creates a
//! `planio_collab_*` database with the demo data and drops it afterwards.
//! Without the variable the tests are skipped.

use std::{future::Future, panic::AssertUnwindSafe, time::Duration};

use async_graphql::{Request, Response, Variables};
use futures::{FutureExt, StreamExt};
use planio_api::{PlanioSchema, Viewer, build_schema};
use planio_core::{db::Db, events::EventBus, onboarding, seed};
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
        "planio_collab_{}",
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
        let outsider = new_teammate(&db, "outsider@example.com", "Outsider").await;
        let env = Env {
            schema: build_schema(db.clone(), EventBus::new()),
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

/// A teammate with a personal workspace (like sign-up).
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

    async fn run(&self, viewer: &str, query: &str, vars: Value) -> Value {
        let resp = self.schema.execute(self.req(viewer, query, vars)).await;
        assert!(resp.errors.is_empty(), "{query}\n=> {:?}", resp.errors);
        resp.data.into_json().unwrap()
    }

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

    async fn exec(&self, sql: &str, binds: &[&str]) {
        let mut q = sqlx::query(sqlx::AssertSqlSafe(sql.to_owned()));
        for b in binds {
            q = q.bind(*b);
        }
        q.execute(&self.db).await.unwrap();
    }

    /// Subscribe, run `action` (publishing first with the subscription's own
    /// request id, then another), and return the first event received.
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

    async fn sub_err(&self, viewer: &str, sub: &str, vars: Value) -> String {
        let mut stream = self.schema.execute_stream(self.req(viewer, sub, vars));
        let resp = tokio::time::timeout(Duration::from_secs(10), stream.next())
            .await
            .expect("no response")
            .expect("stream ended");
        code(&resp)
    }

    async fn set_role(&self, viewer: &str, teammate: &str, role: &str) -> Response {
        self.schema
            .execute(self.req(
                viewer,
                SET_ROLE,
                json!({"input": {"workspaceId": self.ws, "teammateId": teammate, "role": role, "requestId": "r"}}),
            ))
            .await
    }

    async fn role(&self, viewer: &str) -> String {
        let d = self
            .run(
                viewer,
                "query($w: ID!) { myWorkspaceRole(workspaceId: $w) }",
                json!({"w": self.ws}),
            )
            .await;
        s(&d["myWorkspaceRole"])
    }

    /// Project tasks of "My Workspace", by id.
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

    async fn projects(&self) -> Vec<String> {
        sqlx::query_scalar("SELECT id FROM projects WHERE workspace_id = $1 ORDER BY name")
            .bind(&self.ws)
            .fetch_all(&self.db)
            .await
            .unwrap()
    }

    async fn invite(&self, viewer: &str, email: &str, role: &str) -> Value {
        let d = self
            .run(
                viewer,
                CREATE_INVITE,
                json!({"input": {"workspaceId": self.ws, "email": email, "role": role, "requestId": "r"}}),
            )
            .await;
        d["createWorkspaceInvite"].clone()
    }
}

const SET_ROLE: &str = "mutation($input: SetWorkspaceMemberRoleInput!) { setWorkspaceMemberRole(input: $input) { teammateId role } }";
const MEMBERS: &str =
    "query($w: ID!) { workspaceMembers(workspaceId: $w) { teammateId name email role } }";
const CREATE_INVITE: &str = "mutation($input: CreateWorkspaceInviteInput!) { createWorkspaceInvite(input: $input) { token path emailSent invite { id email role status } } }";
const ACCEPT: &str = "mutation($t: String!) { acceptWorkspaceInvite(input: { token: $t, requestId: \"r\" }) { id name } }";
const PREVIEW: &str = "query($t: String!) { invitePreview(token: $t) { workspaceName invitedByName email role status } }";
const REMOVE: &str = "mutation($input: RemoveWorkspaceMemberInput!) { removeWorkspaceMember(input: $input) { teammateId reassignedTaskIds unassignedTaskIds } }";
const LEAVE: &str = "mutation($w: ID!) { leaveWorkspace(input: { workspaceId: $w, requestId: \"r\" }) { teammateId } }";
const CREATE_PORTFOLIO: &str = "mutation($input: CreatePortfolioInput!) { createPortfolio(input: $input) { id name ownerId status progress memberIds projects { projectId name status progress totalTasks completedTasks overdueTasks } } }";
const CREATE_GOAL: &str = "mutation($input: CreateGoalInput!) { createGoal(input: $input) { id name progress status progressSource subGoalIds } }";
const UPDATE_GOAL: &str = "mutation($input: UpdateGoalInput!) { updateGoal(input: $input) { id progress status parentGoalId } }";
const LINK_GOAL: &str = "mutation($input: GoalLinkInput!) { linkGoal(input: $input) { id progress tasks { taskId completed } projects { projectId progress } } }";
const GOAL: &str = "query($id: ID!) { goal(id: $id) { id progress status subGoalIds } }";
const SEARCH: &str = "query($w: ID!, $f: TaskSearchInput) { searchTasks(workspaceId: $w, filter: $f) { id name completed assigneeId } }";
const CREATE_MESSAGE: &str = "mutation($input: CreateWorkspaceMessageInput!) { createWorkspaceMessage(input: $input) { id parentId title authorId mentionIds likeTeammateIds replyCount } }";

fn doc(text: &str) -> Value {
    json!({"type": "doc", "content": [{"type": "paragraph", "content": [{"type": "text", "text": text}]}]})
}

#[tokio::test]
async fn roles_matrix() {
    with_env(async |e| {
        assert_eq!(e.role(&e.demo).await, "OWNER");
        assert_eq!(e.role(&e.alex).await, "MEMBER");
        let q = "query($w: ID!) { myWorkspaceRole(workspaceId: $w) }";
        assert_eq!(e.err(&e.outsider, q, json!({"w": e.ws})).await, "FORBIDDEN");
        assert_eq!(e.err(&e.outsider, MEMBERS, json!({"w": e.ws})).await, "FORBIDDEN");
        assert_eq!(e.err("", MEMBERS, json!({"w": e.ws})).await, "UNAUTHENTICATED");

        // Members can't manage roles or invite.
        assert_eq!(code(&e.set_role(&e.alex, &e.sam, "ADMIN").await), "FORBIDDEN");
        let inv = json!({"input": {"workspaceId": e.ws, "email": "x@example.com", "role": "MEMBER", "requestId": "r"}});
        assert_eq!(e.err(&e.alex, CREATE_INVITE, inv.clone()).await, "FORBIDDEN");
        // Legacy membership mutations are admin-only too.
        let wt: String = sqlx::query_scalar("SELECT id FROM workspace_teammates WHERE workspace_id = $1 AND teammate_id = $2")
            .bind(&e.ws)
            .bind(&e.sam)
            .fetch_one(&e.db)
            .await
            .unwrap();
        let legacy = "mutation($input: UpdateWorkspaceTeammateInput!) { updateWorkspaceTeammate(input: $input) { id } }";
        assert_eq!(
            e.err(&e.alex, legacy, json!({"input": {"id": wt, "isOwner": true, "requestId": "r"}})).await,
            "FORBIDDEN"
        );

        // Owner makes alex an admin and sam a guest; the change is broadcast.
        let sub = "subscription($w: ID!, $r: String!) { workspaceMembersChanged(workspaceId: $w, requestId: $r) { kind teammateId member { role } } }";
        let ev = e
            .event(&e.sam, sub, json!({"w": e.ws, "r": "tab-1"}), async {
                assert!(e.set_role(&e.demo, &e.alex, "ADMIN").await.errors.is_empty());
            })
            .await;
        assert_eq!(ev["workspaceMembersChanged"]["kind"], "ROLE_CHANGED");
        assert_eq!(ev["workspaceMembersChanged"]["member"]["role"], "ADMIN");
        let mine = "subscription { myMembershipChanged(requestId: \"tab-1\") { kind workspaceId } }";
        let ev = e
            .event(&e.sam, mine, json!({}), async {
                assert!(e.set_role(&e.alex, &e.sam, "GUEST").await.errors.is_empty());
            })
            .await;
        assert_eq!(ev["myMembershipChanged"]["kind"], "ROLE_CHANGED");
        assert_eq!(e.role(&e.sam).await, "GUEST");

        // Admins can't touch owners or make owners, nor delete the workspace.
        assert_eq!(code(&e.set_role(&e.alex, &e.demo, "MEMBER").await), "FORBIDDEN");
        assert_eq!(code(&e.set_role(&e.alex, &e.sam, "OWNER").await), "FORBIDDEN");
        let del = "mutation($input: DeleteWorkspaceInput!) { deleteWorkspace(input: $input) { id } }";
        assert_eq!(
            e.err(&e.alex, del, json!({"input": {"workspaceId": e.ws, "confirmName": "My Workspace", "requestId": "r"}})).await,
            "FORBIDDEN"
        );
        // …but can invite and rename.
        e.invite(&e.alex, "x@example.com", "MEMBER").await;
        let rename = "mutation($input: UpdateWorkspaceInput!) { updateWorkspace(input: $input) { name } }";
        e.run(&e.alex, rename, json!({"input": {"id": e.ws, "name": "Renamed", "requestId": "r"}})).await;
        e.run(&e.alex, rename, json!({"input": {"id": e.ws, "name": "My Workspace", "requestId": "r"}})).await;
        let desc = json!({"input": {"id": e.ws, "description": doc("hi"), "requestId": "r"}});

        // Guests: read, reply, like, comment, save searches; no creating.
        assert_eq!(e.err(&e.sam, rename, json!({"input": {"id": e.ws, "name": "X", "requestId": "r"}})).await, "FORBIDDEN");
        assert_eq!(e.err(&e.sam, rename, desc.clone()).await, "FORBIDDEN");
        e.run(&e.sam, MEMBERS, json!({"w": e.ws})).await;
        let pf = json!({"input": {"workspaceId": e.ws, "name": "P", "requestId": "r"}});
        assert_eq!(e.err(&e.sam, CREATE_PORTFOLIO, pf.clone()).await, "FORBIDDEN");
        let goal = json!({"input": {"workspaceId": e.ws, "name": "G", "requestId": "r"}});
        assert_eq!(e.err(&e.sam, CREATE_GOAL, goal.clone()).await, "FORBIDDEN");
        let thread = json!({"input": {"workspaceId": e.ws, "title": "T", "body": doc("x"), "requestId": "r"}});
        assert_eq!(e.err(&e.sam, CREATE_MESSAGE, thread.clone()).await, "FORBIDDEN");
        let t = e.run(&e.alex, CREATE_MESSAGE, thread).await;
        let tid = s(&t["createWorkspaceMessage"]["id"]);
        e.run(&e.sam, CREATE_MESSAGE, json!({"input": {"workspaceId": e.ws, "parentId": tid, "body": doc("reply"), "requestId": "r"}})).await;
        e.run(
            &e.sam,
            "mutation($n: String!, $w: ID!) { createSavedSearch(input: { workspaceId: $w, name: $n, filters: {}, requestId: \"r\" }) { id } }",
            json!({"w": e.ws, "n": "Mine"}),
        )
        .await;
        // Members can.
        e.run(&e.alex, CREATE_PORTFOLIO, pf).await;
        e.run(&e.alex, CREATE_GOAL, goal).await;
        e.run(&e.alex, rename, desc).await;

        // The last owner can't be demoted; a second owner can be.
        assert_eq!(code(&e.set_role(&e.demo, &e.demo, "ADMIN").await), "BAD_USER_INPUT");
        assert!(e.set_role(&e.demo, &e.alex, "OWNER").await.errors.is_empty());
        assert!(e.set_role(&e.alex, &e.demo, "ADMIN").await.errors.is_empty());
        assert_eq!(e.role(&e.demo).await, "ADMIN");
        assert_eq!(code(&e.set_role(&e.alex, &e.alex, "MEMBER").await), "BAD_USER_INPUT");
    })
    .await;
}

#[tokio::test]
async fn invites() {
    with_env(async |e| {
        let d = e.invite(&e.demo, "  New.Person@Example.com ", "GUEST").await;
        let token = s(&d["token"]);
        assert_eq!(s(&d["path"]), format!("/invite/{token}"));
        assert_eq!(d["emailSent"], false);
        assert_eq!(d["invite"]["email"], "new.person@example.com");
        assert_eq!(d["invite"]["status"], "PENDING");

        // The preview works without signing in.
        let p = e.run("", PREVIEW, json!({"t": token})).await;
        assert_eq!(p["invitePreview"]["workspaceName"], "My Workspace");
        assert_eq!(p["invitePreview"]["invitedByName"], "Demo User");
        assert_eq!(p["invitePreview"]["role"], "GUEST");
        assert_eq!(e.err("", PREVIEW, json!({"t": "nope"})).await, "NOT_FOUND");
        // Accepting needs a session…
        assert_eq!(e.err("", ACCEPT, json!({"t": token})).await, "UNAUTHENTICATED");
        // …with the invited email.
        assert_eq!(e.err(&e.outsider, ACCEPT, json!({"t": token})).await, "FORBIDDEN");

        // Pending invites list (admins only).
        let list = "query($w: ID!) { workspaceInvites(workspaceId: $w) { id email status } }";
        let l = e.run(&e.demo, list, json!({"w": e.ws})).await;
        assert_eq!(l["workspaceInvites"].as_array().unwrap().len(), 1);
        assert_eq!(e.err(&e.alex, list, json!({"w": e.ws})).await, "FORBIDDEN");

        // A new user signs up with that email and accepts; the members hear it.
        let newbie = new_teammate(&e.db, "new.person@example.com", "New Person").await;
        let sub = "subscription($w: ID!, $r: String!) { workspaceMembersChanged(workspaceId: $w, requestId: $r) { kind teammateId member { role name } } }";
        let ev = e
            .event(&e.alex, sub, json!({"w": e.ws, "r": "tab-1"}), async {
                let d = e.run(&newbie, ACCEPT, json!({"t": token})).await;
                assert_eq!(d["acceptWorkspaceInvite"]["id"], json!(e.ws));
            })
            .await;
        assert_eq!(ev["workspaceMembersChanged"]["kind"], "JOINED");
        assert_eq!(ev["workspaceMembersChanged"]["teammateId"], json!(newbie));
        assert_eq!(ev["workspaceMembersChanged"]["member"]["role"], "GUEST");
        assert_eq!(e.role(&newbie).await, "GUEST");
        // My Tasks defaults were created.
        assert_eq!(
            e.count("SELECT count(*) FROM teammate_task_sections WHERE workspace_id = $1 AND teammate_id = $2", &[&e.ws, &newbie]).await,
            2
        );
        // Accepting again is harmless; the invite is used up for others.
        e.run(&newbie, ACCEPT, json!({"t": token})).await;
        assert_eq!(e.run("", PREVIEW, json!({"t": token})).await["invitePreview"]["status"], "ACCEPTED");
        let l = e.run(&e.demo, list, json!({"w": e.ws})).await;
        assert!(l["workspaceInvites"].as_array().unwrap().is_empty());

        // An existing user accepts.
        let token = s(&e.invite(&e.demo, "outsider@example.com", "MEMBER").await["token"]);
        e.run(&e.outsider, ACCEPT, json!({"t": token})).await;
        assert_eq!(e.role(&e.outsider).await, "MEMBER");

        // Members can't be invited again.
        let inv = json!({"input": {"workspaceId": e.ws, "email": "ALEX.RIVERA@planio.dev", "role": "MEMBER", "requestId": "r"}});
        assert_eq!(e.err(&e.demo, CREATE_INVITE, inv).await, "CONFLICT");
        let inv = json!({"input": {"workspaceId": e.ws, "email": "not-an-email", "role": "MEMBER", "requestId": "r"}});
        assert_eq!(e.err(&e.demo, CREATE_INVITE, inv).await, "BAD_USER_INPUT");
        let inv = json!({"input": {"workspaceId": e.ws, "email": "o@example.com", "role": "OWNER", "requestId": "r"}});
        assert_eq!(e.err(&e.demo, CREATE_INVITE, inv).await, "BAD_USER_INPUT");

        // Revoked.
        let d = e.invite(&e.demo, "late@example.com", "MEMBER").await;
        let late = new_teammate(&e.db, "late@example.com", "Late").await;
        let revoke = "mutation($id: ID!) { revokeWorkspaceInvite(input: { id: $id, requestId: \"r\" }) { status } }";
        assert_eq!(e.err(&e.alex, revoke, json!({"id": d["invite"]["id"]})).await, "FORBIDDEN");
        let r = e.run(&e.demo, revoke, json!({"id": d["invite"]["id"]})).await;
        assert_eq!(r["revokeWorkspaceInvite"]["status"], "REVOKED");
        assert_eq!(e.err(&late, ACCEPT, json!({"t": d["token"]})).await, "BAD_USER_INPUT");

        // Re-inviting replaces the old link; expired links fail.
        let first = s(&e.invite(&e.demo, "late@example.com", "MEMBER").await["token"]);
        let second = s(&e.invite(&e.demo, "late@example.com", "MEMBER").await["token"]);
        assert_eq!(e.err(&late, ACCEPT, json!({"t": first})).await, "BAD_USER_INPUT");
        e.exec("UPDATE workspace_invites SET expires_at = now() - interval '1 minute' WHERE accepted_at IS NULL AND revoked_at IS NULL", &[]).await;
        assert_eq!(e.run("", PREVIEW, json!({"t": second})).await["invitePreview"]["status"], "EXPIRED");
        assert_eq!(e.err(&late, ACCEPT, json!({"t": second})).await, "BAD_USER_INPUT");
        assert_eq!(e.err(&late, MEMBERS, json!({"w": e.ws})).await, "FORBIDDEN");
    })
    .await;
}

#[tokio::test]
async fn leave_remove_and_delete_workspace() {
    with_env(async |e| {
        // Give sam and alex two tasks each.
        let tasks = e.tasks(4).await;
        let assign = "mutation($input: AssignTaskInput!) { assignTask(input: $input) { task { id } } }";
        for (i, t) in tasks.iter().enumerate() {
            let who = if i < 2 { &e.sam } else { &e.alex };
            e.run(&e.demo, assign, json!({"input": {"id": t, "assigneeId": who, "workspaceId": e.ws, "requestId": "r"}})).await;
        }

        // Members can't remove; reassigning needs a member.
        let input = |who: &str, to: Option<&str>| json!({"input": {"workspaceId": e.ws, "teammateId": who, "reassignToId": to, "requestId": "r"}});
        assert_eq!(e.err(&e.alex, REMOVE, input(&e.sam, None)).await, "FORBIDDEN");
        assert_eq!(e.err(&e.demo, REMOVE, input(&e.sam, Some(&e.outsider))).await, "BAD_USER_INPUT");

        // Remove sam, reassigning to alex; sam hears it, others see the task moves.
        let mine = "subscription { myMembershipChanged(requestId: \"tab-1\") { kind workspaceId } }";
        let ev = e
            .event(&e.sam, mine, json!({}), async {
                let d = e.run(&e.demo, REMOVE, input(&e.sam, Some(&e.alex))).await;
                assert_eq!(d["removeWorkspaceMember"]["reassignedTaskIds"].as_array().unwrap().len(), 2);
            })
            .await;
        assert_eq!(ev["myMembershipChanged"]["kind"], "REMOVED");
        assert!(e.count("SELECT count(*) FROM tasks WHERE assignee_id = $1", &[&e.alex]).await >= 4);
        assert_eq!(e.count("SELECT count(*) FROM teammate_tasks WHERE teammate_id = $1 AND workspace_id = $2", &[&e.sam, &e.ws]).await, 0);
        assert_eq!(e.err(&e.sam, MEMBERS, json!({"w": e.ws})).await, "FORBIDDEN");

        // Remove alex without reassigning: their tasks are unassigned.
        let n = e.count("SELECT count(*) FROM tasks t JOIN teammate_tasks tt ON tt.task_id = t.id WHERE tt.workspace_id = $1 AND t.assignee_id = $2", &[&e.ws, &e.alex]).await;
        let d = e.run(&e.demo, REMOVE, input(&e.alex, None)).await;
        assert_eq!(d["removeWorkspaceMember"]["unassignedTaskIds"].as_array().unwrap().len() as i64, n);
        for t in &tasks {
            assert_eq!(e.count("SELECT count(*) FROM tasks WHERE id = $1 AND assignee_id IS NULL", &[t]).await, 1);
        }

        // Leaving: not the last owner, not your only workspace.
        assert_eq!(e.err(&e.demo, LEAVE, json!({"w": e.ws})).await, "BAD_USER_INPUT");
        let token = s(&e.invite(&e.demo, "outsider@example.com", "MEMBER").await["token"]);
        e.run(&e.outsider, ACCEPT, json!({"t": token})).await;
        e.run(&e.outsider, LEAVE, json!({"w": e.ws})).await;
        assert_eq!(e.err(&e.outsider, MEMBERS, json!({"w": e.ws})).await, "FORBIDDEN");
        let own_ws: String = sqlx::query_scalar("SELECT workspace_id FROM workspace_teammates WHERE teammate_id = $1")
            .bind(&e.outsider)
            .fetch_one(&e.db)
            .await
            .unwrap();
        assert_eq!(e.err(&e.outsider, LEAVE, json!({"w": own_ws})).await, "BAD_USER_INPUT");

        // Delete: owners only, typed confirmation, not the only workspace.
        let del = "mutation($input: DeleteWorkspaceInput!) { deleteWorkspace(input: $input) { id name restoreUntil } }";
        let del_in = |name: &str| json!({"input": {"workspaceId": e.ws, "confirmName": name, "requestId": "r"}});
        assert_eq!(e.err(&e.demo, del, del_in("My Workspace")).await, "BAD_USER_INPUT");
        let create = "mutation($input: CreateWorkspaceInput!) { createWorkspace(input: $input) { id } }";
        e.run(&e.demo, create, json!({"input": {"name": "Second", "createdBy": e.demo, "requestId": "r"}})).await;
        assert_eq!(e.err(&e.demo, del, del_in("my workspace")).await, "BAD_USER_INPUT");
        let d = e.run(&e.demo, del, del_in("My Workspace")).await;
        assert_eq!(d["deleteWorkspace"]["name"], "My Workspace");
        let mine_q = "query($t: ID!) { workspaces(where: { hasWorkspaceTeammatesWith: [{ teammateID: $t }] }) { edges { node { id } } } }";
        let w = e.run(&e.demo, mine_q, json!({"t": e.demo})).await;
        assert!(!w.to_string().contains(&e.ws));
        assert_eq!(e.err(&e.demo, MEMBERS, json!({"w": e.ws})).await, "FORBIDDEN");
        let deleted = "{ deletedWorkspaces { id name } }";
        let l = e.run(&e.demo, deleted, json!({})).await;
        assert_eq!(l["deletedWorkspaces"][0]["id"], json!(e.ws));
        assert!(e.run(&e.outsider, deleted, json!({})).await["deletedWorkspaces"].as_array().unwrap().is_empty());

        // Restore (owners at deletion time, within 30 days).
        let restore = "mutation($w: ID!) { restoreWorkspace(input: { workspaceId: $w, requestId: \"r\" }) { id name } }";
        assert_eq!(e.err(&e.outsider, restore, json!({"w": e.ws})).await, "FORBIDDEN");
        e.run(&e.demo, restore, json!({"w": e.ws})).await;
        assert_eq!(e.role(&e.demo).await, "OWNER");
        assert!(e.run(&e.demo, deleted, json!({})).await["deletedWorkspaces"].as_array().unwrap().is_empty());
        // Past the restore window it stays deleted.
        e.run(&e.demo, del, del_in("My Workspace")).await;
        e.exec("UPDATE workspace_deletions SET restore_until = now() - interval '1 day'", &[]).await;
        assert_eq!(e.err(&e.demo, restore, json!({"w": e.ws})).await, "BAD_USER_INPUT");
    })
    .await;
}

#[tokio::test]
async fn portfolios() {
    with_env(async |e| {
        let projects = e.projects().await;
        let d = e
            .run(
                &e.alex,
                CREATE_PORTFOLIO,
                json!({"input": {"workspaceId": e.ws, "name": "  Q4 launches ", "projectIds": [projects[0], projects[1]], "requestId": "r"}}),
            )
            .await;
        let p = &d["createPortfolio"];
        let id = s(&p["id"]);
        assert_eq!(p["name"], "Q4 launches");
        assert_eq!(p["ownerId"], json!(e.alex));
        assert_eq!(p["memberIds"], json!([e.alex]));
        assert_eq!(p["projects"].as_array().unwrap().len(), 2);
        // Progress = completed / total tasks of its projects.
        let total: i64 = p["projects"].as_array().unwrap().iter().map(|x| x["totalTasks"].as_i64().unwrap()).sum();
        let done: i64 = p["projects"].as_array().unwrap().iter().map(|x| x["completedTasks"].as_i64().unwrap()).sum();
        let expect = if total == 0 { 0.0 } else { (done as f64 * 1000.0 / total as f64).round() / 10.0 };
        assert_eq!(p["progress"].as_f64().unwrap(), expect);

        // Status: overdue task → AT_RISK; project past due → OFF_TRACK; all done → COMPLETE.
        let first = &projects[0];
        e.exec("UPDATE tasks SET completed = false, due_date = now() - interval '2 days' WHERE id IN (SELECT task_id FROM project_tasks WHERE project_id = $1)", &[first]).await;
        e.exec("UPDATE projects SET due_date = NULL WHERE id = $1", &[first]).await;
        let q = "query($id: ID!) { portfolio(id: $id) { status progress projects { projectId status overdueTasks } } }";
        let r = e.run(&e.sam, q, json!({"id": id})).await;
        assert_eq!(r["portfolio"]["projects"][0]["status"], "AT_RISK");
        e.exec("UPDATE projects SET due_date = now() - interval '1 day' WHERE id = $1", &[first]).await;
        let r = e.run(&e.sam, q, json!({"id": id})).await;
        assert_eq!(r["portfolio"]["projects"][0]["status"], "OFF_TRACK");
        assert_eq!(r["portfolio"]["status"], "OFF_TRACK");
        e.exec("UPDATE tasks SET completed = true WHERE id IN (SELECT task_id FROM project_tasks WHERE project_id = $1)", &[first]).await;
        let r = e.run(&e.sam, q, json!({"id": id})).await;
        assert_eq!(r["portfolio"]["projects"][0]["status"], "COMPLETE");

        // Add / remove projects and members; live event to other members.
        let sub = "subscription($w: ID!, $r: String!) { portfolioChanged(workspaceId: $w, requestId: $r) { id deleted portfolio { projects { projectId } memberIds } } }";
        let ev = e
            .event(&e.sam, sub, json!({"w": e.ws, "r": "tab-1"}), async {
                let m = "mutation($input: PortfolioProjectInput!) { addPortfolioProject(input: $input) { id } }";
                e.run(&e.alex, m, json!({"input": {"portfolioId": id, "projectId": projects[2], "requestId": "tab-2"}})).await;
            })
            .await;
        assert_eq!(ev["portfolioChanged"]["portfolio"]["projects"].as_array().unwrap().len(), 3);
        let rm = "mutation($input: PortfolioProjectInput!) { removePortfolioProject(input: $input) { projects { projectId } } }";
        let r = e.run(&e.alex, rm, json!({"input": {"portfolioId": id, "projectId": projects[0], "requestId": "r"}})).await;
        assert_eq!(r["removePortfolioProject"]["projects"].as_array().unwrap().len(), 2);
        let add_m = "mutation($input: PortfolioMemberInput!) { addPortfolioMember(input: $input) { memberIds } }";
        let r = e.run(&e.alex, add_m, json!({"input": {"portfolioId": id, "teammateId": e.sam, "requestId": "r"}})).await;
        assert_eq!(r["addPortfolioMember"]["memberIds"].as_array().unwrap().len(), 2);
        assert_eq!(e.err(&e.alex, add_m, json!({"input": {"portfolioId": id, "teammateId": e.outsider, "requestId": "r"}})).await, "BAD_USER_INPUT");

        // Only admins, the owner or the creator edit; members of the workspace read.
        let upd = "mutation($input: UpdatePortfolioInput!) { updatePortfolio(input: $input) { name ownerId dueDate } }";
        assert_eq!(e.err(&e.sam, upd, json!({"input": {"id": id, "name": "x", "requestId": "r"}})).await, "FORBIDDEN");
        let r = e.run(&e.demo, upd, json!({"input": {"id": id, "ownerId": e.sam, "dueDate": "2026-12-31T00:00:00Z", "requestId": "r"}})).await;
        assert_eq!(r["updatePortfolio"]["ownerId"], json!(e.sam));
        assert_eq!(r["updatePortfolio"]["dueDate"], "2026-12-31T00:00:00Z");
        let r = e.run(&e.sam, upd, json!({"input": {"id": id, "dueDate": null, "requestId": "r"}})).await;
        assert_eq!(r["updatePortfolio"]["dueDate"], Value::Null);
        assert_eq!(e.err(&e.outsider, q, json!({"id": id})).await, "FORBIDDEN");
        let list = "query($w: ID!) { portfolios(workspaceId: $w) { id } }";
        assert_eq!(e.run(&e.sam, list, json!({"w": e.ws})).await["portfolios"].as_array().unwrap().len(), 1);

        let del = "mutation($id: ID!) { deletePortfolio(input: { id: $id, requestId: \"r\" }) }";
        e.run(&e.alex, del, json!({"id": id})).await;
        assert_eq!(e.err(&e.alex, q, json!({"id": id})).await, "NOT_FOUND");
    })
    .await;
}

#[tokio::test]
async fn goals_progress() {
    with_env(async |e| {
        let mk = |name: &str, extra: Value| {
            let mut input = json!({"workspaceId": e.ws, "name": name, "requestId": "r"});
            input.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            json!({"input": input})
        };
        let root = e.run(&e.alex, CREATE_GOAL, mk("Grow", json!({"progressSource": "SUB_GOALS", "timePeriod": "Q4 2026"}))).await;
        let root = s(&root["createGoal"]["id"]);
        let manual = e
            .run(&e.alex, CREATE_GOAL, mk("Manual", json!({"parentGoalId": root, "progressSource": "MANUAL", "manualProgress": 40.0})))
            .await;
        assert_eq!(manual["createGoal"]["progress"], 40.0);
        let manual = s(&manual["createGoal"]["id"]);
        let by_tasks = e.run(&e.alex, CREATE_GOAL, mk("Tasks", json!({"parentGoalId": root, "progressSource": "TASKS"}))).await;
        let by_tasks = s(&by_tasks["createGoal"]["id"]);

        // TASKS: share of linked tasks completed.
        let tasks = e.tasks(2).await;
        e.exec("UPDATE tasks SET completed = (id = $1) WHERE id IN ($1, $2)", &[&tasks[0], &tasks[1]]).await;
        for t in &tasks {
            e.run(&e.alex, LINK_GOAL, json!({"input": {"goalId": by_tasks, "taskId": t, "requestId": "r"}})).await;
        }
        let g = e.run(&e.sam, GOAL, json!({"id": by_tasks})).await;
        assert_eq!(g["goal"]["progress"], 50.0);
        // SUB_GOALS: average of children (40 and 50).
        let g = e.run(&e.sam, GOAL, json!({"id": root})).await;
        assert_eq!(g["goal"]["progress"], 45.0);
        assert_eq!(g["goal"]["subGoalIds"].as_array().unwrap().len(), 2);

        // PROJECTS: average project completion.
        // A project without the linked tasks.
        let project: String = sqlx::query_scalar(
            "SELECT id FROM projects p WHERE workspace_id = $1 AND NOT EXISTS \
             (SELECT 1 FROM project_tasks pt WHERE pt.project_id = p.id AND pt.task_id IN ($2, $3)) ORDER BY id LIMIT 1",
        )
        .bind(&e.ws)
        .bind(&tasks[0])
        .bind(&tasks[1])
        .fetch_one(&e.db)
        .await
        .unwrap();
        let project = &project;
        e.exec("UPDATE tasks SET completed = true WHERE id IN (SELECT task_id FROM project_tasks WHERE project_id = $1)", &[project]).await;
        let d = e
            .run(&e.alex, UPDATE_GOAL, json!({"input": {"id": manual, "progressSource": "PROJECTS", "requestId": "r"}}))
            .await;
        assert_eq!(d["updateGoal"]["progress"], 0.0);
        let d = e.run(&e.alex, LINK_GOAL, json!({"input": {"goalId": manual, "projectId": project, "requestId": "r"}})).await;
        assert_eq!(d["linkGoal"]["progress"], 100.0);
        let g = e.run(&e.sam, GOAL, json!({"id": root})).await;
        assert_eq!(g["goal"]["progress"], 75.0);

        // Validation: no cycles, known statuses, progress in range, one link kind.
        let cyc = json!({"input": {"id": root, "parentGoalId": manual, "requestId": "r"}});
        assert_eq!(e.err(&e.alex, UPDATE_GOAL, cyc).await, "BAD_USER_INPUT");
        let bad = json!({"input": {"id": root, "status": "GREAT", "requestId": "r"}});
        assert_eq!(e.err(&e.alex, UPDATE_GOAL, bad).await, "BAD_USER_INPUT");
        let bad = json!({"input": {"id": root, "manualProgress": 120.0, "requestId": "r"}});
        assert_eq!(e.err(&e.alex, UPDATE_GOAL, bad).await, "BAD_USER_INPUT");
        let bad = json!({"input": {"goalId": root, "requestId": "r"}});
        assert_eq!(e.err(&e.alex, LINK_GOAL, bad).await, "BAD_USER_INPUT");

        // Permissions: sam (member, not owner/creator) can't edit but can comment;
        // status updates need edit rights. Updates are broadcast.
        let st = json!({"input": {"id": root, "status": "AT_RISK", "requestId": "r"}});
        assert_eq!(e.err(&e.sam, UPDATE_GOAL, st).await, "FORBIDDEN");
        let upd = "mutation($input: CreateGoalUpdateInput!) { createGoalUpdate(input: $input) { id status body teammateId } }";
        let st = json!({"input": {"goalId": root, "status": "AT_RISK", "body": "slipping", "requestId": "r"}});
        assert_eq!(e.err(&e.sam, upd, st.clone()).await, "FORBIDDEN");
        let sub = "subscription($w: ID!, $r: String!) { goalChanged(workspaceId: $w, requestId: $r) { id updatesChanged goal { status } } }";
        let ev = e
            .event(&e.sam, sub, json!({"w": e.ws, "r": "tab-1"}), async {
                e.run(&e.alex, upd, st).await;
            })
            .await;
        assert_eq!(ev["goalChanged"]["updatesChanged"], true);
        assert_eq!(ev["goalChanged"]["goal"]["status"], "AT_RISK");
        e.run(&e.sam, upd, json!({"input": {"goalId": root, "body": "Nice", "requestId": "r"}})).await;
        let ups = e
            .run(&e.sam, "query($g: ID!) { goalUpdates(goalId: $g) { body status } }", json!({"g": root}))
            .await;
        assert_eq!(ups["goalUpdates"].as_array().unwrap().len(), 2);
        assert_eq!(ups["goalUpdates"][1]["status"], Value::Null);
        assert_eq!(e.err(&e.outsider, GOAL, json!({"id": root})).await, "FORBIDDEN");

        // Deleting a goal deletes its sub-goals.
        let del = "mutation($id: ID!) { deleteGoal(input: { id: $id, requestId: \"r\" }) }";
        e.run(&e.alex, del, json!({"id": root})).await;
        let list = e.run(&e.alex, "query($w: ID!) { goals(workspaceId: $w) { id } }", json!({"w": e.ws})).await;
        assert!(list["goals"].as_array().unwrap().is_empty());
    })
    .await;
}

#[tokio::test]
async fn search_filters_and_saved_searches() {
    with_env(async |e| {
        let tasks = e.tasks(3).await;
        let projects = e.projects().await;
        let ids = |d: &Value| -> Vec<String> {
            d["searchTasks"].as_array().unwrap().iter().map(|t| s(&t["id"])).collect()
        };
        e.exec("UPDATE tasks SET name = 'Zebra crossing plan', completed = false, due_date = '2030-01-10T00:00:00Z', assignee_id = $2, created_by = $2 WHERE id = $1", &[&tasks[0], &e.sam]).await;
        e.exec("UPDATE tasks SET name = 'zebra stripes', completed = true, due_date = '2030-02-10T00:00:00Z' WHERE id = $1", &[&tasks[1]]).await;

        // Text (name, case-insensitive).
        let d = e.run(&e.alex, SEARCH, json!({"w": e.ws, "f": {"text": "ZEBRA"}})).await;
        let mut found = ids(&d);
        found.sort();
        let mut want = vec![tasks[0].clone(), tasks[1].clone()];
        want.sort();
        assert_eq!(found, want);
        // Completed / incomplete.
        let d = e.run(&e.alex, SEARCH, json!({"w": e.ws, "f": {"text": "zebra", "completed": false}})).await;
        assert_eq!(ids(&d), vec![tasks[0].clone()]);
        // Assignee and creator.
        let d = e.run(&e.alex, SEARCH, json!({"w": e.ws, "f": {"text": "zebra", "assigneeIds": [e.sam]}})).await;
        assert_eq!(ids(&d), vec![tasks[0].clone()]);
        let d = e.run(&e.alex, SEARCH, json!({"w": e.ws, "f": {"text": "zebra", "createdByIds": [e.sam]}})).await;
        assert_eq!(ids(&d), vec![tasks[0].clone()]);
        // Due date range.
        let d = e
            .run(&e.alex, SEARCH, json!({"w": e.ws, "f": {"dueFrom": "2030-02-01T00:00:00Z", "dueTo": "2030-02-28T00:00:00Z"}}))
            .await;
        assert_eq!(ids(&d), vec![tasks[1].clone()]);
        // Project and section.
        let project: String = sqlx::query_scalar("SELECT project_id FROM project_tasks WHERE task_id = $1").bind(&tasks[0]).fetch_one(&e.db).await.unwrap();
        let section: String = sqlx::query_scalar("SELECT project_task_section_id FROM project_tasks WHERE task_id = $1").bind(&tasks[0]).fetch_one(&e.db).await.unwrap();
        let d = e.run(&e.alex, SEARCH, json!({"w": e.ws, "f": {"projectIds": [project]}})).await;
        assert!(ids(&d).contains(&tasks[0]));
        let n = e.count("SELECT count(*) FROM project_tasks pt JOIN tasks t ON t.id = pt.task_id WHERE pt.project_id = $1", &[&project]).await;
        assert_eq!(ids(&d).len() as i64, n);
        let d = e.run(&e.alex, SEARCH, json!({"w": e.ws, "f": {"sectionIds": [section]}})).await;
        assert!(ids(&d).contains(&tasks[0]));
        assert!(projects.contains(&project));
        // Tags and priority.
        let tag: String = sqlx::query_scalar("SELECT id FROM tags WHERE workspace_id = $1 LIMIT 1").bind(&e.ws).fetch_one(&e.db).await.unwrap();
        e.exec("DELETE FROM task_tags WHERE tag_id = $1", &[&tag]).await;
        e.exec("INSERT INTO task_tags (id, tag_id, task_id) VALUES ('0ATtest1', $1, $2)", &[&tag, &tasks[2]]).await;
        let d = e.run(&e.alex, SEARCH, json!({"w": e.ws, "f": {"tagIds": [tag]}})).await;
        assert_eq!(ids(&d), vec![tasks[2].clone()]);
        let high: String = sqlx::query_scalar("SELECT id FROM task_priorities WHERE priority_type = 'HIGH' LIMIT 1").fetch_one(&e.db).await.unwrap();
        e.exec("UPDATE tasks SET task_priority_id = NULL WHERE task_priority_id = $1", &[&high]).await;
        e.exec("UPDATE tasks SET task_priority_id = $1 WHERE id = $2", &[&high, &tasks[1]]).await;
        let d = e.run(&e.alex, SEARCH, json!({"w": e.ws, "f": {"priorities": ["HIGH"]}})).await;
        assert_eq!(ids(&d), vec![tasks[1].clone()]);
        assert_eq!(e.err(&e.alex, SEARCH, json!({"w": e.ws, "f": {"priorities": ["URGENT"]}})).await, "BAD_USER_INPUT");
        // Unassigned.
        let d = e.run(&e.alex, SEARCH, json!({"w": e.ws, "f": {"unassigned": true}})).await;
        let rows = d["searchTasks"].as_array().unwrap();
        assert!(!rows.is_empty());
        assert!(rows.iter().all(|t| t["assigneeId"] == ""));
        // Outsiders can't search the workspace; their own tasks aren't visible to others.
        assert_eq!(e.err(&e.outsider, SEARCH, json!({"w": e.ws, "f": {}})).await, "FORBIDDEN");

        // Calendar.
        let cal = "query($w: ID!, $f: Time!, $t: Time!) { workspaceCalendarTasks(workspaceId: $w, from: $f, to: $t) { id } }";
        let d = e.run(&e.alex, cal, json!({"w": e.ws, "f": "2030-01-01T00:00:00Z", "t": "2030-01-31T23:59:59Z"})).await;
        assert_eq!(d["workspaceCalendarTasks"][0]["id"], json!(tasks[0]));
        assert_eq!(e.err(&e.alex, cal, json!({"w": e.ws, "f": "2030-01-01T00:00:00Z", "t": "2032-01-31T00:00:00Z"})).await, "BAD_USER_INPUT");

        // Saved searches: per teammate, live across tabs.
        let create = "mutation($input: CreateSavedSearchInput!) { createSavedSearch(input: $input) { id name filters } }";
        let sub = "subscription($w: ID!, $r: String!) { savedSearchChanged(workspaceId: $w, requestId: $r) { id deleted savedSearch { name } } }";
        let filters = json!({"text": "zebra", "completed": false, "assigneeIds": [e.sam]});
        let ev = e
            .event(&e.alex, sub, json!({"w": e.ws, "r": "tab-1"}), async {
                e.run(&e.alex, create, json!({"input": {"workspaceId": e.ws, "name": "Zebras", "filters": filters, "requestId": "tab-2"}})).await;
            })
            .await;
        assert_eq!(ev["savedSearchChanged"]["savedSearch"]["name"], "Zebras");
        let list = "query($w: ID!) { savedSearches(workspaceId: $w) { id name filters } }";
        let l = e.run(&e.alex, list, json!({"w": e.ws})).await;
        let saved = &l["savedSearches"][0];
        assert_eq!(saved["filters"]["text"], "zebra");
        // Re-running the stored filters gives the same results.
        let d = e.run(&e.alex, SEARCH, json!({"w": e.ws, "f": saved["filters"]})).await;
        assert_eq!(ids(&d), vec![tasks[0].clone()]);
        assert!(e.run(&e.sam, list, json!({"w": e.ws})).await["savedSearches"].as_array().unwrap().is_empty());
        let id = s(&saved["id"]);
        let del = "mutation($id: ID!) { deleteSavedSearch(input: { id: $id, requestId: \"r\" }) }";
        assert_eq!(e.err(&e.sam, del, json!({"id": id})).await, "FORBIDDEN");
        let bad = json!({"input": {"workspaceId": e.ws, "name": "Bad", "filters": {"completed": "yes"}, "requestId": "r"}});
        assert_eq!(e.err(&e.alex, create, bad).await, "BAD_USER_INPUT");
        let upd = "mutation($input: UpdateSavedSearchInput!) { updateSavedSearch(input: $input) { name } }";
        let r = e.run(&e.alex, upd, json!({"input": {"id": id, "name": "Stripes", "requestId": "r"}})).await;
        assert_eq!(r["updateSavedSearch"]["name"], "Stripes");
        e.run(&e.alex, del, json!({"id": id})).await;
        assert!(e.run(&e.alex, list, json!({"w": e.ws})).await["savedSearches"].as_array().unwrap().is_empty());
    })
    .await;
}

#[tokio::test]
async fn messages() {
    with_env(async |e| {
        let body = json!({"type": "doc", "content": [{"type": "paragraph", "content": [
            {"type": "text", "text": "Kickoff "},
            {"type": "mention", "attrs": {"mentionId": e.sam, "mentionType": "1"}}
        ]}]});
        // Threads need a title and a body.
        let empty = json!({"input": {"workspaceId": e.ws, "title": "x", "body": {"type": "doc", "content": []}, "requestId": "r"}});
        assert_eq!(e.err(&e.alex, CREATE_MESSAGE, empty).await, "BAD_USER_INPUT");
        let untitled = json!({"input": {"workspaceId": e.ws, "title": " ", "body": doc("x"), "requestId": "r"}});
        assert_eq!(e.err(&e.alex, CREATE_MESSAGE, untitled).await, "BAD_USER_INPUT");

        let sub = "subscription($w: ID!, $r: String!) { workspaceMessageChanged(workspaceId: $w, requestId: $r) { id threadId deleted message { title mentionIds } } }";
        let mut thread = String::new();
        let ev = e
            .event(&e.sam, sub, json!({"w": e.ws, "r": "tab-1"}), async {
                let d = e
                    .run(&e.alex, CREATE_MESSAGE, json!({"input": {"workspaceId": e.ws, "title": "Kickoff", "body": body, "requestId": "tab-2"}}))
                    .await;
                thread = s(&d["createWorkspaceMessage"]["id"]);
                assert_eq!(d["createWorkspaceMessage"]["mentionIds"], json!([e.sam]));
            })
            .await;
        assert_eq!(ev["workspaceMessageChanged"]["message"]["title"], "Kickoff");
        assert_eq!(ev["workspaceMessageChanged"]["threadId"], json!(thread));

        // Replies and likes.
        let reply = e
            .run(&e.sam, CREATE_MESSAGE, json!({"input": {"workspaceId": e.ws, "parentId": thread, "body": doc("On it"), "requestId": "r"}}))
            .await;
        let reply = s(&reply["createWorkspaceMessage"]["id"]);
        let nested = json!({"input": {"workspaceId": e.ws, "parentId": reply, "body": doc("x"), "requestId": "r"}});
        assert_eq!(e.err(&e.sam, CREATE_MESSAGE, nested).await, "BAD_USER_INPUT");
        let like = "mutation($id: ID!, $l: Boolean!) { likeWorkspaceMessage(input: { id: $id, liked: $l, requestId: \"r\" }) { likeTeammateIds } }";
        let d = e.run(&e.demo, like, json!({"id": thread, "l": true})).await;
        assert_eq!(d["likeWorkspaceMessage"]["likeTeammateIds"], json!([e.demo]));
        e.run(&e.demo, like, json!({"id": thread, "l": true})).await;
        let q = "query($id: ID!) { workspaceMessageThread(id: $id) { thread { replyCount likeTeammateIds } replies { id authorId } } }";
        let t = e.run(&e.alex, q, json!({"id": thread})).await;
        assert_eq!(t["workspaceMessageThread"]["thread"]["replyCount"], 1);
        assert_eq!(t["workspaceMessageThread"]["thread"]["likeTeammateIds"].as_array().unwrap().len(), 1);
        assert_eq!(t["workspaceMessageThread"]["replies"][0]["authorId"], json!(e.sam));
        let d = e.run(&e.demo, like, json!({"id": thread, "l": false})).await;
        assert!(d["likeWorkspaceMessage"]["likeTeammateIds"].as_array().unwrap().is_empty());
        let list = "query($w: ID!) { workspaceMessages(workspaceId: $w) { id replyCount } }";
        let l = e.run(&e.sam, list, json!({"w": e.ws})).await;
        assert_eq!(l["workspaceMessages"][0]["id"], json!(thread));
        assert_eq!(e.err(&e.outsider, list, json!({"w": e.ws})).await, "FORBIDDEN");

        // Only the author edits; the author or an admin deletes.
        let upd = "mutation($input: UpdateWorkspaceMessageInput!) { updateWorkspaceMessage(input: $input) { title edited } }";
        assert_eq!(e.err(&e.sam, upd, json!({"input": {"id": thread, "title": "Mine", "requestId": "r"}})).await, "FORBIDDEN");
        let d = e.run(&e.alex, upd, json!({"input": {"id": thread, "title": "Kickoff!", "requestId": "r"}})).await;
        assert_eq!(d["updateWorkspaceMessage"]["edited"], true);
        let del = "mutation($id: ID!) { deleteWorkspaceMessage(input: { id: $id, requestId: \"r\" }) }";
        assert_eq!(e.err(&e.sam, del, json!({"id": thread})).await, "FORBIDDEN");
        e.run(&e.sam, del, json!({"id": reply})).await;
        e.run(&e.demo, del, json!({"id": thread})).await;
        assert!(e.run(&e.sam, list, json!({"w": e.ws})).await["workspaceMessages"].as_array().unwrap().is_empty());
    })
    .await;
}

#[tokio::test]
async fn inbox_read_state_and_archive_all() {
    with_env(async |e| {
        let acts = "query($w: ID!) { activities(where: { workspaceId: $w }) { id type } }";
        let d = e.run(&e.demo, acts, json!({"w": e.ws})).await;
        let ids: Vec<String> = d["activities"].as_array().unwrap().iter().map(|a| s(&a["id"])).collect();
        assert!(!ids.is_empty(), "the demo data has Inbox entries");

        let mark = "mutation($input: MarkActivitiesReadInput!) { markActivitiesRead(input: $input) }";
        let d = e
            .run(&e.demo, mark, json!({"input": {"workspaceId": e.ws, "ids": [ids[0], "0BXnope"], "requestId": "r"}}))
            .await;
        assert_eq!(d["markActivitiesRead"], json!([ids[0]]));
        let read = "query($w: ID!) { readActivityIds(workspaceId: $w) }";
        assert_eq!(e.run(&e.demo, read, json!({"w": e.ws})).await["readActivityIds"], json!([ids[0]]));
        // Read state is per teammate.
        assert!(e.run(&e.alex, read, json!({"w": e.ws})).await["readActivityIds"].as_array().unwrap().is_empty());
        e.run(&e.demo, mark, json!({"input": {"workspaceId": e.ws, "ids": [ids[0]], "read": false, "requestId": "r"}})).await;
        assert!(e.run(&e.demo, read, json!({"w": e.ws})).await["readActivityIds"].as_array().unwrap().is_empty());
        assert_eq!(e.err(&e.outsider, read, json!({"w": e.ws})).await, "FORBIDDEN");

        let all = "mutation($w: ID!) { archiveAllActivities(input: { workspaceId: $w, requestId: \"r\" }) }";
        assert_eq!(e.err(&e.outsider, all, json!({"w": e.ws})).await, "FORBIDDEN");
        let d = e.run(&e.demo, all, json!({"w": e.ws})).await;
        assert_eq!(d["archiveAllActivities"].as_array().unwrap().len(), ids.len());
        assert!(e.run(&e.demo, acts, json!({"w": e.ws})).await["activities"].as_array().unwrap().is_empty());
        let arch = "query($w: ID!) { archivedActivities(where: { workspaceId: $w }) { id } }";
        assert!(e.run(&e.demo, arch, json!({"w": e.ws})).await["archivedActivities"].as_array().unwrap().len() >= ids.len());
    })
    .await;
}

#[tokio::test]
async fn unauthenticated_and_subscription_guards() {
    with_env(async |e| {
        for (q, vars) in [
            ("query($w: ID!) { portfolios(workspaceId: $w) { id } }", json!({"w": e.ws})),
            ("query($w: ID!) { goals(workspaceId: $w) { id } }", json!({"w": e.ws})),
            ("query($w: ID!) { workspaceMessages(workspaceId: $w) { id } }", json!({"w": e.ws})),
            ("query($w: ID!) { savedSearches(workspaceId: $w) { id } }", json!({"w": e.ws})),
            ("query($w: ID!) { workspaceUsage(workspaceId: $w) { tasks } }", json!({"w": e.ws})),
        ] {
            assert_eq!(e.err("", q, vars.clone()).await, "UNAUTHENTICATED");
            assert_eq!(e.err(&e.outsider, q, vars).await, "FORBIDDEN");
        }
        // Usage is for admins.
        let usage = "query($w: ID!) { workspaceUsage(workspaceId: $w) { owners members tasks projects pendingInvites } }";
        assert_eq!(e.err(&e.alex, usage, json!({"w": e.ws})).await, "FORBIDDEN");
        let u = e.run(&e.demo, usage, json!({"w": e.ws})).await;
        assert_eq!(u["workspaceUsage"]["owners"], 1);
        assert_eq!(u["workspaceUsage"]["members"], 2);
        assert_eq!(u["workspaceUsage"]["projects"], 3);
        for sub in [
            "subscription($w: ID!) { portfolioChanged(workspaceId: $w, requestId: \"x\") { id } }",
            "subscription($w: ID!) { goalChanged(workspaceId: $w, requestId: \"x\") { id } }",
            "subscription($w: ID!) { workspaceMessageChanged(workspaceId: $w, requestId: \"x\") { id } }",
            "subscription($w: ID!) { workspaceMembersChanged(workspaceId: $w, requestId: \"x\") { kind } }",
            "subscription($w: ID!) { savedSearchChanged(workspaceId: $w, requestId: \"x\") { id } }",
        ] {
            assert_eq!(e.sub_err(&e.outsider, sub, json!({"w": e.ws})).await, "FORBIDDEN");
        }
    })
    .await;
}
