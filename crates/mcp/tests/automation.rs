//! MCP work-management tools: repeat rules, project rules, timers, time
//! entries and the workload summary.

mod common;

use common::App;
use serde_json::json;

#[tokio::test]
async fn automation_tools() {
    let Some(app) = App::start(false).await else {
        return;
    };
    let rw = app.token(&app.demo, &["read", "write"]).await;
    let ro = app.token(&app.demo, &["read"]).await;

    let p = app
        .ok(
            &rw,
            "create_project",
            json!({ "workspace_id": app.ws, "name": "Automations" }),
        )
        .await;
    let project = p["project"]["id"].as_str().unwrap().to_owned();
    let task = app
        .ok(
            &rw,
            "create_task",
            json!({ "project_id": project, "name": "Pay invoices", "due_date": "2030-01-15", "assignee": "me" }),
        )
        .await;
    let task_id = task["id"].as_str().unwrap().to_owned();

    // Repeat: monthly on the 2nd Tuesday, three times.
    let r = app
        .ok(
            &rw,
            "set_repeat",
            json!({ "task_id": task_id, "frequency": "monthly", "nth": 2, "nth_weekday": "tue", "count": 3 }),
        )
        .await;
    assert_eq!(r["summary"], "Monthly on the 2nd Tuesday");
    assert_eq!(r["maxCount"], 3);
    let (is_err, msg, _) = app
        .call(
            &rw,
            "set_repeat",
            json!({ "task_id": task_id, "frequency": "hourly" }),
        )
        .await;
    assert!(is_err && msg.contains("unknown frequency"), "{msg}");
    let cleared = app
        .ok(&rw, "clear_repeat", json!({ "task_id": task_id }))
        .await;
    assert_eq!(cleared["wasRepeating"], true);

    // Rules: from a template and from parts, then listed and toggled.
    let t = app
        .ok(
            &rw,
            "create_rule",
            json!({ "project_id": project, "template": "completed_to_done" }),
        )
        .await;
    assert_eq!(t["name"], "When completed, move to Done");
    let custom = app
        .ok(
            &rw,
            "create_rule",
            json!({ "project_id": project, "name": "Comment reopens",
                    "trigger": { "type": "COMMENT_ADDED" }, "actions": [{ "type": "MARK_INCOMPLETE" }] }),
        )
        .await;
    let rule_id = custom["id"].as_str().unwrap().to_owned();
    let toggled = app
        .ok(
            &rw,
            "toggle_rule",
            json!({ "rule_id": rule_id, "enabled": false }),
        )
        .await;
    assert_eq!(toggled["enabled"], false);
    let listed = app
        .ok(&ro, "list_rules", json!({ "project_id": project }))
        .await;
    assert_eq!(listed["rules"].as_array().unwrap().len(), 2);
    assert!(listed["templates"].as_array().unwrap().len() >= 4);
    // Read-only tokens can't create rules.
    let (is_err, _, _) = app
        .call(
            &ro,
            "create_rule",
            json!({ "project_id": project, "template": "completed_to_done" }),
        )
        .await;
    assert!(is_err);

    // Time: timer and a manual entry.
    let started = app
        .ok(&rw, "start_timer", json!({ "task_id": task_id }))
        .await;
    assert_eq!(started["running"], true);
    let stopped = app.ok(&rw, "stop_timer", json!({})).await;
    assert_eq!(stopped["taskId"], task_id);
    let again = app.ok(&rw, "stop_timer", json!({})).await;
    assert_eq!(again["stopped"], false);
    let logged = app
        .ok(&rw, "log_time", json!({ "task_id": task_id, "duration": "1h 30m", "date": "2030-01-14", "note": "Reconciled" }))
        .await;
    assert_eq!(logged["entry"]["durationSeconds"], 5400);
    assert!(logged["taskTotals"]["trackedSeconds"].as_i64().unwrap() >= 5400);

    // Workload around the due date.
    let w = app
        .ok(
            &ro,
            "workload_summary",
            json!({ "workspace_id": app.ws, "from": "2030-01-14", "weeks": 1 }),
        )
        .await;
    let me = w["people"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["teammateId"] == app.demo.as_str())
        .unwrap()
        .clone();
    assert!(
        me["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["id"] == task_id.as_str())
    );
    assert_eq!(me["weeks"][0]["weekStart"], "2030-01-14");
    app.stop().await;
}
