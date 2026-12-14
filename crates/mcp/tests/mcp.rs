//! End-to-end MCP tests over Streamable HTTP: auth challenge, initialize,
//! tools/list per scope, and tools/call for reads and writes (checked through
//! GraphQL, as the web UI sees them).

mod common;

use common::App;
use serde_json::{Value, json};

#[tokio::test]
async fn unauthenticated_requests_get_a_401_with_resource_metadata() {
    let Some(app) = App::start(false).await else {
        return;
    };
    let (status, headers, _) = app.rpc(None, "tools/list", json!({})).await;
    assert_eq!(status, 401);
    let challenge = headers["www-authenticate"].to_str().unwrap();
    assert!(challenge.starts_with("Bearer "), "{challenge}");
    assert!(
        challenge.contains(&format!(
            r#"resource_metadata="{}/.well-known/oauth-protected-resource""#,
            app.base
        )),
        "{challenge}"
    );
    // A bad or revoked token is rejected the same way.
    let (status, _, _) = app
        .rpc(
            Some("plnio_pat_0XAX_0000000000000000000000000000000000000000000000000000000000000000"),
            "tools/list",
            json!({}),
        )
        .await;
    assert_eq!(status, 401);
    // Cookies don't authenticate /mcp.
    let cookie = app.session_cookie(&app.demo).await;
    let res = app
        .http
        .post(format!("{}/mcp", app.base))
        .header("Cookie", cookie)
        .header("Accept", "application/json, text/event-stream")
        .header("Content-Type", "application/json")
        .body(r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 401);

    // The metadata it points to.
    let meta: Value = app
        .http
        .get(format!("{}/.well-known/oauth-protected-resource", app.base))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(meta["resource"], format!("{}/mcp", app.base));
    assert_eq!(meta["authorization_servers"][0], app.base);
    app.stop().await;
}

#[tokio::test]
async fn initialize_and_list_tools_by_scope() {
    let Some(app) = App::start(false).await else {
        return;
    };
    let rw = app.token(&app.demo, &["read", "write"]).await;
    let ro = app.token(&app.demo, &["read"]).await;

    let init = app.initialize(&rw).await;
    assert_eq!(init["result"]["serverInfo"]["name"], "planio");
    assert!(init["result"]["capabilities"]["tools"].is_object());
    assert!(init["result"]["capabilities"]["prompts"].is_object());
    assert!(
        init["result"]["instructions"]
            .as_str()
            .unwrap()
            .contains("whoami")
    );

    let names = |v: &Value| -> Vec<String> {
        v["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap().to_owned())
            .collect()
    };
    let (_, _, all) = app.rpc(Some(&rw), "tools/list", json!({})).await;
    let all_names = names(&all);
    for t in [
        "whoami",
        "list_workspaces",
        "list_projects",
        "list_sections",
        "list_teammates",
        "list_tags",
        "search",
        "get_task",
        "list_my_tasks",
        "list_project_tasks",
        "list_inbox",
        "list_attachments",
        "list_notifications",
        "mark_notifications_read",
        "archive_notifications",
        "set_reminder",
        "list_reminders",
        "cancel_reminder",
        "task_history",
        "create_task",
        "update_task",
        "move_task",
        "delete_task",
        "undelete_task",
        "add_subtask",
        "add_comment",
        "edit_comment",
        "delete_comment",
        "like",
        "add_tag",
        "remove_tag",
        "add_collaborator",
        "remove_collaborator",
        "create_project",
        "update_project",
        "create_section",
        "rename_section",
        "delete_section",
        "upload_attachment",
        "list_docs",
        "read_doc",
        "create_doc",
        "update_doc",
        "list_forms",
        "list_form_submissions",
        "list_webhook_deliveries",
    ] {
        assert!(all_names.contains(&t.to_owned()), "missing {t}");
    }
    // Every tool has a description and an object input schema.
    for tool in all["result"]["tools"].as_array().unwrap() {
        assert!(
            tool["description"].as_str().is_some_and(|d| d.len() > 10),
            "{tool}"
        );
        assert_eq!(tool["inputSchema"]["type"], "object", "{tool}");
    }
    let create = all["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == "create_task")
        .unwrap();
    assert!(create["inputSchema"]["properties"]["due_date"].is_object());
    assert_eq!(create["inputSchema"]["required"], json!(["name"]));

    let (_, _, read_only) = app.rpc(Some(&ro), "tools/list", json!({})).await;
    let ro_names = names(&read_only);
    assert!(ro_names.contains(&"get_task".to_owned()));
    assert!(ro_names.contains(&"search".to_owned()));
    assert!(!ro_names.contains(&"create_task".to_owned()));
    assert!(!ro_names.contains(&"delete_task".to_owned()));

    // Prompts and resources.
    let (_, _, prompts) = app.rpc(Some(&ro), "prompts/list", json!({})).await;
    let prompt_names: Vec<&str> = prompts["result"]["prompts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["name"].as_str().unwrap())
        .collect();
    assert!(prompt_names.contains(&"plan_my_day") && prompt_names.contains(&"summarize_project"));
    let (_, _, prompt) = app
        .rpc(
            Some(&ro),
            "prompts/get",
            json!({ "name": "summarize_project", "arguments": { "project": "Launch" } }),
        )
        .await;
    assert!(
        prompt["result"]["messages"][0]["content"]["text"]
            .as_str()
            .unwrap()
            .contains("Launch")
    );
    let (_, _, resources) = app.rpc(Some(&ro), "resources/list", json!({})).await;
    let first = resources["result"]["resources"][0]["uri"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(first.starts_with("planio://projects/"));
    let (_, _, read) = app
        .rpc(Some(&ro), "resources/read", json!({ "uri": first }))
        .await;
    let text = read["result"]["contents"][0]["text"].as_str().unwrap();
    assert!(serde_json::from_str::<Value>(text).unwrap()["sections"].is_array());
    app.stop().await;
}

#[tokio::test]
async fn read_only_tokens_cannot_write() {
    let Some(app) = App::start(false).await else {
        return;
    };
    let ro = app.token(&app.demo, &["read"]).await;
    let (err, text, _) = app
        .call(&ro, "create_task", json!({ "name": "nope" }))
        .await;
    assert!(err);
    assert!(text.contains("read-only"), "{text}");
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM tasks WHERE name = 'nope'")
        .fetch_one(&app.db)
        .await
        .unwrap();
    assert_eq!(n, 0);
    // Reads work.
    let me = app.ok(&ro, "whoami", json!({})).await;
    assert_eq!(me["teammate"]["id"], app.demo);
    assert_eq!(me["scopes"], json!(["read"]));
    app.stop().await;
}

#[tokio::test]
async fn task_lifecycle_through_tools() {
    let Some(app) = App::start(false).await else {
        return;
    };
    let rw = app.token(&app.demo, &["read", "write"]).await;
    let other_name: String = sqlx::query_scalar("SELECT name FROM teammates WHERE id = $1")
        .bind(&app.other)
        .fetch_one(&app.db)
        .await
        .unwrap();

    let me = app.ok(&rw, "whoami", json!({})).await;
    assert_eq!(me["teammate"]["id"], app.demo);
    let ws_args = json!({ "workspace_id": app.ws });
    let projects = app.ok(&rw, "list_projects", ws_args.clone()).await;
    assert!(!projects["projects"].as_array().unwrap().is_empty());
    let teammates = app.ok(&rw, "list_teammates", ws_args.clone()).await;
    assert!(teammates["teammates"].as_array().unwrap().len() >= 2);
    let sections = app.ok(&rw, "list_sections", ws_args.clone()).await;
    let my_sections = sections["myTasksSections"].as_array().unwrap().clone();
    assert!(!my_sections.is_empty());

    // Create in My Tasks with Markdown, a mention, a tag, a due date and priority.
    let created = app
        .ok(
            &rw,
            "create_task",
            json!({
                "workspace_id": app.ws,
                "name": "Write the MCP launch post",
                "description": format!("Draft **intro** and ask @{other_name} to review.\n\n- outline\n- publish"),
                "due_date": "2030-01-15",
                "due_time": "09:30",
                "utc_offset": "+06:00",
                "priority": "high",
                "tags": ["mcp-test"],
            }),
        )
        .await;
    let task_id = created["id"].as_str().unwrap().to_owned();
    assert_eq!(created["priority"], "High");
    assert_eq!(created["dueDate"], "2030-01-15T17:59:59Z");
    assert_eq!(created["dueTime"], "2030-01-15T03:30:00Z");
    assert_eq!(created["tags"][0]["name"], "mcp-test");
    assert!(
        created["description"]
            .as_str()
            .unwrap()
            .contains(&format!("@{other_name}"))
    );

    // The web UI (GraphQL as the same teammate) sees it, with ProseMirror JSON.
    let d = app
        .gql(
            &app.demo,
            "query($id: ID!) { task(where: {id: $id}) { name isNew assigneeId description } teammateTasks(where: {taskID: $id}) { edges { node { teammateId } } } }",
            json!({ "id": task_id }),
        )
        .await;
    assert_eq!(d["task"]["name"], "Write the MCP launch post");
    assert_eq!(d["task"]["isNew"], false);
    assert_eq!(d["task"]["assigneeId"], app.demo);
    let doc = d["task"]["description"].to_string();
    assert!(
        doc.contains(r#""type":"mention""#) && doc.contains(&app.other),
        "{doc}"
    );
    assert!(
        doc.contains(r#""type":"bold""#) && doc.contains(r#""type":"list""#),
        "{doc}"
    );
    assert_eq!(
        d["teammateTasks"]["edges"][0]["node"]["teammateId"],
        app.demo
    );

    // Listed and searchable.
    let mine = app
        .ok(&rw, "list_my_tasks", json!({ "workspace_id": app.ws, "due_after": "2030-01-01", "due_before": "2030-01-31" }))
        .await;
    assert!(
        mine["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["id"] == task_id.as_str())
    );
    let found = app
        .ok(
            &rw,
            "search",
            json!({ "workspace_id": app.ws, "query": "mcp launch", "kinds": ["tasks"] }),
        )
        .await;
    assert!(
        found["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["id"] == task_id.as_str()),
        "{found}"
    );

    // Comment, like, subtask, collaborator.
    let comment = app
        .ok(
            &rw,
            "add_comment",
            json!({ "task_id": task_id, "text": format!("Ping @{other_name}: _soon_") }),
        )
        .await;
    let comment_id = comment["comment"]["id"].as_str().unwrap().to_owned();
    app.ok(
        &rw,
        "edit_comment",
        json!({ "comment_id": comment_id, "text": "Updated note" }),
    )
    .await;
    app.ok(&rw, "like", json!({ "task_id": task_id })).await;
    app.ok(
        &rw,
        "like",
        json!({ "task_id": task_id, "comment_id": comment_id }),
    )
    .await;
    let sub = app
        .ok(
            &rw,
            "add_subtask",
            json!({ "parent_task_id": task_id, "name": "Outline", "assignee": "me" }),
        )
        .await;
    assert_eq!(sub["parentTask"]["id"], task_id.as_str());
    app.ok(
        &rw,
        "add_collaborator",
        json!({ "task_id": task_id, "teammate": other_name }),
    )
    .await;

    let full = app.ok(&rw, "get_task", json!({ "task_id": task_id })).await;
    assert_eq!(
        full["comments"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|c| c["text"] == "Updated note")
            .count(),
        1
    );
    assert_eq!(full["subtasks"][0]["name"], "Outline");
    assert_eq!(full["likes"].as_array().unwrap().len(), 1);
    assert!(
        full["collaborators"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["id"] == app.other.as_str())
    );
    let liked: i64 =
        sqlx::query_scalar("SELECT count(*) FROM task_feed_likes WHERE task_feed_id = $1")
            .bind(&comment_id)
            .fetch_one(&app.db)
            .await
            .unwrap();
    assert_eq!(liked, 1);

    // Update: rename, complete, clear due date, reassign.
    let updated = app
        .ok(
            &rw,
            "update_task",
            json!({ "task_id": task_id, "name": "Publish the MCP launch post", "completed": true, "due_date": "none", "priority": "none" }),
        )
        .await;
    assert_eq!(updated["name"], "Publish the MCP launch post");
    assert_eq!(updated["completed"], true);
    assert_eq!(updated["dueDate"], Value::Null);
    assert_eq!(updated["priority"], Value::Null);
    let d = app
        .gql(
            &app.demo,
            "query($id: ID!) { task(where: {id: $id}) { completed completedAt } }",
            json!({ "id": task_id }),
        )
        .await;
    assert_eq!(d["task"]["completed"], true);
    assert_ne!(d["task"]["completedAt"], "");
    app.ok(
        &rw,
        "update_task",
        json!({ "task_id": task_id, "completed": false }),
    )
    .await;

    // Move within My Tasks (to the last section).
    let target = my_sections.last().unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    app.ok(
        &rw,
        "move_task",
        json!({ "task_id": task_id, "section_id": target }),
    )
    .await;
    let d = app
        .gql(&app.demo, "query($id: ID!) { teammateTasks(where: {taskID: $id}) { edges { node { teammateTaskSectionId } } } }", json!({ "id": task_id }))
        .await;
    assert_eq!(
        d["teammateTasks"]["edges"][0]["node"]["teammateTaskSectionId"],
        target.as_str()
    );

    // Tags off, collaborator off, unlike, delete the comment.
    app.ok(
        &rw,
        "remove_tag",
        json!({ "task_id": task_id, "tag": "mcp-test" }),
    )
    .await;
    app.ok(
        &rw,
        "remove_collaborator",
        json!({ "task_id": task_id, "teammate": app.other }),
    )
    .await;
    app.ok(&rw, "like", json!({ "task_id": task_id, "unlike": true }))
        .await;
    app.ok(&rw, "delete_comment", json!({ "comment_id": comment_id }))
        .await;
    let full = app.ok(&rw, "get_task", json!({ "task_id": task_id })).await;
    assert_eq!(full["tags"], json!([]));
    assert_eq!(full["likes"], json!([]));
    assert!(
        !full["comments"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["id"] == comment_id.as_str())
    );

    // Reassign to a teammate, then trash and restore.
    let reassigned = app
        .ok(
            &rw,
            "update_task",
            json!({ "task_id": task_id, "assignee": app.other }),
        )
        .await;
    assert_eq!(reassigned["assignee"]["id"], app.other.as_str());
    app.ok(&rw, "delete_task", json!({ "task_id": task_id }))
        .await;
    let gone = app.ok(&rw, "get_task", json!({ "task_id": task_id })).await;
    assert_eq!(gone["deleted"], true);
    app.ok(&rw, "undelete_task", json!({ "task_id": task_id }))
        .await;
    let back = app.ok(&rw, "get_task", json!({ "task_id": task_id })).await;
    assert_eq!(back["deleted"], false);
    app.stop().await;
}

#[tokio::test]
async fn projects_sections_and_isolation() {
    let Some(app) = App::start(false).await else {
        return;
    };
    let rw = app.token(&app.demo, &["read", "write"]).await;

    let p = app
        .ok(&rw, "create_project", json!({ "workspace_id": app.ws, "name": "MCP project", "description": "Built by **Claude**", "due_date": "2030-02-01" }))
        .await;
    let project_id = p["project"]["id"].as_str().unwrap().to_owned();
    let d = app
        .gql(
            &app.demo,
            "query($id: ID!) { project(where: {id: $id}) { name workspaceId } }",
            json!({ "id": project_id }),
        )
        .await;
    assert_eq!(d["project"]["name"], "MCP project");

    let renamed = app
        .ok(
            &rw,
            "update_project",
            json!({ "project_id": project_id, "name": "MCP project 2" }),
        )
        .await;
    assert_eq!(renamed["project"]["name"], "MCP project 2");

    let s = app
        .ok(
            &rw,
            "create_section",
            json!({ "project_id": project_id, "name": "Doing" }),
        )
        .await;
    let section_id = s["section"]["id"].as_str().unwrap().to_owned();
    assert_eq!(s["section"]["name"], "Doing");
    app.ok(
        &rw,
        "rename_section",
        json!({ "section_id": section_id, "name": "In progress" }),
    )
    .await;

    // Tasks in the project: first section by default, then moved.
    let a = app
        .ok(
            &rw,
            "create_task",
            json!({ "project_id": project_id, "name": "A" }),
        )
        .await;
    let b = app
        .ok(&rw, "create_task", json!({ "project_id": project_id, "section_id": section_id, "name": "B", "assignee": app.other }))
        .await;
    assert_eq!(b["assignee"]["id"], app.other.as_str());
    let a_id = a["id"].as_str().unwrap().to_owned();
    let b_id = b["id"].as_str().unwrap().to_owned();
    app.ok(
        &rw,
        "move_task",
        json!({ "task_id": a_id, "section_id": section_id, "before_task_id": b_id }),
    )
    .await;
    let listed = app
        .ok(
            &rw,
            "list_project_tasks",
            json!({ "project_id": project_id }),
        )
        .await;
    let order: Vec<&str> = listed["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(order, ["A", "B"]);
    assert!(
        listed["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .all(|t| t["section"]["name"] == "In progress")
    );

    // Sections listing and deletion (tasks kept).
    let secs = app
        .ok(&rw, "list_sections", json!({ "project_id": project_id }))
        .await;
    assert_eq!(secs["sections"].as_array().unwrap().len(), 2);
    app.ok(&rw, "delete_section", json!({ "section_id": section_id }))
        .await;
    let listed = app
        .ok(
            &rw,
            "list_project_tasks",
            json!({ "project_id": project_id }),
        )
        .await;
    assert_eq!(listed["tasks"].as_array().unwrap().len(), 2);

    // My Tasks section create / delete.
    let mine = app
        .ok(
            &rw,
            "create_section",
            json!({ "workspace_id": app.ws, "name": "Someday" }),
        )
        .await;
    app.ok(
        &rw,
        "delete_section",
        json!({ "section_id": mine["section"]["id"] }),
    )
    .await;

    // Inbox and attachments (empty is fine).
    app.ok(
        &rw,
        "list_inbox",
        json!({ "workspace_id": app.ws, "limit": 5 }),
    )
    .await;
    // Notifications, reminders and history.
    let inbox = app
        .ok(
            &rw,
            "list_notifications",
            json!({ "workspace_id": app.ws, "limit": 50 }),
        )
        .await;
    assert!(inbox["notifications"].is_array(), "{inbox}");
    let reminder = app
        .ok(
            &rw,
            "set_reminder",
            json!({ "task_id": a_id, "at": "2099-01-02", "time": "09:30", "utc_offset": "+06:00", "note": "Check" }),
        )
        .await;
    assert_eq!(reminder["reminder"]["remindAt"], "2099-01-02T03:30:00Z");
    let rid = reminder["reminder"]["id"].as_str().unwrap().to_owned();
    let list = app
        .ok(&rw, "list_reminders", json!({ "task_id": a_id }))
        .await;
    assert_eq!(list["reminders"][0]["id"], json!(rid));
    app.ok(&rw, "cancel_reminder", json!({ "reminder_id": rid }))
        .await;
    let (err, _, _) = app
        .call(
            &rw,
            "set_reminder",
            json!({ "task_id": a_id, "at": "soon" }),
        )
        .await;
    assert!(err);
    app.ok(
        &rw,
        "mark_notifications_read",
        json!({ "workspace_id": app.ws }),
    )
    .await;
    let unread = app
        .ok(
            &rw,
            "list_notifications",
            json!({ "workspace_id": app.ws, "unread_only": true }),
        )
        .await;
    assert_eq!(unread["unread"], 0);
    app.ok(
        &rw,
        "archive_notifications",
        json!({ "workspace_id": app.ws }),
    )
    .await;
    let left = app
        .ok(&rw, "list_notifications", json!({ "workspace_id": app.ws }))
        .await;
    assert_eq!(left["notifications"], json!([]));
    let history = app
        .ok(&rw, "task_history", json!({ "task_id": a_id }))
        .await;
    assert!(history["history"].is_array(), "{history}");

    let files = app
        .ok(&rw, "list_attachments", json!({ "task_id": a_id }))
        .await;
    assert_eq!(files["attachments"], json!([]));

    // Another teammate's token can't read a project/task outside their workspaces.
    let outsider: String = sqlx::query_scalar(
        "SELECT t.id FROM teammates t WHERE NOT EXISTS (SELECT 1 FROM workspace_teammates wt WHERE wt.teammate_id = t.id AND wt.workspace_id = $1) LIMIT 1",
    )
    .bind(&app.ws)
    .fetch_optional(&app.db)
    .await
    .unwrap()
    .unwrap_or_default();
    if !outsider.is_empty() {
        let theirs = app.token(&outsider, &["read", "write"]).await;
        let (err, text, _) = app
            .call(&theirs, "get_task", json!({ "task_id": a_id }))
            .await;
        assert!(err && text.contains("not found"), "{text}");
        let (err, _, _) = app
            .call(
                &theirs,
                "add_comment",
                json!({ "task_id": a_id, "text": "hi" }),
            )
            .await;
        assert!(err);
        let (err, _, _) = app
            .call(
                &theirs,
                "list_project_tasks",
                json!({ "project_id": project_id }),
            )
            .await;
        assert!(err);
    }
    app.stop().await;
}

#[tokio::test]
async fn upload_attachment_from_url() {
    // Loopback is refused by default (SSRF protection).
    let Some(app) = App::start(false).await else {
        return;
    };
    let rw = app.token(&app.demo, &["read", "write"]).await;
    let project: String =
        sqlx::query_scalar("SELECT id FROM projects WHERE workspace_id = $1 ORDER BY id LIMIT 1")
            .bind(&app.ws)
            .fetch_one(&app.db)
            .await
            .unwrap();
    let task = app
        .ok(
            &rw,
            "create_task",
            json!({ "project_id": project, "name": "with file" }),
        )
        .await;
    let task_id = task["id"].as_str().unwrap().to_owned();
    let (err, text, _) = app
        .call(&rw, "upload_attachment", json!({ "task_id": task_id, "url": format!("{}/.well-known/oauth-protected-resource", app.base) }))
        .await;
    assert!(err && text.contains("not allowed"), "{text}");
    let (err, text, _) = app
        .call(
            &rw,
            "upload_attachment",
            json!({ "task_id": task_id, "url": "file:///etc/passwd" }),
        )
        .await;
    assert!(err && text.contains("http"), "{text}");
    app.stop().await;

    // With private addresses allowed (tests only), a served PNG is attached.
    let Some(app) = App::start(true).await else {
        return;
    };
    let rw = app.token(&app.demo, &["read", "write"]).await;
    // A valid 1x1 PNG (uploads are decoded and re-encoded).
    let png: &'static [u8] = b"\x89\x50\x4e\x47\x0d\x0a\x1a\x0a\x00\x00\x00\x0d\x49\x48\x44\x52\x00\x00\x00\x01\x00\x00\x00\x01\x08\x02\x00\x00\x00\x90\x77\x53\xde\x00\x00\x00\x0c\x49\x44\x41\x54\x78\x9c\x63\xf8\xcf\xc0\x00\x00\x03\x01\x01\x00\xc9\xfe\x92\xef\x00\x00\x00\x00\x49\x45\x4e\x44\xae\x42\x60\x82";
    let files = axum::Router::new().route(
        "/pixel.png",
        axum::routing::get(move || async move { ([("content-type", "image/png")], png) }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, files).await;
    });
    let project: String =
        sqlx::query_scalar("SELECT id FROM projects WHERE workspace_id = $1 ORDER BY id LIMIT 1")
            .bind(&app.ws)
            .fetch_one(&app.db)
            .await
            .unwrap();
    let mine_only = app
        .ok(
            &rw,
            "create_task",
            json!({ "workspace_id": app.ws, "name": "no project" }),
        )
        .await;
    // Tasks only in My Tasks take attachments too (no project).
    let mine_up = app
        .ok(
            &rw,
            "upload_attachment",
            json!({ "task_id": mine_only["id"], "url": format!("http://{addr}/pixel.png") }),
        )
        .await;
    assert_eq!(mine_up["attachment"]["name"], "pixel.png");
    let task = app
        .ok(
            &rw,
            "create_task",
            json!({ "project_id": project, "name": "with file" }),
        )
        .await;
    let task_id = task["id"].as_str().unwrap().to_owned();
    let up = app
        .ok(
            &rw,
            "upload_attachment",
            json!({ "task_id": task_id, "url": format!("http://{addr}/pixel.png") }),
        )
        .await;
    assert_eq!(up["attachment"]["name"], "pixel.png");
    let files = app
        .ok(&rw, "list_attachments", json!({ "task_id": task_id }))
        .await;
    assert_eq!(files["attachments"][0]["type"], "IMAGE");
    assert!(
        files["attachments"][0]["url"]
            .as_str()
            .unwrap()
            .contains("/uploads/")
    );
    server.abort();
    app.stop().await;
}

#[tokio::test]
async fn docs_forms_and_webhook_tools() {
    let Some(app) = App::start(false).await else {
        return;
    };
    let rw = app.token(&app.demo, &["read", "write"]).await;
    let ws_args = json!({ "workspace_id": app.ws });
    let projects = app.ok(&rw, "list_projects", ws_args.clone()).await;
    let project = projects["projects"][0]["id"].as_str().unwrap().to_owned();

    // Docs: create from Markdown, read back, append, list.
    let doc = app
        .ok(
            &rw,
            "create_doc",
            json!({ "title": "Brief", "project_id": project, "markdown": "# Goals\n\nShip **fast**." }),
        )
        .await;
    let id = doc["id"].as_str().unwrap().to_owned();
    assert_eq!(
        doc["link"],
        json!(format!("/projects/{project}/docs?doc={id}"))
    );
    let read = app.ok(&rw, "read_doc", json!({ "doc_id": id })).await;
    assert!(
        read["markdown"].as_str().unwrap().contains("Ship **fast**"),
        "{read}"
    );
    let updated = app
        .ok(
            &rw,
            "update_doc",
            json!({ "doc_id": id, "append_markdown": "- Next step" }),
        )
        .await;
    assert_eq!(updated["version"], json!(2));
    let read = app.ok(&rw, "read_doc", json!({ "doc_id": id })).await;
    let md = read["markdown"].as_str().unwrap();
    assert!(
        md.contains("Ship **fast**") && md.contains("Next step"),
        "{md}"
    );
    let list = app
        .ok(&rw, "list_docs", json!({ "project_id": project }))
        .await;
    assert_eq!(list["docs"][0]["title"], json!("Brief"));
    let ws_docs = app.ok(&rw, "list_docs", ws_args.clone()).await;
    assert!(ws_docs["docs"].as_array().unwrap().is_empty());

    // Forms (none yet) and the webhook delivery log (the owner may read it).
    let forms = app
        .ok(&rw, "list_forms", json!({ "project_id": project }))
        .await;
    assert!(forms["forms"].as_array().unwrap().is_empty());
    let log = app
        .ok(&rw, "list_webhook_deliveries", ws_args.clone())
        .await;
    assert!(log["deliveries"].as_array().unwrap().is_empty());

    // Read-only tokens read docs but can't change them.
    let ro = app.token(&app.demo, &["read"]).await;
    app.ok(&ro, "read_doc", json!({ "doc_id": id })).await;
    let (err, _, _) = app
        .call(&ro, "update_doc", json!({ "doc_id": id, "title": "x" }))
        .await;
    assert!(err);
    app.stop().await;
}
