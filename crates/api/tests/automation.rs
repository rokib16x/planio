//! Integration tests for work management: repeat-rule math (month ends,
//! nth weekdays, until / count, DST), next occurrences on completion and on
//! schedule (exactly once with concurrent schedulers), rules (every trigger,
//! condition and action, loop protection, privacy, the run log, templates),
//! the workload grid, timers and time reports.
//!
//! They need a Postgres server: set `PLANIO_TEST_DATABASE_URL` (e.g.
//! `postgres://planio:planio@localhost:5433/`). Each test creates a
//! `planio_auto_*` database, seeds the demo data and drops it afterwards.

use std::{future::Future, panic::AssertUnwindSafe, time::Duration};

use async_graphql::{Request, Response, Variables};
use futures::{FutureExt, StreamExt};
use planio_api::{PlanioSchema, Viewer, build_schema};
use planio_core::{
    db::Db,
    events::EventBus,
    repo::automation::{engine, recurrence, worker},
    seed,
};
use serde_json::{Value, json};

struct Env {
    schema: PlanioSchema,
    db: Db,
    bus: EventBus,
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
    let name = format!("planio_auto_{}", planio_core::id::new_id("").to_lowercase());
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
        let bus = EventBus::new();
        let env = Env {
            schema: build_schema(db.clone(), bus.clone()),
            db: db.clone(),
            bus,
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

/// Start a subscription in the background and collect up to `n` payloads
/// (waits a moment so the subscription is registered before returning).
async fn listen(
    schema: &PlanioSchema,
    viewer: &str,
    query: &str,
    vars: Value,
    n: usize,
) -> tokio::task::JoinHandle<Vec<Value>> {
    let mut stream = subscribe(schema, viewer, query, vars);
    let h = tokio::spawn(async move {
        let mut out = Vec::new();
        while out.len() < n {
            match tokio::time::timeout(Duration::from_secs(5), stream.next()).await {
                Ok(Some(r)) => {
                    assert!(r.errors.is_empty(), "{:?}", r.errors);
                    out.push(r.data.into_json().unwrap());
                }
                _ => break,
            }
        }
        out
    });
    tokio::time::sleep(Duration::from_millis(300)).await;
    h
}

struct Fixture {
    project: String,
    s1: String,
    s2: String,
    done: String,
    t1: String,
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

    /// Drain the rule queue like the server's worker.
    async fn process(&self) -> usize {
        engine::process_pending(&self.db, &self.bus).await.unwrap()
    }

    async fn sql_str(&self, q: &str, arg: &str) -> Option<String> {
        sqlx::query_scalar::<_, Option<String>>(sqlx::AssertSqlSafe(q.to_owned()))
            .bind(arg)
            .fetch_optional(&self.db)
            .await
            .unwrap()
            .flatten()
    }

    async fn count(&self, q: &str, arg: &str) -> i64 {
        sqlx::query_scalar(sqlx::AssertSqlSafe(q.to_owned()))
            .bind(arg)
            .fetch_one(&self.db)
            .await
            .unwrap()
    }

    async fn set_tz(&self, who: &str, tz: &str) {
        self.run(
            who,
            "mutation($i: UpdateMyPreferencesInput!) { updateMyPreferences(input: $i) { timeZone } }",
            json!({ "i": { "timeZone": tz, "requestId": "r" } }),
        )
        .await;
    }

    /// A project by demo (optionally private) with alex as a member, sections
    /// "To do", "Doing", "Done" and one task.
    async fn project(&self, private: bool) -> Fixture {
        let p = self
            .run(
                &self.demo,
                "mutation($input: CreateProjectInput!) { createProject(input: $input) { id } }",
                json!({ "input": { "workspaceId": self.ws, "createdBy": self.demo, "name": "Ops",
                                    "isPrivate": private, "requestId": "r" } }),
            )
            .await;
        let project = p["createProject"]["id"].as_str().unwrap().to_owned();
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
        let mut more = Vec::new();
        for name in ["Doing", "Done"] {
            let id = planio_core::id::new_id("0AY");
            sqlx::query(
                "INSERT INTO project_task_sections (id, name, project_id) VALUES ($1, $2, $3)",
            )
            .bind(&id)
            .bind(name)
            .bind(&project)
            .execute(&self.db)
            .await
            .unwrap();
            more.push(id);
        }
        let t1 = self
            .task(&project, &s1, "Weekly report", Some("2026-11-20T23:59:59Z"))
            .await;
        Fixture {
            project,
            s1,
            s2: more[0].clone(),
            done: more[1].clone(),
            t1,
        }
    }

    async fn task(&self, project: &str, section: &str, name: &str, due: Option<&str>) -> String {
        self.run(
            &self.demo,
            "mutation($input: CreateTimelineTaskInput!) { createTimelineTask(input: $input) { id } }",
            json!({ "input": { "projectId": project, "projectTaskSectionId": section, "name": name,
                               "dueDate": due, "workspaceId": self.ws, "requestId": "r" } }),
        )
        .await["createTimelineTask"]["id"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    async fn update_task(&self, who: &str, task: &str, fields: Value) -> Value {
        let mut input = fields;
        input["id"] = json!(task);
        input["workspaceId"] = json!(self.ws);
        input["requestId"] = json!("r");
        self.run(
            who,
            "mutation($i: UpdateTaskInput!) { updateTask(input: $i) { id completed assigneeId dueDate taskPriorityId } }",
            json!({ "i": input }),
        )
        .await["updateTask"]
            .clone()
    }

    async fn complete(&self, task: &str, done: bool) {
        self.update_task(&self.demo, task, json!({ "completed": done }))
            .await;
    }

    async fn move_to(&self, task: &str, project: &str, section: &str) {
        let pt: String = sqlx::query_scalar(
            "SELECT id FROM project_tasks WHERE task_id = $1 AND project_id = $2",
        )
        .bind(task)
        .bind(project)
        .fetch_one(&self.db)
        .await
        .unwrap();
        self.run(
            &self.demo,
            "mutation($i: UpdateProjectTaskInput!) { updateProjectTask(input: $i) { id } }",
            json!({ "i": { "id": pt, "projectTaskSectionId": section, "workspaceId": self.ws, "requestId": "r" } }),
        )
        .await;
    }

    async fn section_of(&self, task: &str, project: &str) -> String {
        sqlx::query_scalar("SELECT project_task_section_id FROM project_tasks WHERE task_id = $1 AND project_id = $2")
            .bind(task)
            .bind(project)
            .fetch_one(&self.db)
            .await
            .unwrap()
    }

    async fn rule(
        &self,
        project: &str,
        name: &str,
        trigger: Value,
        conditions: Value,
        actions: Value,
    ) -> String {
        self.run(
            &self.demo,
            "mutation($i: CreateAutomationRuleInput!) { createAutomationRule(input: $i) { id enabled } }",
            json!({ "i": { "projectId": project, "name": name, "trigger": trigger,
                           "conditions": conditions, "actions": actions, "requestId": "r" } }),
        )
        .await["createAutomationRule"]["id"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    async fn runs(&self, rule: &str) -> Vec<Value> {
        self.run(
            &self.demo,
            "query($r: ID!) { automationRuleRuns(ruleId: $r) { status event message changes taskId depth } }",
            json!({ "r": rule }),
        )
        .await["automationRuleRuns"]
            .as_array()
            .unwrap()
            .clone()
    }

    async fn tag(&self, name: &str) -> String {
        let id = planio_core::id::new_id("0BG");
        let color: String = sqlx::query_scalar("SELECT id FROM colors ORDER BY id LIMIT 1")
            .fetch_one(&self.db)
            .await
            .unwrap();
        sqlx::query("INSERT INTO tags (id, name, color_id, workspace_id) VALUES ($1, $2, $3, $4)")
            .bind(&id)
            .bind(name)
            .bind(color)
            .bind(&self.ws)
            .execute(&self.db)
            .await
            .unwrap();
        id
    }

    async fn priority(&self, kind: &str) -> String {
        sqlx::query_scalar("SELECT id FROM task_priorities WHERE priority_type = $1 LIMIT 1")
            .bind(kind)
            .fetch_one(&self.db)
            .await
            .unwrap()
    }

    async fn set_repeat(&self, task: &str, mode: &str, rule: Value, extra: Value) -> Value {
        let mut input = json!({ "taskId": task, "workspaceId": self.ws, "mode": mode, "rule": rule, "requestId": "r" });
        if let Value::Object(m) = extra {
            for (k, v) in m {
                input[k] = v;
            }
        }
        self.run(
            &self.demo,
            "mutation($i: SetTaskRepeatInput!) { setTaskRepeat(input: $i) { id taskId mode summary anchorDate occurrences nextRunAt upcoming timeZone } }",
            json!({ "i": input }),
        )
        .await["setTaskRepeat"]
            .clone()
    }

    async fn repeat_of(&self, task: &str) -> Value {
        self.run(
            &self.demo,
            "query($t: ID!) { taskRepeat(taskId: $t) { taskId occurrences summary upcoming } }",
            json!({ "t": task }),
        )
        .await["taskRepeat"]
            .clone()
    }

    /// The occurrence created from `task` (if any).
    async fn next_of(&self, task: &str) -> Option<String> {
        self.sql_str(
            "SELECT task_id FROM task_recurrence_occurrences WHERE source_task_id = $1",
            task,
        )
        .await
    }
}

async fn preview(e: &Env, rule: Value, from: &str, extra: Value) -> Vec<String> {
    let mut vars = json!({ "rule": rule, "from": from });
    if let Value::Object(m) = extra {
        for (k, v) in m {
            vars[k] = v;
        }
    }
    let d = e
        .run(
            &e.demo,
            "query($rule: Any!, $from: String!, $untilDate: String, $maxCount: Int, $count: Int) {
               repeatPreview(rule: $rule, from: $from, untilDate: $untilDate, maxCount: $maxCount, count: $count) }",
            vars,
        )
        .await;
    serde_json::from_value(d["repeatPreview"].clone()).unwrap()
}

#[tokio::test]
async fn repeat_rule_math() {
    with_env(|e| async move {
        // Daily and every 3 days.
        assert_eq!(
            preview(&e, json!({ "frequency": "DAILY" }), "2026-12-30", json!({ "count": 3 })).await,
            ["2026-12-31", "2027-01-01", "2027-01-02"]
        );
        assert_eq!(
            preview(&e, json!({ "frequency": "DAILY", "interval": 3 }), "2026-11-20", json!({ "count": 2 })).await,
            ["2026-11-23", "2026-11-26"]
        );
        // Weekdays from a Friday skip the weekend.
        assert_eq!(
            preview(&e, json!({ "frequency": "WEEKLY", "weekdays": [0, 1, 2, 3, 4] }), "2026-11-20", json!({ "count": 3 })).await,
            ["2026-11-23", "2026-11-24", "2026-11-25"]
        );
        // Every 2 weeks on Monday and Wednesday (anchor week counts).
        assert_eq!(
            preview(&e, json!({ "frequency": "WEEKLY", "interval": 2, "weekdays": [0, 2] }), "2026-11-16", json!({ "count": 4 })).await,
            ["2026-11-18", "2026-11-30", "2026-12-02", "2026-12-14"]
        );
        // Monthly on the 31st: short months use their last day, no drift.
        assert_eq!(
            preview(&e, json!({ "frequency": "MONTHLY", "monthly": { "by": "DAY_OF_MONTH", "day": 31 } }), "2027-01-31", json!({ "count": 4 })).await,
            ["2027-02-28", "2027-03-31", "2027-04-30", "2027-05-31"]
        );
        // Leap year February.
        assert_eq!(
            preview(&e, json!({ "frequency": "MONTHLY", "monthly": { "by": "DAY_OF_MONTH", "day": 30 } }), "2028-01-30", json!({ "count": 2 })).await,
            ["2028-02-29", "2028-03-30"]
        );
        // The 2nd Tuesday and the last Friday.
        assert_eq!(
            preview(&e, json!({ "frequency": "MONTHLY", "monthly": { "by": "NTH_WEEKDAY", "nth": 2, "weekday": 1 } }), "2026-11-10", json!({ "count": 3 })).await,
            ["2026-12-08", "2027-01-12", "2027-02-09"]
        );
        assert_eq!(
            preview(&e, json!({ "frequency": "MONTHLY", "monthly": { "by": "NTH_WEEKDAY", "nth": -1, "weekday": 4 } }), "2026-11-27", json!({ "count": 2 })).await,
            ["2026-12-25", "2027-01-29"]
        );
        // Every 3 months.
        assert_eq!(
            preview(&e, json!({ "frequency": "MONTHLY", "interval": 3 }), "2026-11-15", json!({ "count": 2 })).await,
            ["2027-02-15", "2027-05-15"]
        );
        // Yearly on Feb 29 falls back to Feb 28.
        assert_eq!(
            preview(&e, json!({ "frequency": "YEARLY" }), "2028-02-29", json!({ "count": 2 })).await,
            ["2029-02-28", "2030-02-28"]
        );
        // Until and count.
        assert_eq!(
            preview(&e, json!({ "frequency": "WEEKLY" }), "2026-11-20", json!({ "untilDate": "2026-12-04", "count": 10 })).await,
            ["2026-11-27", "2026-12-04"]
        );
        assert_eq!(
            preview(&e, json!({ "frequency": "DAILY" }), "2026-11-20", json!({ "maxCount": 3, "count": 10 })).await,
            ["2026-11-21", "2026-11-22"]
        );
        // Invalid rules are refused.
        let resp = e
            .try_run(
                &e.demo,
                "query { repeatPreview(rule: { frequency: \"MONTHLY\", monthly: { by: \"NTH_WEEKDAY\", nth: 7, weekday: 1 } }, from: \"2026-11-01\") }",
                json!({}),
            )
            .await;
        assert_eq!(code(&resp), "BAD_USER_INPUT");
    })
    .await;
}

#[tokio::test]
async fn next_occurrence_on_completion() {
    with_env(|e| async move {
        let f = e.project(false).await;
        let tag = e.tag("Finance").await;
        e.run(
            &e.demo,
            "mutation($i: CreateTaskTagInput!) { createTaskTag(input: $i) { id } }",
            json!({ "i": { "taskId": f.t1, "tagId": tag, "workspaceId": e.ws, "requestId": "r" } }),
        )
        .await;
        e.run(
            &e.demo,
            "mutation($i: AssignTaskInput!) { assignTask(input: $i) { task { id } } }",
            json!({ "i": { "id": f.t1, "assigneeId": e.alex, "workspaceId": e.ws, "requestId": "r" } }),
        )
        .await;
        // A subtask and an estimate.
        sqlx::query("INSERT INTO tasks (id, created_by, name, description, task_parent_id, completed) VALUES ($1, $2, 'Collect numbers', '{}'::jsonb, $3, true)")
            .bind(planio_core::id::new_id("0BA"))
            .bind(&e.demo)
            .bind(&f.t1)
            .execute(&e.db)
            .await
            .unwrap();
        e.run(
            &e.demo,
            "mutation($i: SetTaskEstimateInput!) { setTaskEstimate(input: $i) { estimateMinutes } }",
            json!({ "i": { "taskId": f.t1, "workspaceId": e.ws, "minutes": 90, "requestId": "r" } }),
        )
        .await;

        let r = e
            .set_repeat(&f.t1, "ON_COMPLETE", json!({ "frequency": "WEEKLY" }), json!({ "timeZone": "UTC" }))
            .await;
        assert_eq!(r["summary"], json!("Weekly on Fri"));
        assert_eq!(r["anchorDate"], json!("2026-11-20"));
        assert_eq!(r["upcoming"][0], json!("2026-11-27"));
        let ids = e
            .run(&e.alex, "query($w: ID!) { repeatingTaskIds(workspaceId: $w) }", json!({ "w": e.ws }))
            .await;
        assert!(ids["repeatingTaskIds"].as_array().unwrap().contains(&json!(f.t1)));

        // Live: another client hears about the new occurrence.
        let live = listen(
            &e.schema,
            &e.alex,
            "subscription($w: ID!) { taskRepeatChanged(workspaceId: $w, requestId: \"other\") { taskId repeat { taskId } } }",
            json!({ "w": e.ws }),
            2,
        )
        .await;

        e.complete(&f.t1, true).await;
        assert!(e.process().await >= 1);
        let next = e.next_of(&f.t1).await.expect("an occurrence");
        let t: (String, Option<String>, bool, Option<chrono::DateTime<chrono::Utc>>) = sqlx::query_as(
            "SELECT name, assignee_id, completed, due_date FROM tasks WHERE id = $1",
        )
        .bind(&next)
        .fetch_one(&e.db)
        .await
        .unwrap();
        assert_eq!(t.0, "Weekly report");
        assert_eq!(t.1.as_deref(), Some(e.alex.as_str()));
        assert!(!t.2);
        assert_eq!(t.3.unwrap().to_rfc3339(), "2026-11-27T23:59:59+00:00");
        // Same section, tags, subtasks (incomplete), estimate, My Tasks row.
        assert_eq!(e.section_of(&next, &f.project).await, f.s1);
        assert_eq!(e.count("SELECT COUNT(*) FROM task_tags WHERE task_id = $1", &next).await, 1);
        assert_eq!(
            e.count("SELECT COUNT(*) FROM tasks WHERE task_parent_id = $1 AND NOT completed", &next).await,
            1
        );
        assert_eq!(
            e.count("SELECT COALESCE(SUM(minutes), 0)::bigint FROM task_time_estimates WHERE task_id = $1", &next).await,
            90
        );
        assert_eq!(e.count("SELECT COUNT(*) FROM teammate_tasks WHERE task_id = $1", &next).await, 1);
        // The repeat moved to the new task.
        assert_eq!(e.repeat_of(&f.t1).await, Value::Null);
        assert_eq!(e.repeat_of(&next).await["occurrences"], json!(2));

        let seen: Vec<Value> = live
            .await
            .unwrap()
            .into_iter()
            .map(|d| d["taskRepeatChanged"]["taskId"].clone())
            .collect();
        assert!(seen.contains(&json!(next)) && seen.contains(&json!(f.t1)));

        // Exactly once: reopen and complete again, process twice.
        e.complete(&f.t1, false).await;
        e.complete(&f.t1, true).await;
        e.process().await;
        e.process().await;
        assert_eq!(
            e.count("SELECT COUNT(*) FROM task_recurrence_occurrences WHERE source_task_id = $1", &f.t1).await,
            1
        );
        assert_eq!(
            e.count("SELECT COUNT(*) FROM tasks WHERE name = $1 AND task_parent_id IS NULL", "Weekly report").await,
            2
        );

        // Clearing stops it.
        e.run(
            &e.demo,
            "mutation($i: ClearTaskRepeatInput!) { clearTaskRepeat(input: $i) }",
            json!({ "i": { "taskId": next, "workspaceId": e.ws, "requestId": "r" } }),
        )
        .await;
        e.complete(&next, true).await;
        e.process().await;
        assert!(e.next_of(&next).await.is_none());
    })
    .await;
}

#[tokio::test]
async fn until_and_count_end_the_series() {
    with_env(|e| async move {
        let f = e.project(false).await;
        e.set_repeat(
            &f.t1,
            "ON_COMPLETE",
            json!({ "frequency": "DAILY" }),
            json!({ "maxCount": 2, "timeZone": "UTC" }),
        )
        .await;
        e.complete(&f.t1, true).await;
        e.process().await;
        let second = e.next_of(&f.t1).await.expect("second");
        e.complete(&second, true).await;
        e.process().await;
        assert!(e.next_of(&second).await.is_none(), "max 2 occurrences");
        assert_eq!(e.repeat_of(&second).await, Value::Null, "the series ended");

        let t = e
            .task(&f.project, &f.s1, "Until", Some("2026-11-20T23:59:59Z"))
            .await;
        e.set_repeat(
            &t,
            "ON_COMPLETE",
            json!({ "frequency": "WEEKLY" }),
            json!({ "untilDate": "2026-11-26", "timeZone": "UTC" }),
        )
        .await;
        e.complete(&t, true).await;
        e.process().await;
        assert!(
            e.next_of(&t).await.is_none(),
            "the 27th is after the end date"
        );
    })
    .await;
}

#[tokio::test]
async fn occurrences_keep_local_time_across_dst() {
    with_env(|e| async move {
        let f = e.project(false).await;
        e.set_tz(&e.demo, "America/New_York").await;
        // Due Saturday 2027-03-13 09:00 EST (14:00Z); DST starts on the 14th.
        let t = e.task(&f.project, &f.s1, "Standup notes", Some("2027-03-14T04:59:59Z")).await;
        sqlx::query("UPDATE tasks SET due_time = '2027-03-13T14:00:00Z' WHERE id = $1")
            .bind(&t)
            .execute(&e.db)
            .await
            .unwrap();
        let r = e.set_repeat(&t, "ON_COMPLETE", json!({ "frequency": "WEEKLY" }), json!({})).await;
        assert_eq!(r["timeZone"], json!("America/New_York"));
        assert_eq!(r["anchorDate"], json!("2027-03-13"));
        e.complete(&t, true).await;
        e.process().await;
        let next = e.next_of(&t).await.unwrap();
        let (due, time): (chrono::DateTime<chrono::Utc>, chrono::DateTime<chrono::Utc>) =
            sqlx::query_as("SELECT due_date, due_time FROM tasks WHERE id = $1")
                .bind(&next)
                .fetch_one(&e.db)
                .await
                .unwrap();
        // 09:00 EDT is 13:00Z; end of day EDT is 03:59:59Z.
        assert_eq!(time.to_rfc3339(), "2027-03-20T13:00:00+00:00");
        assert_eq!(due.to_rfc3339(), "2027-03-21T03:59:59+00:00");
        // Unknown zones are refused.
        let resp = e
            .try_run(
                &e.demo,
                "mutation($i: UpdateMyPreferencesInput!) { updateMyPreferences(input: $i) { timeZone } }",
                json!({ "i": { "timeZone": "Mars/Olympus", "requestId": "r" } }),
            )
            .await;
        assert_eq!(code(&resp), "BAD_USER_INPUT");
    })
    .await;
}

#[tokio::test]
async fn scheduled_occurrences_exactly_once_with_two_schedulers() {
    with_env(|e| async move {
        let f = e.project(false).await;
        let r = e
            .set_repeat(
                &f.t1,
                "SCHEDULE",
                json!({ "frequency": "WEEKLY" }),
                json!({ "timeZone": "UTC" }),
            )
            .await;
        assert_eq!(r["nextRunAt"], json!("2026-11-20T00:00:00+00:00"));
        // Not yet due: nothing happens.
        let before = chrono::DateTime::parse_from_rfc3339("2026-11-19T12:00:00Z")
            .unwrap()
            .to_utc();
        assert_eq!(
            recurrence::run_scheduled(&e.db, &e.bus, before)
                .await
                .unwrap(),
            0
        );
        // Two schedulers at once (as two server instances would).
        let now = chrono::DateTime::parse_from_rfc3339("2026-11-20T08:00:00Z")
            .unwrap()
            .to_utc();
        let (a, b) = tokio::join!(
            recurrence::run_scheduled(&e.db, &e.bus, now),
            recurrence::run_scheduled(&e.db, &e.bus, now)
        );
        assert_eq!(a.unwrap() + b.unwrap(), 1, "exactly one occurrence");
        let next = e.next_of(&f.t1).await.unwrap();
        // The original stays open (schedule mode); the next run is the new due day.
        assert_eq!(
            e.count(
                "SELECT COUNT(*) FROM tasks WHERE id = $1 AND NOT completed",
                &f.t1
            )
            .await,
            1
        );
        let rr = e.repeat_of(&next).await;
        assert_eq!(rr["occurrences"], json!(2));
        let next_run: chrono::DateTime<chrono::Utc> =
            sqlx::query_scalar("SELECT next_run_at FROM task_recurrences WHERE task_id = $1")
                .bind(&next)
                .fetch_one(&e.db)
                .await
                .unwrap();
        assert_eq!(next_run.to_rfc3339(), "2026-11-27T00:00:00+00:00");
        // The worker's scan (advisory lock) runs too without duplicating.
        let _ = worker::scan_once(&e.db, &e.bus).await.unwrap();
        assert_eq!(
            e.count(
                "SELECT COUNT(*) FROM task_recurrence_occurrences WHERE source_task_id = $1",
                &f.t1
            )
            .await,
            1
        );
    })
    .await;
}

#[tokio::test]
async fn rules_triggers_and_actions() {
    with_env(|e| async move {
        let f = e.project(false).await;
        let urgent = e.tag("Urgent").await;
        let review = e.tag("Review").await;
        let high = e.priority("HIGH").await;

        // When completed → move to Done, add tag, add comment.
        let r1 = e
            .rule(
                &f.project,
                "Completed to Done",
                json!({ "type": "COMPLETED" }),
                json!([]),
                json!([{ "type": "MOVE_TO_SECTION", "sectionId": f.done },
                       { "type": "ADD_TAG", "tagId": review },
                       { "type": "ADD_COMMENT", "text": "Nice work!" }]),
            )
            .await;
        let live = listen(
            &e.schema,
            &e.alex,
            "subscription($p: ID!) { automationRuleRan(projectId: $p, requestId: \"x\") { ruleName run { status changes } } }",
            json!({ "p": f.project }),
            1,
        )
        .await;
        e.complete(&f.t1, true).await;
        e.process().await;
        assert_eq!(e.section_of(&f.t1, &f.project).await, f.done);
        assert_eq!(
            e.count("SELECT COUNT(*) FROM task_tags WHERE task_id = $1", &f.t1).await,
            1
        );
        let runs = e.runs(&r1).await;
        assert_eq!(runs[0]["status"], json!("SUCCESS"));
        assert_eq!(runs[0]["event"], json!("COMPLETED"));
        assert_eq!(runs[0]["changes"][0], json!("Moved to Done"));
        let ran = live.await.unwrap();
        assert_eq!(ran[0]["automationRuleRan"]["ruleName"], json!("Completed to Done"));
        // The comment is attributed to the rule.
        let attr = e
            .run(&e.alex, "query($t: ID!) { ruleCommentAttributions(taskId: $t) { ruleName } taskRuleActivity(taskId: $t) { ruleName changes } }", json!({ "t": f.t1 }))
            .await;
        assert_eq!(attr["ruleCommentAttributions"][0]["ruleName"], json!("Completed to Done"));
        assert_eq!(attr["taskRuleActivity"][0]["changes"].as_array().unwrap().len(), 3);

        // Uncompleted → move to Doing, unassign.
        e.rule(
            &f.project,
            "Reopen",
            json!({ "type": "UNCOMPLETED" }),
            json!([]),
            json!([{ "type": "MOVE_TO_SECTION", "sectionId": f.s2 }]),
        )
        .await;
        e.complete(&f.t1, false).await;
        e.process().await;
        assert_eq!(e.section_of(&f.t1, &f.project).await, f.s2);

        // Task added (narrowed to a section) → assign, set due date, create subtasks.
        e.rule(
            &f.project,
            "Intake",
            json!({ "type": "TASK_ADDED", "sectionId": f.s1 }),
            json!([]),
            json!([{ "type": "ASSIGN", "teammateId": e.alex },
                   { "type": "SET_DUE_DATE", "days": 3 },
                   { "type": "CREATE_SUBTASKS", "names": ["Triage", "Estimate"] }]),
        )
        .await;
        let t2 = e.task(&f.project, &f.s1, "Bug", None).await;
        let t3 = e.task(&f.project, &f.s2, "Elsewhere", None).await;
        e.process().await;
        let a: Option<String> = e.sql_str("SELECT assignee_id FROM tasks WHERE id = $1", &t2).await;
        assert_eq!(a.as_deref(), Some(e.alex.as_str()));
        assert_eq!(e.count("SELECT COUNT(*) FROM tasks WHERE task_parent_id = $1", &t2).await, 2);
        assert_eq!(e.count("SELECT COUNT(*) FROM tasks WHERE id = $1 AND due_date IS NOT NULL", &t2).await, 1);
        assert_eq!(e.count("SELECT COUNT(*) FROM tasks WHERE id = $1 AND assignee_id IS NOT NULL", &t3).await, 0);

        // Assignee changed (to alex) with conditions → set priority, add collaborator.
        e.rule(
            &f.project,
            "Assigned to Alex",
            json!({ "type": "ASSIGNEE_CHANGED", "teammateId": e.alex }),
            json!([{ "type": "SECTION_IS", "sectionId": f.s2 }, { "type": "DUE_DATE_UNSET" }]),
            json!([{ "type": "SET_PRIORITY", "priorityId": high },
                   { "type": "ADD_COLLABORATOR", "teammateId": e.demo }]),
        )
        .await;
        e.run(
            &e.demo,
            "mutation($i: AssignTaskInput!) { assignTask(input: $i) { task { id } } }",
            json!({ "i": { "id": t3, "assigneeId": e.alex, "workspaceId": e.ws, "requestId": "r" } }),
        )
        .await;
        e.process().await;
        assert_eq!(e.sql_str("SELECT task_priority_id FROM tasks WHERE id = $1", &t3).await, Some(high.clone()));
        assert_eq!(e.count("SELECT COUNT(*) FROM task_collaborators WHERE task_id = $1", &t3).await, 1);
        // A failing condition: t2 is in "To do", not "Doing".
        assert_eq!(e.sql_str("SELECT task_priority_id FROM tasks WHERE id = $1", &t2).await, None);

        // Priority changed → add tag; tag added → remove other tag (conditions: HAS_TAG, PRIORITY_IS, ASSIGNEE_IS, DUE_DATE_SET).
        e.rule(
            &f.project,
            "High is urgent",
            json!({ "type": "PRIORITY_CHANGED", "priorityId": high }),
            json!([{ "type": "PRIORITY_IS", "priorityId": high }, { "type": "ASSIGNEE_IS", "teammateId": e.alex }]),
            json!([{ "type": "ADD_TAG", "tagId": urgent }]),
        )
        .await;
        e.rule(
            &f.project,
            "Urgent drops review",
            json!({ "type": "TAG_ADDED", "tagId": urgent }),
            json!([{ "type": "HAS_TAG", "tagId": review }]),
            json!([{ "type": "REMOVE_TAG", "tagId": review }, { "type": "UNASSIGN" }]),
        )
        .await;
        e.update_task(&e.demo, &f.t1, json!({ "assigneeId": e.alex })).await;
        sqlx::query("UPDATE tasks SET assignee_id = $2 WHERE id = $1").bind(&f.t1).bind(&e.alex).execute(&e.db).await.unwrap();
        e.update_task(&e.demo, &f.t1, json!({ "taskPriorityId": high })).await;
        e.process().await;
        let tags: Vec<String> = sqlx::query_scalar("SELECT tag_id FROM task_tags WHERE task_id = $1")
            .bind(&f.t1)
            .fetch_all(&e.db)
            .await
            .unwrap();
        assert_eq!(tags, vec![urgent.clone()], "urgent added, review removed");
        assert_eq!(e.sql_str("SELECT assignee_id FROM tasks WHERE id = $1", &f.t1).await, None);

        // Comment added → mark complete; moved to section → add to another project.
        let other = e.project(false).await;
        e.rule(
            &f.project,
            "Comment completes",
            json!({ "type": "COMMENT_ADDED" }),
            json!([{ "type": "DUE_DATE_SET" }]),
            json!([{ "type": "MARK_COMPLETE" }]),
        )
        .await;
        e.rule(
            &f.project,
            "Share Doing",
            json!({ "type": "MOVED_TO_SECTION", "sectionId": f.s2 }),
            json!([]),
            json!([{ "type": "ADD_TO_PROJECT", "projectId": other.project, "sectionId": other.s2 }]),
        )
        .await;
        e.run(
            &e.demo,
            "mutation($i: CreateTaskFeedInput!) { createTaskFeed(input: $i) { id } }",
            json!({ "i": { "taskId": t2, "teammateId": e.demo, "workspaceId": e.ws, "requestId": "r",
                           "description": { "type": "doc", "content": [] } } }),
        )
        .await;
        e.process().await;
        assert_eq!(e.count("SELECT COUNT(*) FROM tasks WHERE id = $1 AND completed", &t2).await, 1);
        e.move_to(&t2, &f.project, &f.s2).await;
        e.process().await;
        assert_eq!(e.section_of(&t2, &other.project).await, other.s2);

        // Disabled rules don't run.
        let off = e
            .rule(&f.project, "Off", json!({ "type": "MOVED_TO_SECTION", "sectionId": f.s1 }), json!([]),
                  json!([{ "type": "MARK_INCOMPLETE" }]))
            .await;
        e.run(
            &e.demo,
            "mutation($i: SetAutomationRuleEnabledInput!) { setAutomationRuleEnabled(input: $i) { enabled } }",
            json!({ "i": { "id": off, "enabled": false, "requestId": "r" } }),
        )
        .await;
        e.move_to(&t2, &f.project, &f.s1).await;
        e.process().await;
        assert_eq!(e.count("SELECT COUNT(*) FROM tasks WHERE id = $1 AND completed", &t2).await, 1);
        assert!(e.runs(&off).await.is_empty());

        // Validation: ids must belong to the project / workspace.
        let resp = e
            .try_run(
                &e.demo,
                "mutation($i: CreateAutomationRuleInput!) { createAutomationRule(input: $i) { id } }",
                json!({ "i": { "projectId": f.project, "name": "Bad", "trigger": { "type": "COMPLETED" },
                               "actions": [{ "type": "MOVE_TO_SECTION", "sectionId": other.s1 }], "requestId": "r" } }),
            )
            .await;
        assert_eq!(code(&resp), "BAD_USER_INPUT");
        let resp = e
            .try_run(
                &e.demo,
                "mutation($i: CreateAutomationRuleInput!) { createAutomationRule(input: $i) { id } }",
                json!({ "i": { "projectId": f.project, "name": "Bad", "trigger": { "type": "NOPE" },
                               "actions": [{ "type": "MARK_COMPLETE" }], "requestId": "r" } }),
            )
            .await;
        assert_eq!(code(&resp), "BAD_USER_INPUT");
    })
    .await;
}

#[tokio::test]
async fn due_date_triggers_fire_once() {
    with_env(|e| async move {
        let f = e.project(false).await;
        let high = e.priority("HIGH").await;
        let soon = e
            .rule(
                &f.project,
                "Due soon",
                json!({ "type": "DUE_SOON", "hours": 48 }),
                json!([]),
                json!([{ "type": "SET_PRIORITY", "priorityId": high }]),
            )
            .await;
        let overdue = e
            .rule(
                &f.project,
                "Overdue",
                json!({ "type": "OVERDUE" }),
                json!([]),
                json!([{ "type": "ADD_COMMENT", "text": "This is overdue" }]),
            )
            .await;
        let in_a_day = (chrono::Utc::now() + chrono::Duration::hours(24)).to_rfc3339();
        let t = e.task(&f.project, &f.s1, "Soon", Some(&in_a_day)).await;
        let past = e.task(&f.project, &f.s1, "Late", None).await;
        sqlx::query("UPDATE tasks SET due_date = now() + interval '2 seconds' WHERE id = $1")
            .bind(&past)
            .execute(&e.db)
            .await
            .unwrap();
        let now = chrono::Utc::now() + chrono::Duration::seconds(10);
        engine::scan_due(&e.db, &e.bus, now).await.unwrap();
        engine::scan_due(&e.db, &e.bus, now).await.unwrap();
        assert_eq!(
            e.sql_str("SELECT task_priority_id FROM tasks WHERE id = $1", &t)
                .await,
            Some(high)
        );
        assert_eq!(e.runs(&soon).await.len(), 1, "once per due date");
        assert_eq!(e.runs(&overdue).await.len(), 1);
        assert_eq!(
            e.count(
                "SELECT COUNT(*) FROM task_feeds WHERE task_id = $1 AND NOT is_first",
                &past
            )
            .await,
            1
        );
    })
    .await;
}

#[tokio::test]
async fn rule_loops_stop() {
    with_env(|e| async move {
        let f = e.project(false).await;
        // Ping-pong between two sections.
        let a = e
            .rule(
                &f.project,
                "To Doing",
                json!({ "type": "MOVED_TO_SECTION", "sectionId": f.s1 }),
                json!([]),
                json!([{ "type": "MOVE_TO_SECTION", "sectionId": f.s2 }]),
            )
            .await;
        let b = e
            .rule(
                &f.project,
                "Back",
                json!({ "type": "MOVED_TO_SECTION", "sectionId": f.s2 }),
                json!([]),
                json!([{ "type": "MOVE_TO_SECTION", "sectionId": f.s1 }]),
            )
            .await;
        // A rule reacting to its own change is skipped (completed → mark incomplete → …).
        let selfish = e
            .rule(
                &f.project,
                "Self",
                json!({ "type": "TAG_ADDED" }),
                json!([]),
                json!([{ "type": "ADD_TAG", "tagId": e.tag("Loop").await }]),
            )
            .await;
        e.move_to(&f.t1, &f.project, &f.s2).await;
        let handled = e.process().await;
        assert!(handled < 20, "the chain stops ({handled} events)");
        let all: Vec<Value> = [e.runs(&a).await, e.runs(&b).await].concat();
        assert!(
            all.iter().any(|r| r["status"] == json!("SKIPPED")),
            "{all:?}"
        );
        assert!(
            all.iter()
                .all(|r| r["depth"].as_i64().unwrap() <= engine::MAX_DEPTH as i64)
        );
        let tag = e.tag("Other").await;
        e.run(
            &e.demo,
            "mutation($i: CreateTaskTagInput!) { createTaskTag(input: $i) { id } }",
            json!({ "i": { "taskId": f.t1, "tagId": tag, "workspaceId": e.ws, "requestId": "r" } }),
        )
        .await;
        e.process().await;
        assert_eq!(
            e.runs(&selfish).await.len(),
            1,
            "not re-triggered by its own tag"
        );
    })
    .await;
}

#[tokio::test]
async fn rules_respect_privacy() {
    with_env(|e| async move {
        let f = e.project(true).await;
        // Sam is not a member: the rules are hidden and can't be changed.
        let q = "query($p: ID!) { automationRules(projectId: $p) { id } }";
        assert_eq!(e.err(&e.sam, q, json!({ "p": f.project })).await, "NOT_FOUND");
        let r = e
            .rule(&f.project, "Done", json!({ "type": "COMPLETED" }), json!([]),
                  json!([{ "type": "MOVE_TO_SECTION", "sectionId": f.done }]))
            .await;
        let resp = e
            .try_run(
                &e.sam,
                "mutation($i: SetAutomationRuleEnabledInput!) { setAutomationRuleEnabled(input: $i) { id } }",
                json!({ "i": { "id": r, "enabled": false, "requestId": "r" } }),
            )
            .await;
        assert_eq!(code(&resp), "NOT_FOUND");
        // Rules can't hand a private project's task to a non-member.
        let resp = e
            .try_run(
                &e.demo,
                "mutation($i: CreateAutomationRuleInput!) { createAutomationRule(input: $i) { id } }",
                json!({ "i": { "projectId": f.project, "name": "Leak", "trigger": { "type": "COMPLETED" },
                               "actions": [{ "type": "ASSIGN", "teammateId": e.sam }], "requestId": "r" } }),
            )
            .await;
        assert_eq!(code(&resp), "BAD_USER_INPUT");
        // Sam's subscriptions don't hear about the private project's runs.
        let resp = e
            .try_run(&e.sam, "subscription($p: ID!) { automationRuleRan(projectId: $p, requestId: \"x\") { ruleName } }", json!({ "p": f.project }))
            .await;
        assert!(!resp.errors.is_empty() || resp.data == async_graphql::Value::Null);
        // When the author loses access the rule fails with a logged error.
        let pub_p = e.project(false).await;
        let by_alex = e
            .run(
                &e.alex,
                "mutation($i: CreateAutomationRuleInput!) { createAutomationRule(input: $i) { id } }",
                json!({ "i": { "projectId": pub_p.project, "name": "Alex rule", "trigger": { "type": "COMPLETED" },
                               "actions": [{ "type": "MARK_INCOMPLETE" }], "requestId": "r" } }),
            )
            .await["createAutomationRule"]["id"]
            .as_str()
            .unwrap()
            .to_owned();
        sqlx::query("UPDATE projects SET is_private = true WHERE id = $1")
            .bind(&pub_p.project)
            .execute(&e.db)
            .await
            .unwrap();
        sqlx::query("DELETE FROM project_teammates WHERE project_id = $1 AND teammate_id = $2")
            .bind(&pub_p.project)
            .bind(&e.alex)
            .execute(&e.db)
            .await
            .unwrap();
        e.complete(&pub_p.t1, true).await;
        e.process().await;
        let runs = e.runs(&by_alex).await;
        assert_eq!(runs[0]["status"], json!("ERROR"));
        assert_eq!(e.count("SELECT COUNT(*) FROM tasks WHERE id = $1 AND completed", &pub_p.t1).await, 1);
        // Task rule activity is only shown for visible projects.
        let resp = e
            .try_run(&e.sam, "query($t: ID!) { taskRuleActivity(taskId: $t) { id } }", json!({ "t": f.t1 }))
            .await;
        assert_eq!(code(&resp), "NOT_FOUND");
    })
    .await;
}

#[tokio::test]
async fn rule_templates_and_run_log() {
    with_env(|e| async move {
        let f = e.project(false).await;
        let tpl = e
            .run(&e.demo, "query { automationRuleTemplates { key name needsSections } }", json!({}))
            .await;
        assert!(tpl["automationRuleTemplates"].as_array().unwrap().len() >= 4);
        // "Done" exists: reused. "In progress" doesn't: created.
        let r = e
            .run(
                &e.demo,
                "mutation($i: CreateAutomationRuleFromTemplateInput!) { createAutomationRuleFromTemplate(input: $i) { id name actions } }",
                json!({ "i": { "projectId": f.project, "templateKey": "completed_to_done", "requestId": "r" } }),
            )
            .await;
        assert_eq!(r["createAutomationRuleFromTemplate"]["actions"][0]["sectionId"], json!(f.done));
        e.run(
            &e.demo,
            "mutation($i: CreateAutomationRuleFromTemplateInput!) { createAutomationRuleFromTemplate(input: $i) { id } }",
            json!({ "i": { "projectId": f.project, "templateKey": "uncompleted_to_doing", "requestId": "r" } }),
        )
        .await;
        assert_eq!(
            e.count("SELECT COUNT(*) FROM project_task_sections WHERE project_id = $1 AND name = 'In progress'", &f.project).await,
            1
        );
        let id = r["createAutomationRuleFromTemplate"]["id"].as_str().unwrap().to_owned();
        for _ in 0..3 {
            e.complete(&f.t1, true).await;
            e.process().await;
            e.complete(&f.t1, false).await;
            e.process().await;
        }
        let rules = e
            .run(&e.demo, "query($p: ID!) { automationRules(projectId: $p) { id runCount errorCount lastRunAt } }", json!({ "p": f.project }))
            .await;
        let rule = rules["automationRules"].as_array().unwrap().iter().find(|r| r["id"] == json!(id)).unwrap().clone();
        assert_eq!(rule["runCount"], json!(3));
        assert!(rule["lastRunAt"].is_string());
        assert_eq!(e.runs(&id).await.len(), 3);
        // Delete.
        e.run(
            &e.demo,
            "mutation($i: DeleteAutomationRuleInput!) { deleteAutomationRule(input: $i) { id } }",
            json!({ "i": { "id": id, "requestId": "r" } }),
        )
        .await;
        assert_eq!(e.count("SELECT COUNT(*) FROM automation_rule_runs WHERE rule_id = $1", &id).await, 0);
    })
    .await;
}

#[tokio::test]
async fn timers_entries_and_reports() {
    with_env(|e| async move {
        let f = e.project(false).await;
        let t2 = e.task(&f.project, &f.s1, "Second", None).await;
        let start = "mutation($i: StartTimerInput!) { startTimer(input: $i) { id running taskId } }";
        let a = e
            .run(&e.alex, start, json!({ "i": { "taskId": f.t1, "workspaceId": e.ws, "requestId": "r" } }))
            .await;
        assert_eq!(a["startTimer"]["running"], json!(true));
        // Starting another stops the first: one running timer per person.
        e.run(&e.alex, start, json!({ "i": { "taskId": t2, "workspaceId": e.ws, "requestId": "r" } })).await;
        assert_eq!(
            e.count("SELECT COUNT(*) FROM time_entries WHERE teammate_id = $1 AND running", &e.alex).await,
            1
        );
        let running = e.run(&e.alex, "{ myRunningTimer { taskName entry { taskId running } } }", json!({})).await;
        assert_eq!(running["myRunningTimer"]["taskName"], json!("Second"));
        let stopped = e
            .run(&e.alex, "mutation { stopTimer(input: { requestId: \"r\" }) { running durationSeconds } }", json!({}))
            .await;
        assert_eq!(stopped["stopTimer"]["running"], json!(false));
        assert_eq!(e.run(&e.alex, "{ myRunningTimer { taskName } }", json!({})).await["myRunningTimer"], Value::Null);
        let none = e.run(&e.alex, "mutation { stopTimer(input: { requestId: \"r\" }) { id } }", json!({})).await;
        assert_eq!(none["stopTimer"], Value::Null);

        // Manual entries and totals (live for others).
        let live = listen(
            &e.schema,
            &e.demo,
            "subscription($w: ID!) { timeTrackingChanged(workspaceId: $w, requestId: \"x\") { taskId totals { trackedSeconds } } }",
            json!({ "w": e.ws }),
            1,
        )
        .await;
        let log = "mutation($i: LogTimeInput!) { logTime(input: $i) { id durationSeconds entryDate } }";
        let entry = e
            .run(&e.alex, log, json!({ "i": { "taskId": f.t1, "workspaceId": e.ws, "date": "2026-11-16", "minutes": 90, "note": "Draft", "requestId": "r" } }))
            .await["logTime"]["id"]
            .as_str()
            .unwrap()
            .to_owned();
        e.run(&e.demo, log, json!({ "i": { "taskId": f.t1, "workspaceId": e.ws, "date": "2026-11-24", "minutes": 30, "requestId": "r" } }))
            .await;
        let ev = live.await.unwrap();
        assert_eq!(ev[0]["timeTrackingChanged"]["taskId"], json!(f.t1));
        e.run(
            &e.demo,
            "mutation($i: SetTaskEstimateInput!) { setTaskEstimate(input: $i) { estimateMinutes } }",
            json!({ "i": { "taskId": f.t1, "workspaceId": e.ws, "minutes": 240, "requestId": "r" } }),
        )
        .await;
        let totals = e
            .run(&e.demo, "query($t: ID!) { taskTimeTotals(taskId: $t) { estimateMinutes trackedSeconds runningCount } }", json!({ "t": f.t1 }))
            .await;
        assert_eq!(totals["taskTimeTotals"]["estimateMinutes"], json!(240));
        let tracked = totals["taskTimeTotals"]["trackedSeconds"].as_i64().unwrap();
        assert!(tracked >= 120 * 60, "{tracked}");
        let ws_totals = e
            .run(&e.demo, "query($w: ID!) { workspaceTimeTotals(workspaceId: $w) { taskId } }", json!({ "w": e.ws }))
            .await;
        assert!(ws_totals["workspaceTimeTotals"].as_array().unwrap().iter().any(|t| t["taskId"] == json!(f.t1)));

        // Only the author edits or deletes an entry.
        let upd = "mutation($i: UpdateTimeEntryInput!) { updateTimeEntry(input: $i) { durationSeconds note } }";
        assert_eq!(
            e.err(&e.demo, upd, json!({ "i": { "id": entry, "minutes": 10, "requestId": "r" } })).await,
            "FORBIDDEN"
        );
        let u = e.run(&e.alex, upd, json!({ "i": { "id": entry, "minutes": 120, "requestId": "r" } })).await;
        assert_eq!(u["updateTimeEntry"]["durationSeconds"], json!(7200));
        assert_eq!(
            e.err(&e.alex, log, json!({ "i": { "taskId": f.t1, "workspaceId": e.ws, "date": "2026-11-16", "minutes": 0, "requestId": "r" } })).await,
            "BAD_USER_INPUT"
        );

        // Report by person and week, and CSV.
        let rep = e
            .run(
                &e.demo,
                "query($p: ID!) { projectTimeReport(projectId: $p, from: \"2026-11-01\", to: \"2026-11-30\") { teammateId weekStart seconds } }",
                json!({ "p": f.project }),
            )
            .await;
        let rows = rep["projectTimeReport"].as_array().unwrap();
        assert!(rows.iter().any(|r| r["teammateId"] == json!(e.alex) && r["weekStart"] == json!("2026-11-16") && r["seconds"] == json!(7200)));
        assert!(rows.iter().any(|r| r["teammateId"] == json!(e.demo) && r["weekStart"] == json!("2026-11-23") && r["seconds"] == json!(1800)));
        let csv = e
            .run(&e.demo, "query($p: ID!) { projectTimeReportCsv(projectId: $p, from: \"2026-11-01\", to: \"2026-11-30\") }", json!({ "p": f.project }))
            .await;
        let csv = csv["projectTimeReportCsv"].as_str().unwrap();
        assert!(csv.starts_with("Date,Week,Person,Task,Hours,Minutes,Note"));
        assert!(csv.contains("2026-11-16,2026-11-16,"));
        assert!(csv.contains("Draft"));

        // My Tasks totals.
        e.run(
            &e.demo,
            "mutation($i: AssignTaskInput!) { assignTask(input: $i) { task { id } } }",
            json!({ "i": { "id": f.t1, "assigneeId": e.alex, "workspaceId": e.ws, "requestId": "r" } }),
        )
        .await;
        let mine = e
            .run(&e.alex, "query($w: ID!) { myTimeTotals(workspaceId: $w) { estimateMinutes trackedSeconds } }", json!({ "w": e.ws }))
            .await;
        assert_eq!(mine["myTimeTotals"]["estimateMinutes"], json!(240));

        // Privacy: entries of a private project's task are hidden from outsiders.
        let p = e.project(true).await;
        e.run(&e.demo, log, json!({ "i": { "taskId": p.t1, "workspaceId": e.ws, "date": "2026-11-16", "minutes": 15, "requestId": "r" } }))
            .await;
        assert_eq!(
            e.err(&e.sam, "query($t: ID!) { taskTimeEntries(taskId: $t) { id } }", json!({ "t": p.t1 })).await,
            "NOT_FOUND"
        );
        let sam_totals = e
            .run(&e.sam, "query($w: ID!) { workspaceTimeTotals(workspaceId: $w) { taskId } }", json!({ "w": e.ws }))
            .await;
        assert!(!sam_totals["workspaceTimeTotals"].as_array().unwrap().iter().any(|t| t["taskId"] == json!(p.t1)));
        assert_eq!(
            e.err(&e.sam, start, json!({ "i": { "taskId": p.t1, "workspaceId": e.ws, "requestId": "r" } })).await,
            "NOT_FOUND"
        );
    })
    .await;
}

#[tokio::test]
async fn workload_aggregation_and_reschedule() {
    with_env(|e| async move {
        let f = e.project(false).await;
        e.set_tz(&e.demo, "UTC").await;
        let q = "query($w: ID!, $p: [ID!]!) { workload(workspaceId: $w, from: \"2026-11-16\", to: \"2026-11-29\", projectIds: $p) {
                   people { teammateId unit perWeek unscheduled }
                   tasks { taskId assigneeId start due }
                   days { teammateId date tasks minutes }
                   weeks { teammateId weekStart tasks overloaded } } }";
        // Alex: three tasks in the week of the 16th (one spans two days), one unscheduled.
        let a1 = e.task(&f.project, &f.s1, "A1", Some("2026-11-17T23:59:59Z")).await;
        let a2 = e.task(&f.project, &f.s1, "A2", Some("2026-11-18T23:59:59Z")).await;
        let a3 = e.task(&f.project, &f.s1, "A3", None).await;
        sqlx::query("UPDATE tasks SET start_date = '2026-11-16T00:00:00Z' WHERE id = $1")
            .bind(&a2)
            .execute(&e.db)
            .await
            .unwrap();
        for t in [&a1, &a2, &a3, &f.t1] {
            e.run(
                &e.demo,
                "mutation($i: AssignTaskInput!) { assignTask(input: $i) { task { id } } }",
                json!({ "i": { "id": t, "assigneeId": e.alex, "workspaceId": e.ws, "requestId": "r" } }),
            )
            .await;
        }
        e.run(
            &e.demo,
            "mutation($i: SetTaskEstimateInput!) { setTaskEstimate(input: $i) { estimateMinutes } }",
            json!({ "i": { "taskId": a2, "workspaceId": e.ws, "minutes": 180, "requestId": "r" } }),
        )
        .await;
        // Capacity: 2 tasks a week (alex sets their own).
        e.run(
            &e.alex,
            "mutation($i: SetWorkloadCapacityInput!) { setWorkloadCapacity(input: $i) { perWeek unit } }",
            json!({ "i": { "workspaceId": e.ws, "teammateId": e.alex, "unit": "TASKS", "perWeek": 2.0, "requestId": "r" } }),
        )
        .await;
        // Sam (a member) can't set alex's capacity.
        assert_eq!(
            e.err(&e.sam, "mutation($i: SetWorkloadCapacityInput!) { setWorkloadCapacity(input: $i) { perWeek } }",
                  json!({ "i": { "workspaceId": e.ws, "teammateId": e.alex, "unit": "HOURS", "perWeek": 1.0, "requestId": "r" } })).await,
            "FORBIDDEN"
        );
        let d = e.run(&e.demo, q, json!({ "w": e.ws, "p": [f.project] })).await["workload"].clone();
        let alex = d["people"].as_array().unwrap().iter().find(|p| p["teammateId"] == json!(e.alex)).unwrap().clone();
        assert_eq!(alex["perWeek"], json!(2.0));
        assert_eq!(alex["unscheduled"], json!(1));
        let days: Vec<&Value> = d["days"].as_array().unwrap().iter().filter(|x| x["teammateId"] == json!(e.alex)).collect();
        let on = |date: &str| days.iter().find(|x| x["date"] == json!(date)).map(|x| x["tasks"].as_i64().unwrap()).unwrap_or(0);
        assert_eq!(on("2026-11-16"), 1);
        assert_eq!(on("2026-11-17"), 2);
        assert_eq!(on("2026-11-18"), 1);
        let m = days.iter().find(|x| x["date"] == json!("2026-11-16")).unwrap()["minutes"].as_f64().unwrap();
        assert!((m - 60.0).abs() < 1e-6, "180 min over three days");
        let week = d["weeks"].as_array().unwrap().iter().find(|w| w["teammateId"] == json!(e.alex) && w["weekStart"] == json!("2026-11-16")).unwrap().clone();
        assert_eq!(week["tasks"], json!(3));
        assert_eq!(week["overloaded"], json!(true));

        // Drag A1 to Sam on the 25th.
        let r = e
            .run(
                &e.demo,
                "mutation($i: RescheduleWorkloadTaskInput!) { rescheduleWorkloadTask(input: $i) { id assigneeId dueDate } }",
                json!({ "i": { "taskId": a1, "workspaceId": e.ws, "dueDate": "2026-11-25", "assigneeId": e.sam, "requestId": "r" } }),
            )
            .await;
        assert_eq!(r["rescheduleWorkloadTask"]["assigneeId"], json!(e.sam));
        assert_eq!(r["rescheduleWorkloadTask"]["dueDate"], json!("2026-11-25T23:59:59Z"));
        // Moving A2 keeps its two-day span.
        e.run(
            &e.demo,
            "mutation($i: RescheduleWorkloadTaskInput!) { rescheduleWorkloadTask(input: $i) { id } }",
            json!({ "i": { "taskId": a2, "workspaceId": e.ws, "dueDate": "2026-11-20", "requestId": "r" } }),
        )
        .await;
        let start: chrono::DateTime<chrono::Utc> = sqlx::query_scalar("SELECT start_date FROM tasks WHERE id = $1")
            .bind(&a2)
            .fetch_one(&e.db)
            .await
            .unwrap();
        assert_eq!(start.to_rfc3339(), "2026-11-18T00:00:00+00:00");
        let d = e.run(&e.demo, q, json!({ "w": e.ws, "p": [f.project] })).await["workload"].clone();
        let week = d["weeks"].as_array().unwrap().iter().find(|w| w["teammateId"] == json!(e.alex) && w["weekStart"] == json!("2026-11-16")).unwrap().clone();
        assert_eq!(week["tasks"], json!(2));
        assert_eq!(week["overloaded"], json!(false));

        // Privacy: a private project's tasks don't count for outsiders.
        let p = e.project(true).await;
        e.run(
            &e.demo,
            "mutation($i: AssignTaskInput!) { assignTask(input: $i) { task { id } } }",
            json!({ "i": { "id": p.t1, "assigneeId": e.alex, "workspaceId": e.ws, "requestId": "r" } }),
        )
        .await;
        let all = "query($w: ID!) { workload(workspaceId: $w, from: \"2026-11-16\", to: \"2026-11-29\") { tasks { taskId } } }";
        let seen = |d: &Value| d["workload"]["tasks"].as_array().unwrap().iter().any(|t| t["taskId"] == json!(p.t1));
        assert!(seen(&e.run(&e.demo, all, json!({ "w": e.ws })).await));
        assert!(!seen(&e.run(&e.sam, all, json!({ "w": e.ws })).await));
    })
    .await;
}
