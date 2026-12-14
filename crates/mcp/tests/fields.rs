//! MCP tools for custom fields, saved views and bulk updates.

mod common;

use common::App;
use serde_json::{Value, json};

#[tokio::test]
async fn field_view_and_bulk_tools() {
    let Some(app) = App::start(false).await else {
        return;
    };
    let rw = app.token(&app.demo, &["read", "write"]).await;
    let ro = app.token(&app.demo, &["read"]).await;
    let create =
        "mutation($input: CreateCustomFieldInput!) { createCustomField(input: $input) { id } }";
    let stage = app
        .gql(
            &app.demo,
            create,
            json!({ "input": { "workspaceId": app.ws, "name": "Stage", "type": "MULTI_SELECT",
                                "options": [{ "name": "Web" }, { "name": "API" }], "requestId": "r" } }),
        )
        .await["createCustomField"]["id"]
        .clone();
    app.gql(
        &app.demo,
        create,
        json!({ "input": { "workspaceId": app.ws, "name": "Points", "type": "NUMBER", "requestId": "r" } }),
    )
    .await;
    app.gql(
        &app.demo,
        create,
        json!({ "input": { "workspaceId": app.ws, "name": "Reviewer", "type": "PERSON", "requestId": "r" } }),
    )
    .await;

    // Tools are listed by scope.
    let (_, _, list) = app.rpc(Some(&ro), "tools/list", json!({})).await;
    let names: Vec<String> = list["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap().to_owned())
        .collect();
    for t in [
        "list_fields",
        "get_task_fields",
        "list_saved_views",
        "apply_saved_view",
    ] {
        assert!(names.contains(&t.to_owned()), "read-only token misses {t}");
    }
    assert!(!names.contains(&"set_field_values".to_owned()));
    assert!(!names.contains(&"bulk_update_tasks".to_owned()));

    let fields = app
        .ok(&rw, "list_fields", json!({ "workspace_id": app.ws }))
        .await;
    let fnames: Vec<&str> = fields["fields"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["name"].as_str().unwrap())
        .collect();
    assert_eq!(fnames, vec!["Points", "Reviewer", "Stage"]);
    assert_eq!(fields["fields"][2]["options"][1]["name"], "API");

    // Two tasks in My Tasks; values by name.
    let mut tasks = Vec::new();
    for n in ["Alpha", "Beta"] {
        let t = app
            .ok(
                &rw,
                "create_task",
                json!({ "workspace_id": app.ws, "name": n }),
            )
            .await;
        tasks.push(t["id"].as_str().unwrap().to_owned());
    }
    let r = app
        .ok(
            &rw,
            "set_field_values",
            json!({ "task_id": tasks[0], "values": [
                { "field": "stage", "value": ["Web", "api"] },
                { "field": "Points", "value": "5" },
                { "field": "Reviewer", "value": "me" },
            ] }),
        )
        .await;
    assert_eq!(r["updated"].as_array().unwrap().len(), 3);
    let (err, text, _) = app
        .call(
            &rw,
            "set_field_values",
            json!({ "task_id": tasks[0], "values": [{ "field": "Stage", "value": ["Desktop"] }] }),
        )
        .await;
    assert!(err && text.contains("not an option"), "{text}");
    let got = app
        .ok(&rw, "get_task_fields", json!({ "task_id": tasks[0] }))
        .await;
    let by = |n: &str| {
        got["fields"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["name"] == n)
            .cloned()
            .unwrap()
    };
    assert_eq!(by("Stage")["value"], json!(["Web", "API"]));
    assert_eq!(by("Points")["value"], json!(5.0));
    assert_eq!(by("Reviewer")["value"]["id"], json!(app.demo));
    // Clear one.
    app.ok(
        &rw,
        "set_field_values",
        json!({ "task_id": tasks[0], "values": [{ "field": "Reviewer", "value": null }] }),
    )
    .await;
    let got = app
        .ok(&rw, "get_task_fields", json!({ "task_id": tasks[0] }))
        .await;
    assert!(
        !got["fields"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["name"] == "Reviewer")
    );

    // Bulk: set a field on both, complete; limits; read-only refused.
    let r = app
        .ok(
            &rw,
            "bulk_update_tasks",
            json!({ "task_ids": tasks, "action": "set_field", "field": "Points", "value": 8 }),
        )
        .await;
    assert_eq!(r["changed"], 2);
    let r = app
        .ok(
            &rw,
            "bulk_update_tasks",
            json!({ "task_ids": tasks, "action": "add_tags", "tags": ["bulk-mcp"] }),
        )
        .await;
    assert_eq!(r["changed"], 2);
    let many: Vec<String> = (0..101).map(|_| tasks[0].clone()).collect();
    let (err, text, _) = app
        .call(
            &rw,
            "bulk_update_tasks",
            json!({ "task_ids": many, "action": "complete" }),
        )
        .await;
    assert!(err && text.contains("at most 100"), "{text}");
    let (err, _, _) = app
        .call(
            &ro,
            "bulk_update_tasks",
            json!({ "task_ids": tasks, "action": "complete" }),
        )
        .await;
    assert!(err);
    let (err, text, _) = app
        .call(
            &rw,
            "bulk_update_tasks",
            json!({ "task_ids": tasks, "action": "explode" }),
        )
        .await;
    assert!(err && text.contains("unknown action"), "{text}");
    let points: Vec<f64> = sqlx::query_scalar(
        "SELECT number_value FROM task_custom_field_values v JOIN custom_fields f ON f.id = v.field_id WHERE f.name = 'Points' ORDER BY task_id",
    )
    .fetch_all(&app.db)
    .await
    .unwrap();
    assert_eq!(points, vec![8.0, 8.0]);

    // Saved views: list and apply (filters run on the server).
    app.gql(
        &app.demo,
        "mutation($input: CreateSavedViewInput!) { createSavedView(input: $input) { id } }",
        json!({ "input": { "workspaceId": app.ws, "name": "Web work", "viewKind": "list",
                            "config": { "filters": [{ "fieldId": stage, "op": "ANY_OF", "ids": [fields["fields"][2]["options"][0]["id"]] }] },
                            "requestId": "r" } }),
    )
    .await;
    let views = app
        .ok(&ro, "list_saved_views", json!({ "workspace_id": app.ws }))
        .await;
    let view = views["views"][0].clone();
    assert_eq!(view["name"], "Web work");
    let applied = app
        .ok(&ro, "apply_saved_view", json!({ "view_id": view["id"] }))
        .await;
    let names: Vec<&str> = applied["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t: &Value| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, vec!["Alpha"]);
    let (err, _, _) = app
        .call(&ro, "apply_saved_view", json!({ "view_id": "0FVnope" }))
        .await;
    assert!(err);

    // Bulk delete.
    let r = app
        .ok(
            &rw,
            "bulk_update_tasks",
            json!({ "task_ids": tasks, "action": "delete" }),
        )
        .await;
    assert_eq!(r["deletedTaskIds"].as_array().unwrap().len(), 2);
    app.stop().await;
}
