//! Integration tests for custom fields, saved views and bulk actions: every
//! field type (validation, set/clear), privacy (reads, writes, live events),
//! project fields and options, search filters, exports/imports, duplication,
//! saved views (personal vs shared), bulk actions (permissions per task,
//! atomicity, undo, one event per batch, positions).
//!
//! They need a Postgres server: set `PLANIO_TEST_DATABASE_URL`. Each test
//! creates a `planio_fields_*` database, seeds the demo data and drops it.

use std::{future::Future, panic::AssertUnwindSafe, time::Duration};

use async_graphql::{Request, Response, Variables};
use futures::{FutureExt, StreamExt};
use planio_api::{PlanioSchema, Viewer, build_schema};
use planio_core::{db::Db, events::EventBus, seed};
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
        "planio_fields_{}",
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
        let env = Env {
            schema: build_schema(db.clone(), EventBus::new()),
            db: db.clone(),
            demo: by_email(seed::teammate::DEMO_EMAIL).await,
            alex: by_email(email(seed::teammate::ALEX)).await,
            sam: by_email(email(seed::teammate::SAM)).await,
            ws: sqlx::query_scalar("SELECT id FROM workspaces WHERE name = $1")
                .bind(seed::workspace::MY_WORKSPACE)
                .fetch_one(&db)
                .await
                .unwrap(),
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

/// A subscription polled in the background (so it is listening right away).
struct Listener(tokio::sync::mpsc::UnboundedReceiver<Value>);

fn listen(schema: &PlanioSchema, viewer: &str, query: &str, vars: Value) -> Listener {
    let mut stream = subscribe(schema, viewer, query, vars);
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    tokio::spawn(async move {
        while let Some(r) = stream.next().await {
            assert!(r.errors.is_empty(), "{:?}", r.errors);
            if tx.send(r.data.into_json().unwrap()).is_err() {
                break;
            }
        }
    });
    Listener(rx)
}

/// The next event within `ms`, or `None`.
async fn next_within(l: &mut Listener, ms: u64) -> Option<Value> {
    tokio::time::timeout(Duration::from_millis(ms), l.0.recv())
        .await
        .ok()
        .flatten()
}

const CREATE_FIELD: &str = "mutation($input: CreateCustomFieldInput!) { createCustomField(input: $input) { id name type unit decimals numberFormat archived projectId options { id name color position archived } } }";
const SET_VALUE: &str = "mutation($input: SetTaskFieldValueInput!) { setTaskFieldValue(input: $input) { taskId fieldId value { text number date checked teammateId optionIds } } }";
const BULK: &str = "mutation($input: BulkUpdateTasksInput!) { bulkUpdateTasks(input: $input) { taskIds createdTaskIds deletedTaskIds tasks { id name assigneeId dueDate completed taskPriorityId } teammateTasks { id taskId teammateId teammateTaskSectionId } projectTasks { id taskId projectId projectTaskSectionId position } removedTeammateTaskIds removedProjectTaskIds fieldValues { taskId fieldId number optionIds } } }";

impl Env {
    async fn try_run(&self, viewer: &str, query: &str, vars: Value) -> Response {
        self.schema
            .execute(
                Request::new(query)
                    .variables(Variables::from_json(vars))
                    .data(Viewer {
                        teammate_id: Some(viewer.to_owned()),
                    }),
            )
            .await
    }

    async fn run(&self, viewer: &str, query: &str, vars: Value) -> Value {
        let resp = self.try_run(viewer, query, vars).await;
        assert!(resp.errors.is_empty(), "{query}\n=> {:?}", resp.errors);
        resp.data.into_json().unwrap()
    }

    async fn err(&self, viewer: &str, query: &str, vars: Value) -> String {
        code(&self.try_run(viewer, query, vars).await)
    }

    /// A project by demo (alex a member), two sections, three tasks.
    async fn project(&self, private: bool) -> Fixture {
        let p = self
            .run(
                &self.demo,
                "mutation($input: CreateProjectInput!) { createProject(input: $input) { id } }",
                json!({ "input": { "workspaceId": self.ws, "createdBy": self.demo, "name": "Fields",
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
        let s2 = planio_core::id::new_id("0AY");
        sqlx::query(
            "INSERT INTO project_task_sections (id, name, project_id) VALUES ($1, 'Later', $2)",
        )
        .bind(&s2)
        .bind(&project)
        .execute(&self.db)
        .await
        .unwrap();
        let mut tasks = Vec::new();
        for n in ["One", "Two", "Three"] {
            tasks.push(self.task(&project, &s1, n).await);
        }
        Fixture {
            project,
            s1,
            s2,
            tasks,
        }
    }

    async fn task(&self, project: &str, section: &str, name: &str) -> String {
        self.run(
            &self.demo,
            "mutation($input: CreateTimelineTaskInput!) { createTimelineTask(input: $input) { id } }",
            json!({ "input": { "projectId": project, "projectTaskSectionId": section, "name": name,
                               "workspaceId": self.ws, "requestId": "r" } }),
        )
        .await["createTimelineTask"]["id"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    async fn field(&self, project: Option<&str>, name: &str, ty: &str, extra: Value) -> Value {
        let mut input = json!({ "workspaceId": self.ws, "projectId": project, "name": name, "type": ty, "requestId": "r" });
        for (k, v) in extra.as_object().unwrap() {
            input[k] = v.clone();
        }
        self.run(&self.demo, CREATE_FIELD, json!({ "input": input }))
            .await["createCustomField"]
            .clone()
    }

    async fn set(&self, viewer: &str, task: &str, field: &str, value: Value) -> Response {
        self.try_run(
            viewer,
            SET_VALUE,
            json!({ "input": { "taskId": task, "fieldId": field, "workspaceId": self.ws, "value": value, "requestId": "r" } }),
        )
        .await
    }

    async fn values(&self, viewer: &str, tasks: &[String]) -> Vec<Value> {
        self.run(
            viewer,
            "query($t: [ID!]!) { taskFieldValues(taskIds: $t) { taskId fieldId text number date checked teammateId optionIds } }",
            json!({ "t": tasks }),
        )
        .await["taskFieldValues"]
            .as_array()
            .unwrap()
            .clone()
    }

    async fn bulk(&self, viewer: &str, tasks: &[String], action: Value) -> Response {
        self.try_run(
            viewer,
            BULK,
            json!({ "input": { "workspaceId": self.ws, "taskIds": tasks, "action": action, "requestId": "bulk" } }),
        )
        .await
    }
}

struct Fixture {
    project: String,
    s1: String,
    s2: String,
    tasks: Vec<String>,
}

fn s(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_owned()
}

#[tokio::test]
async fn every_field_type_validates_sets_and_clears() {
    with_env(|e| async move {
        let f = e.project(false).await;
        let t = &f.tasks[0];
        let text = e.field(None, "Notes", "TEXT", json!({})).await;
        let number = e
            .field(None, "Estimate", "NUMBER", json!({ "unit": "h", "decimals": 1, "numberFormat": "GROUPED" }))
            .await;
        let money = e.field(None, "Budget", "CURRENCY", json!({ "unit": "eur" })).await;
        let pct = e.field(None, "Progress", "PERCENT", json!({})).await;
        let date = e.field(None, "Launch", "DATE", json!({})).await;
        let single = e
            .field(None, "Stage", "SINGLE_SELECT", json!({ "options": [{ "name": "Draft" }, { "name": "Review", "color": "blue" }] }))
            .await;
        let multi = e
            .field(None, "Areas", "MULTI_SELECT", json!({ "options": [{ "name": "Web" }, { "name": "iOS" }, { "name": "API" }] }))
            .await;
        let person = e.field(None, "Reviewer", "PERSON", json!({})).await;
        let check = e.field(None, "Approved", "CHECKBOX", json!({})).await;
        let url = e.field(None, "Spec", "URL", json!({})).await;
        assert_eq!(money["unit"], json!("EUR"));
        assert_eq!(money["decimals"], json!(2));
        assert_eq!(number["numberFormat"], json!("GROUPED"));
        assert_eq!(single["options"][1]["color"], json!("blue"));
        assert_eq!(multi["options"].as_array().unwrap().len(), 3);

        // Bad definitions.
        for (ty, extra) in [
            ("TEXT", json!({ "options": [{ "name": "x" }] })),
            ("NUMBER", json!({ "decimals": 9 })),
            ("CURRENCY", json!({ "unit": "dollars" })),
            ("SINGLE_SELECT", json!({ "options": [{ "name": "a", "color": "neon" }] })),
        ] {
            let mut input = json!({ "workspaceId": e.ws, "name": "Bad", "type": ty, "requestId": "r" });
            for (k, v) in extra.as_object().unwrap() {
                input[k] = v.clone();
            }
            assert_eq!(e.err(&e.demo, CREATE_FIELD, json!({ "input": input })).await, "BAD_USER_INPUT", "{ty}");
        }

        let id = |v: &Value| s(&v["id"]);
        let opt = |v: &Value, i: usize| s(&v["options"][i]["id"]);
        // Valid values.
        for (field, value) in [
            (&text, json!({ "text": "  hello  " })),
            (&number, json!({ "number": 3.21 })),
            (&money, json!({ "number": 1200.5 })),
            (&pct, json!({ "number": 45 })),
            (&date, json!({ "date": "2026-12-24" })),
            (&single, json!({ "optionIds": [opt(&single, 1)] })),
            (&multi, json!({ "optionIds": [opt(&multi, 2), opt(&multi, 0)] })),
            (&person, json!({ "teammateId": e.alex })),
            (&check, json!({ "checked": true })),
            (&url, json!({ "text": "https://example.com/spec" })),
        ] {
            let r = e.set(&e.demo, t, &id(field), value.clone()).await;
            assert!(r.errors.is_empty(), "{} {value}: {:?}", field["name"], r.errors);
        }
        let vals = e.values(&e.demo, std::slice::from_ref(t)).await;
        assert_eq!(vals.len(), 10);
        // Each change is in the task history (`custom:<field id>`).
        let (field, new): (String, Value) = sqlx::query_as(
            "SELECT field, new_value FROM task_history WHERE task_id = $1 AND field = $2",
        )
        .bind(t)
        .bind(format!("custom:{}", id(&single)))
        .fetch_one(&e.db)
        .await
        .unwrap();
        assert_eq!(field, format!("custom:{}", id(&single)));
        assert_eq!(new["value"], json!("Review"));
        let v = |field: &Value| vals.iter().find(|v| v["fieldId"] == field["id"]).unwrap().clone();
        assert_eq!(v(&text)["text"], json!("hello"));
        assert_eq!(v(&number)["number"], json!(3.2));
        assert_eq!(v(&money)["number"], json!(1200.5));
        assert_eq!(v(&date)["date"], json!("2026-12-24"));
        assert_eq!(v(&single)["optionIds"], json!([opt(&single, 1)]));
        // Multi-select values come back in option order.
        assert_eq!(v(&multi)["optionIds"], json!([opt(&multi, 0), opt(&multi, 2)]));
        assert_eq!(v(&person)["teammateId"], json!(e.alex));
        assert_eq!(v(&check)["checked"], json!(true));

        // Invalid values.
        let other = e.field(None, "Other", "SINGLE_SELECT", json!({ "options": [{ "name": "z" }] })).await;
        for (field, value) in [
            (&text, json!({ "number": 1 })),
            (&number, json!({ "text": "ten" })),
            (&date, json!({ "date": "24/12/2026" })),
            (&single, json!({ "optionIds": [opt(&single, 0), opt(&single, 1)] })),
            (&single, json!({ "optionIds": [opt(&other, 0)] })),
            (&person, json!({ "teammateId": "0ACnobody" })),
            (&url, json!({ "text": "javascript:alert(1)" })),
        ] {
            let r = e.set(&e.demo, t, &id(field), value.clone()).await;
            assert_eq!(code(&r), "BAD_USER_INPUT", "{} {value}", field["name"]);
        }
        // Archived options can't be picked; archived fields can't be set.
        e.run(
            &e.demo,
            "mutation($input: UpdateCustomFieldOptionInput!) { updateCustomFieldOption(input: $input) { id } }",
            json!({ "input": { "id": opt(&single, 0), "archived": true, "requestId": "r" } }),
        )
        .await;
        assert_eq!(code(&e.set(&e.demo, t, &id(&single), json!({ "optionIds": [opt(&single, 0)] })).await), "BAD_USER_INPUT");
        e.run(
            &e.demo,
            "mutation($input: UpdateCustomFieldInput!) { updateCustomField(input: $input) { archived } }",
            json!({ "input": { "id": id(&url), "archived": true, "requestId": "r" } }),
        )
        .await;
        assert_eq!(code(&e.set(&e.demo, t, &id(&url), json!({ "text": "https://a.b/c" })).await), "BAD_USER_INPUT");
        let lib = e
            .run(&e.demo, "query($w: ID!) { libraryCustomFields(workspaceId: $w) { id } all: libraryCustomFields(workspaceId: $w, includeArchived: true) { id } }", json!({ "w": e.ws }))
            .await;
        assert_eq!(lib["libraryCustomFields"].as_array().unwrap().len(), 10);
        assert_eq!(lib["all"].as_array().unwrap().len(), 11);

        // Clearing: an empty value removes it; unchecking a checkbox too.
        let r = e.set(&e.demo, t, &id(&text), json!({})).await;
        assert_eq!(r.data.into_json().unwrap()["setTaskFieldValue"]["value"], Value::Null);
        e.set(&e.demo, t, &id(&check), json!({ "checked": false })).await;
        let vals = e.values(&e.demo, std::slice::from_ref(t)).await;
        assert!(!vals.iter().any(|v| v["fieldId"] == text["id"] || v["fieldId"] == check["id"]));

        // Deleting an option removes it from tasks; deleting the field all values.
        e.run(
            &e.demo,
            "mutation($input: DeleteCustomFieldOptionInput!) { deleteCustomFieldOption(input: $input) { id } }",
            json!({ "input": { "id": opt(&single, 1), "requestId": "r" } }),
        )
        .await;
        e.run(
            &e.demo,
            "mutation($input: DeleteCustomFieldInput!) { deleteCustomField(input: $input) { id } }",
            json!({ "input": { "id": id(&multi), "requestId": "r" } }),
        )
        .await;
        let vals = e.values(&e.demo, std::slice::from_ref(t)).await;
        assert!(!vals.iter().any(|v| v["fieldId"] == single["id"] || v["fieldId"] == multi["id"]));

        // Guests can read but not define library fields.
        sqlx::query("UPDATE workspace_teammates SET role = 'Guest' WHERE teammate_id = $1 AND workspace_id = $2")
            .bind(&e.sam)
            .bind(&e.ws)
            .execute(&e.db)
            .await
            .unwrap();
        assert_eq!(
            e.err(&e.sam, CREATE_FIELD, json!({ "input": { "workspaceId": e.ws, "name": "G", "type": "TEXT", "requestId": "r" } })).await,
            "FORBIDDEN"
        );
    })
    .await;
}

#[tokio::test]
async fn project_fields_options_and_task_detail() {
    with_env(|e| async move {
        let f = e.project(false).await;
        let other = e.project(false).await;
        let own = e
            .field(Some(&f.project), "Effort", "SINGLE_SELECT", json!({ "options": [{ "name": "S" }, { "name": "M" }, { "name": "L" }] }))
            .await;
        let lib = e.field(None, "Cost", "NUMBER", json!({})).await;
        let d = e
            .run(
                &e.demo,
                "mutation($input: ProjectCustomFieldInput!) { addCustomFieldToProject(input: $input) { fieldId columnVisible field { name } } }",
                json!({ "input": { "projectId": f.project, "fieldId": lib["id"], "requestId": "r" } }),
            )
            .await;
        let names: Vec<String> = d["addCustomFieldToProject"].as_array().unwrap().iter().map(|x| s(&x["field"]["name"])).collect();
        assert_eq!(names, vec!["Effort", "Cost"]);
        // A project field only applies to that project's tasks.
        let r = e.set(&e.demo, &other.tasks[0], &s(&own["id"]), json!({ "optionIds": [s(&own["options"][0]["id"])] })).await;
        assert_eq!(code(&r), "BAD_USER_INPUT");
        let r = e.set(&e.demo, &f.tasks[0], &s(&own["id"]), json!({ "optionIds": [s(&own["options"][2]["id"])] })).await;
        assert!(r.errors.is_empty(), "{:?}", r.errors);
        // Library fields can't be added from another workspace's view of things,
        // and a project field can't be added to another project.
        assert_eq!(
            e.err(
                &e.demo,
                "mutation($input: ProjectCustomFieldInput!) { addCustomFieldToProject(input: $input) { fieldId } }",
                json!({ "input": { "projectId": other.project, "fieldId": own["id"], "requestId": "r" } }),
            )
            .await,
            "BAD_USER_INPUT"
        );
        // Column settings.
        let d = e
            .run(
                &e.demo,
                "mutation($input: UpdateProjectCustomFieldInput!) { updateProjectCustomField(input: $input) { columnWidth columnOrder columnVisible boardVisible } }",
                json!({ "input": { "projectId": f.project, "fieldId": own["id"], "columnWidth": "180px", "columnOrder": 2, "boardVisible": true, "requestId": "r" } }),
            )
            .await;
        assert_eq!(d["updateProjectCustomField"], json!({ "columnWidth": "180px", "columnOrder": 2, "columnVisible": true, "boardVisible": true }));
        // Options reorder.
        let ids: Vec<String> = own["options"].as_array().unwrap().iter().rev().map(|o| s(&o["id"])).collect();
        let d = e
            .run(
                &e.demo,
                "mutation($input: ReorderCustomFieldOptionsInput!) { reorderCustomFieldOptions(input: $input) { options { name } } }",
                json!({ "input": { "fieldId": own["id"], "optionIds": ids, "requestId": "r" } }),
            )
            .await;
        assert_eq!(d["reorderCustomFieldOptions"]["options"], json!([{ "name": "L" }, { "name": "M" }, { "name": "S" }]));
        // Task detail: the project's fields in order, values.
        let d = e
            .run(&e.demo, "query($t: ID!) { taskCustomFields(taskId: $t) { fields { name } values { fieldId } } }", json!({ "t": f.tasks[0] }))
            .await;
        assert_eq!(d["taskCustomFields"]["fields"], json!([{ "name": "Effort" }, { "name": "Cost" }]));
        assert_eq!(d["taskCustomFields"]["values"].as_array().unwrap().len(), 1);
        // Removing a library field keeps values; removing the project's own field deletes it.
        e.set(&e.demo, &f.tasks[0], &s(&lib["id"]), json!({ "number": 5 })).await;
        let d = e
            .run(
                &e.demo,
                "mutation($input: ProjectCustomFieldInput!) { removeCustomFieldFromProject(input: $input) { fieldId } }",
                json!({ "input": { "projectId": f.project, "fieldId": lib["id"], "requestId": "r" } }),
            )
            .await;
        assert_eq!(d["removeCustomFieldFromProject"].as_array().unwrap().len(), 1);
        assert_eq!(e.values(&e.demo, std::slice::from_ref(&f.tasks[0])).await.len(), 2);
        e.run(
            &e.demo,
            "mutation($input: ProjectCustomFieldInput!) { removeCustomFieldFromProject(input: $input) { fieldId } }",
            json!({ "input": { "projectId": f.project, "fieldId": own["id"], "requestId": "r" } }),
        )
        .await;
        let gone = e.run(&e.demo, "query($id: ID!) { customField(id: $id) { id } }", json!({ "id": own["id"] })).await;
        assert_eq!(gone["customField"], Value::Null);
        // My Tasks columns of library fields.
        let d = e
            .run(
                &e.demo,
                "mutation($input: UpdateMyTasksCustomFieldColumnInput!) { updateMyTasksCustomFieldColumn(input: $input) { columnVisible columnOrder } }",
                json!({ "input": { "workspaceId": e.ws, "fieldId": lib["id"], "columnVisible": true, "columnOrder": 7, "requestId": "r" } }),
            )
            .await;
        assert_eq!(d["updateMyTasksCustomFieldColumn"], json!({ "columnVisible": true, "columnOrder": 7 }));
        let d = e.run(&e.demo, "query($w: ID!) { myTasksCustomFields(workspaceId: $w) { fieldId columnVisible } }", json!({ "w": e.ws })).await;
        assert!(d["myTasksCustomFields"].as_array().unwrap().iter().any(|x| x["fieldId"] == lib["id"] && x["columnVisible"] == json!(true)));
    })
    .await;
}

#[tokio::test]
async fn values_follow_task_privacy() {
    with_env(|e| async move {
        let f = e.project(true).await;
        let own = e.field(Some(&f.project), "Secret", "TEXT", json!({})).await;
        let lib = e.field(None, "Score", "NUMBER", json!({})).await;
        e.set(&e.demo, &f.tasks[0], &s(&own["id"]), json!({ "text": "classified" })).await;
        e.set(&e.demo, &f.tasks[0], &s(&lib["id"]), json!({ "number": 9 })).await;
        let (sam, alex) = (e.sam.as_str(), e.alex.as_str());
        // Members see; non-members don't (values, fields, project lists).
        assert_eq!(e.values(alex, std::slice::from_ref(&f.tasks[0])).await.len(), 2);
        assert!(e.values(sam, std::slice::from_ref(&f.tasks[0])).await.is_empty());
        let d = e.run(sam, "query($id: ID!) { customField(id: $id) { id } }", json!({ "id": own["id"] })).await;
        assert_eq!(d["customField"], Value::Null);
        for q in [
            "query($p: ID!) { projectCustomFields(projectId: $p) { fieldId } }",
            "query($p: ID!) { projectFieldValues(projectId: $p) { fieldId } }",
        ] {
            assert_eq!(e.err(sam, q, json!({ "p": f.project })).await, "NOT_FOUND", "{q}");
        }
        assert_eq!(
            e.err(sam, "query($t: ID!) { taskCustomFields(taskId: $t) { taskId } }", json!({ "t": f.tasks[0] })).await,
            "NOT_FOUND"
        );
        let all = e.run(sam, "query($w: ID!) { workspaceCustomFields(workspaceId: $w) { id } }", json!({ "w": e.ws })).await;
        assert!(!all["workspaceCustomFields"].as_array().unwrap().iter().any(|x| x["id"] == own["id"]));
        // Non-members can't write; even a library field.
        assert_eq!(code(&e.set(sam, &f.tasks[0], &s(&lib["id"]), json!({ "number": 1 })).await), "NOT_FOUND");
        // Search filters don't reveal hidden tasks.
        let q = "query($w: ID!, $f: TaskSearchInput) { searchTasks(workspaceId: $w, filter: $f) { id } }";
        let filter = json!({ "fieldFilters": [{ "fieldId": lib["id"], "op": "RANGE", "min": 5 }] });
        let d = e.run(alex, q, json!({ "w": e.ws, "f": filter })).await;
        assert_eq!(d["searchTasks"].as_array().unwrap().len(), 1);
        let d = e.run(sam, q, json!({ "w": e.ws, "f": filter })).await;
        assert!(d["searchTasks"].as_array().unwrap().is_empty());

        // Live: one event per change, only to those who may see the task.
        let sub = "subscription($w: ID!) { taskFieldValuesChanged(workspaceId: $w, requestId: \"other\") { values { taskId fieldId number } cleared { taskId fieldId } } }";
        let mut s_alex = listen(&e.schema, alex, sub, json!({ "w": e.ws }));
        let mut s_sam = listen(&e.schema, sam, sub, json!({ "w": e.ws }));
        tokio::time::sleep(Duration::from_millis(300)).await;
        e.set(&e.demo, &f.tasks[0], &s(&lib["id"]), json!({ "number": 10 })).await;
        let ev = next_within(&mut s_alex, 2000).await.expect("alex gets the change");
        assert_eq!(ev["taskFieldValuesChanged"]["values"][0]["number"], json!(10.0));
        assert!(next_within(&mut s_sam, 300).await.is_none());
        e.set(&e.demo, &f.tasks[0], &s(&lib["id"]), json!({})).await;
        let ev = next_within(&mut s_alex, 2000).await.unwrap();
        assert_eq!(ev["taskFieldValuesChanged"]["cleared"][0]["fieldId"], lib["id"]);
        // Field definition changes of a private project don't reach outsiders.
        let sub = "subscription($w: ID!) { customFieldsChanged(workspaceId: $w, requestId: \"other\") { projectId fieldId } }";
        let mut f_alex = listen(&e.schema, alex, sub, json!({ "w": e.ws }));
        let mut f_sam = listen(&e.schema, sam, sub, json!({ "w": e.ws }));
        tokio::time::sleep(Duration::from_millis(300)).await;
        e.run(
            &e.demo,
            "mutation($input: UpdateCustomFieldInput!) { updateCustomField(input: $input) { id } }",
            json!({ "input": { "id": own["id"], "name": "Renamed", "requestId": "r" } }),
        )
        .await;
        assert!(next_within(&mut f_alex, 2000).await.is_some());
        assert!(next_within(&mut f_sam, 300).await.is_none());
    })
    .await;
}

#[tokio::test]
async fn search_filters_by_field_values() {
    with_env(|e| async move {
        let f = e.project(false).await;
        let stage = e
            .field(None, "Stage", "MULTI_SELECT", json!({ "options": [{ "name": "A" }, { "name": "B" }] }))
            .await;
        let pts = e.field(None, "Points", "NUMBER", json!({})).await;
        let due = e.field(None, "Ship", "DATE", json!({})).await;
        let note = e.field(None, "Note", "TEXT", json!({})).await;
        let ok = e.field(None, "OK", "CHECKBOX", json!({})).await;
        let (a, b) = (s(&stage["options"][0]["id"]), s(&stage["options"][1]["id"]));
        let t = &f.tasks;
        e.set(&e.demo, &t[0], &s(&stage["id"]), json!({ "optionIds": [a, b] })).await;
        e.set(&e.demo, &t[1], &s(&stage["id"]), json!({ "optionIds": [b] })).await;
        e.set(&e.demo, &t[0], &s(&pts["id"]), json!({ "number": 3 })).await;
        e.set(&e.demo, &t[1], &s(&pts["id"]), json!({ "number": 8 })).await;
        e.set(&e.demo, &t[2], &s(&due["id"]), json!({ "date": "2026-12-01" })).await;
        e.set(&e.demo, &t[2], &s(&note["id"]), json!({ "text": "Needs Review" })).await;
        e.set(&e.demo, &t[1], &s(&ok["id"]), json!({ "checked": true })).await;
        let q = "query($w: ID!, $f: TaskSearchInput) { searchTasks(workspaceId: $w, filter: $f) { id } }";
        let find = async |filters: Value| -> Vec<String> {
            let d = e.run(&e.demo, q, json!({ "w": e.ws, "f": { "projectIds": [f.project], "fieldFilters": filters } })).await;
            let mut v: Vec<String> = d["searchTasks"].as_array().unwrap().iter().map(|x| s(&x["id"])).collect();
            v.sort();
            v
        };
        let sorted = |mut v: Vec<String>| {
            v.sort();
            v
        };
        assert_eq!(find(json!([{ "fieldId": stage["id"], "op": "ANY_OF", "ids": [a] }])).await, vec![t[0].clone()]);
        assert_eq!(find(json!([{ "fieldId": stage["id"], "op": "ALL_OF", "ids": [a, b] }])).await, vec![t[0].clone()]);
        assert_eq!(find(json!([{ "fieldId": stage["id"], "op": "NONE_OF", "ids": [a] }])).await, sorted(vec![t[1].clone(), t[2].clone()]));
        assert_eq!(find(json!([{ "fieldId": stage["id"], "op": "IS_NOT_SET" }])).await, vec![t[2].clone()]);
        assert_eq!(find(json!([{ "fieldId": pts["id"], "op": "RANGE", "min": 4 }])).await, vec![t[1].clone()]);
        assert_eq!(find(json!([{ "fieldId": due["id"], "op": "RANGE", "from": "2026-11-30", "to": "2026-12-02" }])).await, vec![t[2].clone()]);
        assert_eq!(find(json!([{ "fieldId": note["id"], "op": "CONTAINS", "text": "review" }])).await, vec![t[2].clone()]);
        assert_eq!(find(json!([{ "fieldId": ok["id"], "op": "IS_CHECKED" }])).await, vec![t[1].clone()]);
        assert_eq!(
            find(json!([{ "fieldId": pts["id"], "op": "IS_SET" }, { "fieldId": ok["id"], "op": "IS_NOT_CHECKED" }])).await,
            vec![t[0].clone()]
        );
        // Operators must fit the type; unknown fields are not found.
        let bad = e
            .err(&e.demo, q, json!({ "w": e.ws, "f": { "fieldFilters": [{ "fieldId": ok["id"], "op": "RANGE" }] } }))
            .await;
        assert_eq!(bad, "BAD_USER_INPUT");
        let bad = e
            .err(&e.demo, q, json!({ "w": e.ws, "f": { "fieldFilters": [{ "fieldId": "0FDnope", "op": "IS_SET" }] } }))
            .await;
        assert_eq!(bad, "NOT_FOUND");
    })
    .await;
}

#[tokio::test]
async fn exports_imports_and_duplicates_carry_fields() {
    with_env(|e| async move {
        let f = e.project(false).await;
        let stage = e
            .field(Some(&f.project), "Stage", "SINGLE_SELECT", json!({ "options": [{ "name": "Draft" }, { "name": "Done" }] }))
            .await;
        let cost = e.field(None, "Cost", "CURRENCY", json!({ "unit": "USD" })).await;
        let who = e.field(None, "Owner", "PERSON", json!({})).await;
        e.run(
            &e.demo,
            "mutation($input: ProjectCustomFieldInput!) { addCustomFieldToProject(input: $input) { fieldId } }",
            json!({ "input": { "projectId": f.project, "fieldId": cost["id"], "requestId": "r" } }),
        )
        .await;
        e.run(
            &e.demo,
            "mutation($input: ProjectCustomFieldInput!) { addCustomFieldToProject(input: $input) { fieldId } }",
            json!({ "input": { "projectId": f.project, "fieldId": who["id"], "requestId": "r" } }),
        )
        .await;
        let t = &f.tasks[0];
        e.set(&e.demo, t, &s(&stage["id"]), json!({ "optionIds": [s(&stage["options"][1]["id"])] })).await;
        e.set(&e.demo, t, &s(&cost["id"]), json!({ "number": 99.5 })).await;
        e.set(&e.demo, t, &s(&who["id"]), json!({ "teammateId": e.alex })).await;
        let alex_email: String = sqlx::query_scalar("SELECT email FROM teammates WHERE id = $1")
            .bind(&e.alex)
            .fetch_one(&e.db)
            .await
            .unwrap();

        // Intake forms: answers as text through the forms hook; an answer
        // that doesn't fit goes to the description.
        let t2 = &f.tasks[1];
        planio_core::repo::fields::forms::set_from_text(&e.db, t2, &s(&stage["id"]), "draft", "").await.unwrap();
        assert_eq!(e.values(&e.demo, std::slice::from_ref(t2)).await[0]["optionIds"], json!([s(&stage["options"][0]["id"])]));
        planio_core::repo::fields::forms::set_from_text(&e.db, t2, &s(&cost["id"]), "lots", "").await.unwrap();
        let desc: Value = sqlx::query_scalar("SELECT description FROM tasks WHERE id = $1").bind(t2).fetch_one(&e.db).await.unwrap();
        assert!(desc.to_string().contains("Cost: lots"), "{desc}");
        planio_core::repo::fields::forms::set_from_text(&e.db, t2, &s(&stage["id"]), "", "").await.unwrap();

        // CSV export: one column per field, values as text.
        let d = e
            .run(&e.demo, "query($p: ID!) { exportProject(projectId: $p, format: CSV) { content } }", json!({ "p": f.project }))
            .await;
        let csv = s(&d["exportProject"]["content"]);
        let header = csv.lines().next().unwrap();
        assert!(header.ends_with("Description,Stage,Cost,Owner"), "{header}");
        let row = csv.lines().find(|l| l.contains("One")).unwrap();
        assert!(row.ends_with(&format!("Done,99.50,{alex_email}")), "{row}");
        // JSON export: typed values per task.
        let d = e
            .run(&e.demo, "query($p: ID!) { exportProject(projectId: $p, format: JSON) { content } }", json!({ "p": f.project }))
            .await;
        let doc: Value = serde_json::from_str(&s(&d["exportProject"]["content"])).unwrap();
        let one = doc["sections"][0]["tasks"].as_array().unwrap().iter().find(|x| x["name"] == json!("One")).unwrap();
        assert_eq!(one["customFields"], json!({ "Stage": "Done", "Cost": 99.5, "Owner": alex_email }));

        // CSV import maps field columns; unknown options are created.
        let csv = format!("Name,Stage,Cost,Owner\nImported,Blocked,12.5,{alex_email}\nPlain,,,\n");
        e.run(
            &e.demo,
            "mutation($input: ImportProjectCsvInput!) { importProjectCsv(input: $input) { tasksCreated } }",
            json!({ "input": { "projectId": f.project, "csv": csv, "requestId": "r" } }),
        )
        .await;
        let imported: String = sqlx::query_scalar("SELECT id FROM tasks WHERE name = 'Imported'").fetch_one(&e.db).await.unwrap();
        let vals = e.values(&e.demo, std::slice::from_ref(&imported)).await;
        assert_eq!(vals.len(), 3);
        let stage_now = e.run(&e.demo, "query($id: ID!) { customField(id: $id) { options { name } } }", json!({ "id": stage["id"] })).await;
        assert_eq!(stage_now["customField"]["options"], json!([{ "name": "Draft" }, { "name": "Done" }, { "name": "Blocked" }]));

        // My Tasks export and import (library fields).
        sqlx::query("UPDATE tasks SET assignee_id = $1 WHERE id = $2").bind(&e.demo).bind(t).execute(&e.db).await.unwrap();
        let section: String = sqlx::query_scalar(
            "SELECT id FROM teammate_task_sections WHERE teammate_id = $1 AND workspace_id = $2 AND assigned LIMIT 1",
        )
        .bind(&e.demo)
        .bind(&e.ws)
        .fetch_one(&e.db)
        .await
        .unwrap();
        sqlx::query("INSERT INTO teammate_tasks (id, task_id, teammate_id, teammate_task_section_id, workspace_id) VALUES ($1, $2, $3, $4, $5)")
            .bind(planio_core::id::new_id("0BB"))
            .bind(t)
            .bind(&e.demo)
            .bind(&section)
            .bind(&e.ws)
            .execute(&e.db)
            .await
            .unwrap();
        let d = e
            .run(&e.demo, "query($w: ID!) { exportMyTasks(workspaceId: $w, format: CSV) { content } }", json!({ "w": e.ws }))
            .await;
        let csv = s(&d["exportMyTasks"]["content"]);
        assert!(csv.lines().next().unwrap().ends_with("Projects,Cost,Owner,Stage"), "{}", csv.lines().next().unwrap());
        let d = e
            .run(
                &e.demo,
                "mutation($input: ImportMyTasksCsvInput!) { importMyTasksCsv(input: $input) { taskIds } }",
                json!({ "input": { "workspaceId": e.ws, "csv": "Name,Cost\nMine,7\n", "requestId": "r" } }),
            )
            .await;
        let mine = s(&d["importMyTasksCsv"]["taskIds"][0]);
        assert_eq!(e.values(&e.demo, &[mine]).await[0]["number"], json!(7.0));

        // Duplicating a task copies its values.
        let d = e
            .run(
                &e.demo,
                "mutation($input: DuplicateTaskInput!) { duplicateTask(input: $input) { id } }",
                json!({ "input": { "taskId": t, "workspaceId": e.ws, "name": "One copy", "projects": true, "requestId": "r" } }),
            )
            .await;
        let copy = s(&d["duplicateTask"]["id"]);
        assert_eq!(e.values(&e.demo, std::slice::from_ref(&copy)).await.len(), 3);

        // Duplicating the project copies its own fields (new ids and options)
        // and library links, and maps the copied tasks' values.
        let d = e
            .run(
                &e.demo,
                "mutation($input: DuplicateProjectInput!) { duplicateProject(input: $input) { id } }",
                json!({ "input": { "id": f.project, "name": "Copy", "tasks": true, "requestId": "r" } }),
            )
            .await;
        let p2 = s(&d["duplicateProject"]["id"]);
        let fields = e
            .run(&e.demo, "query($p: ID!) { projectCustomFields(projectId: $p) { fieldId field { name projectId options { id name } } } }", json!({ "p": p2 }))
            .await;
        let fields = fields["projectCustomFields"].as_array().unwrap().clone();
        let names: Vec<String> = fields.iter().map(|x| s(&x["field"]["name"])).collect();
        assert_eq!(names, vec!["Stage", "Cost", "Owner"]);
        assert_ne!(fields[0]["fieldId"], stage["id"]);
        assert_eq!(fields[0]["field"]["projectId"], json!(p2));
        assert_eq!(fields[1]["fieldId"], cost["id"]);
        let copied: String = sqlx::query_scalar(
            "SELECT t.id FROM tasks t JOIN project_tasks pt ON pt.task_id = t.id WHERE pt.project_id = $1 AND t.name = 'One'",
        )
        .bind(&p2)
        .fetch_one(&e.db)
        .await
        .unwrap();
        let vals = e.values(&e.demo, &[copied]).await;
        let st = vals.iter().find(|v| v["fieldId"] == fields[0]["fieldId"]).unwrap();
        let done = fields[0]["field"]["options"].as_array().unwrap().iter().find(|o| o["name"] == json!("Done")).unwrap();
        assert_eq!(st["optionIds"], json!([done["id"]]));
    })
    .await;
}

#[tokio::test]
async fn saved_views_personal_and_shared() {
    with_env(|e| async move {
        let f = e.project(false).await;
        let pts = e.field(None, "Points", "NUMBER", json!({})).await;
        let create = "mutation($input: CreateSavedViewInput!) { createSavedView(input: $input) { id name viewKind shared isDefault config teammateId } }";
        let config = json!({ "sort": "DUE_DATE", "completed": "ALL", "filters": [{ "fieldId": pts["id"], "op": "RANGE", "min": 1 }],
                              "fieldSort": { "fieldId": pts["id"], "desc": true }, "columns": [{ "key": "ASSIGNEE", "visible": false, "width": "", "order": 1 }] });
        let shared = e
            .run(&e.alex, create, json!({ "input": { "workspaceId": e.ws, "projectId": f.project, "name": "Big", "viewKind": "board", "shared": true, "config": config, "requestId": "r" } }))
            .await["createSavedView"]
            .clone();
        assert_eq!(shared["config"]["fieldSort"]["desc"], json!(true));
        let personal = e
            .run(&e.alex, create, json!({ "input": { "workspaceId": e.ws, "projectId": f.project, "name": "Mine", "viewKind": "list", "config": {}, "requestId": "r" } }))
            .await["createSavedView"]
            .clone();
        let list = "query($w: ID!, $p: ID) { savedViews(workspaceId: $w, projectId: $p) { id name } }";
        let names = async |viewer: &str| -> Vec<String> {
            e.run(viewer, list, json!({ "w": e.ws, "p": f.project })).await["savedViews"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| s(&v["name"]))
                .collect()
        };
        assert_eq!(names(&e.alex).await, vec!["Big", "Mine"]);
        assert_eq!(names(&e.demo).await, vec!["Big"]);
        assert_eq!(names(&e.sam).await, vec!["Big"]);
        // Personal views: only the owner edits (others don't even see them).
        let update = "mutation($input: UpdateSavedViewInput!) { updateSavedView(input: $input) { name shared } }";
        assert_eq!(e.err(&e.demo, update, json!({ "input": { "id": personal["id"], "name": "x", "requestId": "r" } })).await, "NOT_FOUND");
        // Shared views: anyone who may change the project edits them; only the owner unshares.
        let d = e.run(&e.demo, update, json!({ "input": { "id": shared["id"], "name": "Bigger", "requestId": "r" } })).await;
        assert_eq!(d["updateSavedView"]["name"], json!("Bigger"));
        assert_eq!(e.err(&e.demo, update, json!({ "input": { "id": shared["id"], "shared": false, "requestId": "r" } })).await, "FORBIDDEN");
        // Bad configs.
        let bad = e
            .err(&e.alex, create, json!({ "input": { "workspaceId": e.ws, "projectId": f.project, "name": "B", "viewKind": "gantt", "config": {}, "requestId": "r" } }))
            .await;
        assert_eq!(bad, "BAD_USER_INPUT");
        let bad = e
            .err(&e.alex, create, json!({ "input": { "workspaceId": e.ws, "projectId": f.project, "name": "B", "viewKind": "list",
                                                       "config": { "filters": [{ "fieldId": pts["id"], "op": "IS_CHECKED" }] }, "requestId": "r" } }))
            .await;
        assert_eq!(bad, "BAD_USER_INPUT");
        // Private projects: outsiders can't see or create views.
        let private = e.project(true).await;
        assert_eq!(
            e.err(&e.sam, create, json!({ "input": { "workspaceId": e.ws, "projectId": private.project, "name": "Spy", "viewKind": "list", "config": {}, "requestId": "r" } })).await,
            "NOT_FOUND"
        );
        assert_eq!(e.err(&e.sam, list, json!({ "w": e.ws, "p": private.project })).await, "NOT_FOUND");

        // Default view: shared only; it also sets the project's default tab.
        let def = "mutation($input: SetSavedViewDefaultInput!) { setSavedViewDefault(input: $input) { isDefault } }";
        assert_eq!(e.err(&e.alex, def, json!({ "input": { "id": personal["id"], "requestId": "r" } })).await, "BAD_USER_INPUT");
        e.run(&e.alex, def, json!({ "input": { "id": shared["id"], "requestId": "r" } })).await;
        let dv: Option<String> = sqlx::query_scalar("SELECT default_view FROM projects WHERE id = $1").bind(&f.project).fetch_one(&e.db).await.unwrap();
        assert_eq!(dv.as_deref(), Some("board"));
        let d = e.run(&e.sam, "query($w: ID!, $p: ID) { defaultSavedView(workspaceId: $w, projectId: $p) { id } }", json!({ "w": e.ws, "p": f.project })).await;
        assert_eq!(d["defaultSavedView"]["id"], shared["id"]);
        // "Save layout as default" on another tab makes the saved view inactive.
        e.run(
            &e.demo,
            "mutation($input: SetProjectDefaultViewInput!) { setProjectDefaultView(input: $input) { defaultView } }",
            json!({ "input": { "id": f.project, "view": "list", "requestId": "r" } }),
        )
        .await;
        let d = e.run(&e.sam, "query($w: ID!, $p: ID) { defaultSavedView(workspaceId: $w, projectId: $p) { id } }", json!({ "w": e.ws, "p": f.project })).await;
        assert_eq!(d["defaultSavedView"], Value::Null);

        // My Tasks views are personal.
        let mt = e
            .run(&e.demo, create, json!({ "input": { "workspaceId": e.ws, "name": "Focus", "viewKind": "list", "config": {}, "requestId": "r" } }))
            .await["createSavedView"]
            .clone();
        assert_eq!(
            e.err(&e.demo, create, json!({ "input": { "workspaceId": e.ws, "name": "S", "viewKind": "list", "shared": true, "config": {}, "requestId": "r" } })).await,
            "BAD_USER_INPUT"
        );
        e.run(&e.demo, def, json!({ "input": { "id": mt["id"], "requestId": "r" } })).await;
        let d = e.run(&e.demo, "query($w: ID!) { savedViews(workspaceId: $w) { id isDefault } }", json!({ "w": e.ws })).await;
        assert_eq!(d["savedViews"], json!([{ "id": mt["id"], "isDefault": true }]));
        let d = e.run(&e.alex, "query($w: ID!) { savedViews(workspaceId: $w) { id } }", json!({ "w": e.ws })).await;
        assert_eq!(d["savedViews"], json!([]));

        // Live: shared changes reach project viewers, personal ones only the owner.
        let sub = "subscription($w: ID!) { savedViewsChanged(workspaceId: $w, requestId: \"other\") { viewId projectId } }";
        let mut s_demo = listen(&e.schema, &e.demo, sub, json!({ "w": e.ws }));
        let mut s_alex = listen(&e.schema, &e.alex, sub, json!({ "w": e.ws }));
        tokio::time::sleep(Duration::from_millis(300)).await;
        e.run(&e.alex, update, json!({ "input": { "id": personal["id"], "name": "Mine 2", "requestId": "r" } })).await;
        assert!(next_within(&mut s_alex, 2000).await.is_some());
        assert!(next_within(&mut s_demo, 300).await.is_none());
        e.run(&e.alex, update, json!({ "input": { "id": shared["id"], "name": "Big 3", "requestId": "r" } })).await;
        assert!(next_within(&mut s_demo, 2000).await.is_some());
        // Delete.
        e.run(&e.alex, "mutation($input: DeleteSavedViewInput!) { deleteSavedView(input: $input) { id } }", json!({ "input": { "id": personal["id"], "requestId": "r" } })).await;
        assert_eq!(names(&e.alex).await, vec!["Big 3"]);
    })
    .await;
}

#[tokio::test]
async fn bulk_actions_check_every_task_and_broadcast_once() {
    with_env(|e| async move {
        let f = e.project(false).await;
        let hidden = e.project(true).await;
        let t = f.tasks.clone();
        let tag: String = sqlx::query_scalar("SELECT id FROM tags WHERE workspace_id = $1 LIMIT 1")
            .bind(&e.ws)
            .fetch_one(&e.db)
            .await
            .unwrap();
        let pts = e.field(None, "Points", "NUMBER", json!({})).await;

        let sub = "subscription($w: ID!) { tasksBulkChanged(workspaceId: $w, requestId: \"other\") { taskIds tasks { id assigneeId } } }";
        let mut s_alex = listen(&e.schema, &e.alex, sub, json!({ "w": e.ws }));
        tokio::time::sleep(Duration::from_millis(300)).await;

        // Assign: one event for the whole batch.
        let r = e.bulk(&e.demo, &t, json!({ "type": "ASSIGN", "assigneeId": e.alex })).await;
        assert!(r.errors.is_empty(), "{:?}", r.errors);
        let d = r.data.into_json().unwrap();
        assert_eq!(d["bulkUpdateTasks"]["teammateTasks"].as_array().unwrap().len(), 3);
        let ev = next_within(&mut s_alex, 2000).await.expect("one event");
        assert_eq!(ev["tasksBulkChanged"]["taskIds"].as_array().unwrap().len(), 3);
        assert!(next_within(&mut s_alex, 300).await.is_none(), "only one event per batch");

        // Per-task checks: one task the viewer can't see fails the whole batch.
        sqlx::query("DELETE FROM project_teammates WHERE project_id = $1 AND teammate_id = $2")
            .bind(&hidden.project)
            .bind(&e.alex)
            .execute(&e.db)
            .await
            .unwrap();
        let mixed = vec![t[0].clone(), hidden.tasks[0].clone()];
        let r = e.bulk(&e.alex, &mixed, json!({ "type": "SET_COMPLETED", "completed": true })).await;
        assert_eq!(code(&r), "NOT_FOUND");
        let done: bool = sqlx::query_scalar("SELECT completed FROM tasks WHERE id = $1").bind(&t[0]).fetch_one(&e.db).await.unwrap();
        assert!(!done, "nothing changed");
        // Atomicity: a value that fails for one task rolls the batch back.
        let own = e.field(Some(&f.project), "Own", "NUMBER", json!({})).await;
        let other = e.project(false).await;
        let r = e
            .bulk(&e.demo, &[t[0].clone(), other.tasks[0].clone()], json!({ "type": "SET_FIELD_VALUE", "fieldId": own["id"], "value": { "number": 2 } }))
            .await;
        assert_eq!(code(&r), "BAD_USER_INPUT");
        assert!(e.values(&e.demo, std::slice::from_ref(&t[0])).await.is_empty());
        // Limits.
        let many: Vec<String> = (0..501).map(|i| format!("0BA{i}")).collect();
        assert_eq!(code(&e.bulk(&e.demo, &many, json!({ "type": "DELETE" })).await), "BAD_USER_INPUT");
        assert_eq!(code(&e.bulk(&e.demo, &[], json!({ "type": "DELETE" })).await), "BAD_USER_INPUT");

        // Due date, field value, tags, priority, completion.
        let r = e.bulk(&e.demo, &t, json!({ "type": "SET_DUE_DATE", "dueDate": "2026-12-31T00:00:00Z" })).await;
        assert!(r.errors.is_empty(), "{:?}", r.errors);
        let r = e.bulk(&e.demo, &t, json!({ "type": "SET_FIELD_VALUE", "fieldId": pts["id"], "value": { "number": 5 } })).await;
        let d = r.data.into_json().unwrap();
        assert_eq!(d["bulkUpdateTasks"]["fieldValues"].as_array().unwrap().len(), 3);
        e.bulk(&e.demo, &t, json!({ "type": "ADD_TAGS", "tagIds": [tag] })).await;
        e.bulk(&e.demo, &t, json!({ "type": "ADD_TAGS", "tagIds": [tag] })).await;
        let n: i64 = sqlx::query_scalar("SELECT count(*) FROM task_tags WHERE task_id = ANY($1)").bind(&t).fetch_one(&e.db).await.unwrap();
        assert_eq!(n, 3, "tags are not duplicated");
        e.bulk(&e.demo, &t[..1], json!({ "type": "REMOVE_TAGS", "tagIds": [tag] })).await;
        let priority: String = sqlx::query_scalar("SELECT id FROM task_priorities LIMIT 1").fetch_one(&e.db).await.unwrap();
        e.bulk(&e.demo, &t, json!({ "type": "SET_PRIORITY", "priorityId": priority })).await;
        let r = e.bulk(&e.demo, &t, json!({ "type": "SET_COMPLETED", "completed": true })).await;
        let d = r.data.into_json().unwrap();
        assert!(d["bulkUpdateTasks"]["tasks"].as_array().unwrap().iter().all(|x| x["completed"] == json!(true) && x["taskPriorityId"] == json!(priority)));

        // Move: appended to the target section in the given order.
        let order = vec![t[2].clone(), t[0].clone()];
        let r = e.bulk(&e.demo, &order, json!({ "type": "MOVE", "sectionId": f.s2 })).await;
        assert!(r.errors.is_empty(), "{:?}", r.errors);
        let rows: Vec<String> = sqlx::query_scalar("SELECT task_id FROM project_tasks WHERE project_task_section_id = $1 ORDER BY position")
            .bind(&f.s2)
            .fetch_all(&e.db)
            .await
            .unwrap();
        assert_eq!(rows, order);
        // Move to another project (leaves this one).
        let r = e
            .bulk(&e.demo, &t[1..2], json!({ "type": "MOVE", "sectionId": other.s1, "fromProjectId": f.project }))
            .await;
        let d = r.data.into_json().unwrap();
        assert_eq!(d["bulkUpdateTasks"]["removedProjectTaskIds"].as_array().unwrap().len(), 1);
        let projects: Vec<String> = sqlx::query_scalar("SELECT project_id FROM project_tasks WHERE task_id = $1").bind(&t[1]).fetch_all(&e.db).await.unwrap();
        assert_eq!(projects, vec![other.project.clone()]);

        // Duplicate: copies right after the originals, with values.
        let r = e.bulk(&e.demo, &order, json!({ "type": "DUPLICATE" })).await;
        let d = r.data.into_json().unwrap();
        let created: Vec<String> = d["bulkUpdateTasks"]["createdTaskIds"].as_array().unwrap().iter().map(s).collect();
        assert_eq!(created.len(), 2);
        let rows: Vec<String> = sqlx::query_scalar("SELECT task_id FROM project_tasks WHERE project_task_section_id = $1 ORDER BY position")
            .bind(&f.s2)
            .fetch_all(&e.db)
            .await
            .unwrap();
        assert_eq!(rows, vec![t[2].clone(), created[0].clone(), t[0].clone(), created[1].clone()]);
        assert_eq!(e.values(&e.demo, &created).await.len(), 2);

        // Delete + one Undo for the batch.
        let batch = vec![t[0].clone(), t[2].clone(), created[0].clone()];
        let r = e.bulk(&e.demo, &batch, json!({ "type": "DELETE" })).await;
        let d = r.data.into_json().unwrap();
        assert_eq!(d["bulkUpdateTasks"]["deletedTaskIds"].as_array().unwrap().len(), 3);
        let left: i64 = sqlx::query_scalar("SELECT count(*) FROM project_tasks WHERE task_id = ANY($1)").bind(&batch).fetch_one(&e.db).await.unwrap();
        assert_eq!(left, 0);
        let d = e
            .run(
                &e.demo,
                "mutation($input: BulkUndeleteTasksInput!) { bulkUndeleteTasks(input: $input) { taskIds projectTasks { taskId projectTaskSectionId } } }",
                json!({ "input": { "workspaceId": e.ws, "taskIds": batch, "requestId": "r" } }),
            )
            .await;
        assert_eq!(d["bulkUndeleteTasks"]["projectTasks"].as_array().unwrap().len(), 3);
        let rows: Vec<String> = sqlx::query_scalar("SELECT task_id FROM project_tasks WHERE project_task_section_id = $1 ORDER BY position")
            .bind(&f.s2)
            .fetch_all(&e.db)
            .await
            .unwrap();
        assert_eq!(rows, vec![t[2].clone(), created[0].clone(), t[0].clone(), created[1].clone()], "restored in place");

        // My Tasks move: only into the viewer's own sections.
        let mine: Vec<String> = sqlx::query_scalar("SELECT id FROM teammate_task_sections WHERE teammate_id = $1 AND workspace_id = $2 ORDER BY position")
            .bind(&e.alex)
            .bind(&e.ws)
            .fetch_all(&e.db)
            .await
            .unwrap();
        let target = mine.last().unwrap();
        let r = e.bulk(&e.alex, &[t[0].clone(), t[2].clone()], json!({ "type": "MOVE", "sectionId": target })).await;
        assert!(r.errors.is_empty(), "{:?}", r.errors);
        assert_eq!(code(&e.bulk(&e.demo, &[t[0].clone()], json!({ "type": "MOVE", "sectionId": target })).await), "NOT_FOUND");
        // Unassign removes the My Tasks rows.
        let r = e.bulk(&e.demo, &t, json!({ "type": "ASSIGN" })).await;
        let d = r.data.into_json().unwrap();
        assert_eq!(d["bulkUpdateTasks"]["removedTeammateTaskIds"].as_array().unwrap().len(), 3);
        let _ = f.s1;
    })
    .await;
}
