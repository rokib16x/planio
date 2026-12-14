//! Resources: `planio://projects/{id}` (a project and its open tasks) and
//! `planio://tasks/{id}` (the `get_task` view), as JSON.

use std::collections::HashMap;

use rmcp::{
    ErrorData, RoleServer,
    model::{
        ListResourceTemplatesResult, ListResourcesResult, ReadResourceResponse, ReadResourceResult,
        Resource, ResourceContents, ResourceTemplate,
    },
    service::RequestContext,
};
use serde_json::{Value, json};

use crate::{
    PlanioMcp, Principal, base_url_of, principal_of,
    tools::{nodes, read::task_summary, s},
};

const PROJECT_PREFIX: &str = "planio://projects/";
const TASK_PREFIX: &str = "planio://tasks/";

fn caller(ctx: &RequestContext<RoleServer>) -> Result<Principal, ErrorData> {
    principal_of(ctx).ok_or_else(|| ErrorData::invalid_request("not authenticated", None))
}

pub(crate) async fn list(
    mcp: &PlanioMcp,
    ctx: &RequestContext<RoleServer>,
) -> Result<ListResourcesResult, ErrorData> {
    let c = caller(ctx)?;
    let workspaces = mcp
        .workspaces(&c)
        .await
        .map_err(|e| ErrorData::internal_error(e, None))?;
    let ids: Vec<String> = workspaces.iter().map(|w| s(w, "id")).collect();
    let d = mcp
        .gql(
            &c,
            "query($ws: [ID!]) { projects(where: {workspaceIDIn: $ws}) { edges { node { id name workspaceId } } } }",
            json!({ "ws": ids }),
        )
        .await
        .map_err(|e| ErrorData::internal_error(e, None))?;
    let resources = nodes(&d["projects"])
        .iter()
        .map(|p| {
            Resource::new(format!("{PROJECT_PREFIX}{}", s(p, "id")), s(p, "name"))
                .with_title(format!("Project: {}", s(p, "name")))
                .with_description("The project and its open tasks by section")
                .with_mime_type("application/json")
        })
        .collect();
    Ok(ListResourcesResult::with_all_items(resources))
}

pub(crate) fn templates() -> ListResourceTemplatesResult {
    ListResourceTemplatesResult::with_all_items(vec![
        ResourceTemplate::new(format!("{TASK_PREFIX}{{task_id}}"), "task")
            .with_title("Planio task")
            .with_description("A task with its description, subtasks, comments and attachments"),
        ResourceTemplate::new(format!("{PROJECT_PREFIX}{{project_id}}"), "project")
            .with_title("Planio project")
            .with_description("A project and its open tasks by section"),
    ])
}

pub(crate) async fn read(
    mcp: &PlanioMcp,
    ctx: &RequestContext<RoleServer>,
    uri: &str,
) -> Result<ReadResourceResponse, ErrorData> {
    let c = caller(ctx)?;
    let not_found = |e: String| ErrorData::resource_not_found(e, None);
    let value = if let Some(id) = uri.strip_prefix(TASK_PREFIX) {
        mcp.task_details(&c, id, &base_url_of(ctx))
            .await
            .map_err(not_found)?
    } else if let Some(id) = uri.strip_prefix(PROJECT_PREFIX) {
        project(mcp, &c, id).await.map_err(not_found)?
    } else {
        return Err(not_found(format!("unknown resource {uri}")));
    };
    let text = serde_json::to_string_pretty(&value).unwrap_or_default();
    Ok(
        ReadResourceResult::new(vec![ResourceContents::TextResourceContents {
            uri: uri.to_owned(),
            mime_type: Some("application/json".into()),
            text,
            meta: None,
        }])
        .into(),
    )
}

async fn project(mcp: &PlanioMcp, c: &Principal, id: &str) -> Result<Value, String> {
    let (ws, project) = mcp.project(c, id).await?;
    let d = mcp
        .gql(
            c,
            &format!(
                "query($p: ID!) {{ projectTaskSections(where: {{projectID: $p}}) {{ edges {{ node {{ id name position }} }} }}
                   projectTasks(where: {{projectID: $p, hasTaskWith: [{{completed: false}}]}}) {{ edges {{ node {{ position projectTaskSectionId task {{ {} }} }} }} }} }}",
                crate::tools::read::TASK_FIELDS
            ),
            json!({ "p": id }),
        )
        .await?;
    let names: HashMap<String, String> = mcp
        .people(c, &ws)
        .await?
        .into_iter()
        .map(|p| (p.id, p.name))
        .collect();
    let mut sections = nodes(&d["projectTaskSections"]);
    let pos = |v: &Value| v["position"].as_f64().unwrap_or(0.0);
    sections.sort_by(|a, b| {
        pos(a)
            .partial_cmp(&pos(b))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let mut rows = nodes(&d["projectTasks"]);
    rows.sort_by(|a, b| {
        pos(a)
            .partial_cmp(&pos(b))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let sections: Vec<Value> = sections
        .iter()
        .map(|sec| {
            let tasks: Vec<Value> = rows
                .iter()
                .filter(|r| r["projectTaskSectionId"] == sec["id"])
                .map(|r| task_summary(&r["task"], &names))
                .collect();
            json!({ "id": sec["id"], "name": sec["name"], "openTasks": tasks })
        })
        .collect();
    Ok(json!({
        "id": project["id"], "name": project["name"], "workspaceId": ws,
        "dueDate": project["dueDate"], "descriptionTitle": project["descriptionTitle"],
        "description": mcp.md(&project["description"], &names),
        "sections": sections,
    }))
}
