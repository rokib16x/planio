//! Custom fields, saved views and bulk updates.
//!
//! Values are given in plain JSON and converted with the field's type: text
//! and URLs as strings, numbers as numbers, dates as `YYYY-MM-DD`,
//! checkboxes as booleans, people as `me` / id / email / name, select
//! options by name or id (a list for multi-select); `null` clears.

use std::collections::HashMap;

use rmcp::{
    handler::server::{common::Extension, wrapper::Parameters},
    schemars::{self, JsonSchema},
    tool, tool_router,
};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{
    ToolResult, done, due_to_utc,
    read::{TASK_FIELDS, task_summary},
    request_id, s,
};
use crate::{PlanioMcp, Principal};

/// Most tasks one `bulk_update_tasks` call may change.
pub const MAX_BULK_TASKS: usize = 100;

const FIELD_SELECTION: &str =
    "id name type unit decimals numberFormat archived projectId options { id name color archived }";

#[derive(Debug, Deserialize, JsonSchema, Default)]
pub struct ListFieldsParams {
    /// A project: its fields in order. Without it: the workspace's field library.
    pub project_id: Option<String>,
    /// Workspace (optional when you belong to one workspace).
    pub workspace_id: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct TaskFieldsParams {
    /// Task id.
    pub task_id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct FieldValueParam {
    /// Field id or name (as listed by `list_fields` / `get_task_fields`).
    pub field: String,
    /// The value (see the tool description); `null` clears it.
    pub value: Option<Value>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SetFieldValuesParams {
    /// Task id.
    pub task_id: String,
    /// Values to set or clear.
    pub values: Vec<FieldValueParam>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct BulkUpdateParams {
    /// The tasks to change (at most 100), in the order to keep when moving.
    pub task_ids: Vec<String>,
    /// `assign`, `unassign`, `set_due_date`, `clear_due_date`, `set_field`,
    /// `add_tags`, `remove_tags`, `move`, `complete`, `reopen`,
    /// `set_priority`, `duplicate` or `delete`.
    pub action: String,
    /// `assign`: `me`, a teammate id, email or name.
    pub assignee: Option<String>,
    /// `set_due_date`: YYYY-MM-DD.
    pub due_date: Option<String>,
    /// UTC offset of the due date, e.g. `+06:00`.
    pub utc_offset: Option<String>,
    /// `set_field`: field id or name.
    pub field: Option<String>,
    /// `set_field`: the value (`null` clears).
    pub value: Option<Value>,
    /// `add_tags` / `remove_tags`: tag names (`add_tags` creates missing ones).
    pub tags: Option<Vec<String>>,
    /// `move`: a project section (tasks join that project) or one of your
    /// My Tasks sections.
    pub section_id: Option<String>,
    /// `move`: also take the tasks out of this project ("move to project").
    pub from_project_id: Option<String>,
    /// `set_priority`: `low`, `medium`, `high` or `none`.
    pub priority: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema, Default)]
pub struct ListViewsParams {
    /// A project's views (shared ones and yours). Without it: your My Tasks views.
    pub project_id: Option<String>,
    /// Workspace (optional when you belong to one workspace).
    pub workspace_id: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ApplyViewParams {
    /// Saved view id (from `list_saved_views`).
    pub view_id: String,
    /// Maximum tasks (default 50, max 200).
    pub limit: Option<u32>,
}

/// Convert a JSON value into a `CustomFieldValueInput` for `field`.
async fn value_input(
    mcp: &PlanioMcp,
    c: &Principal,
    ws: &str,
    field: &Value,
    value: Option<&Value>,
) -> Result<Value, String> {
    let name = s(field, "name");
    let Some(v) = value.filter(|v| !v.is_null()) else {
        return Ok(json!({}));
    };
    if v.as_str().is_some_and(|x| x.trim().is_empty()) {
        return Ok(json!({}));
    }
    let as_text = || match v {
        Value::String(x) => Some(x.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    };
    let options = field["options"].as_array().cloned().unwrap_or_default();
    let option = |x: &str| -> Result<String, String> {
        let x = x.trim();
        options
            .iter()
            .find(|o| o["id"] == x || s(o, "name").eq_ignore_ascii_case(x))
            .map(|o| s(o, "id"))
            .ok_or_else(|| {
                format!(
                    "`{x}` is not an option of {name} (options: {})",
                    options
                        .iter()
                        .map(|o| s(o, "name"))
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            })
    };
    Ok(match s(field, "type").as_str() {
        "TEXT" | "URL" => json!({ "text": as_text().ok_or(format!("{name} takes text"))? }),
        "NUMBER" | "CURRENCY" | "PERCENT" => {
            let n = match v {
                Value::Number(n) => n.as_f64(),
                Value::String(x) => x.trim().trim_end_matches('%').replace(',', "").parse().ok(),
                _ => None,
            };
            json!({ "number": n.ok_or(format!("{name} takes a number"))? })
        }
        "DATE" => json!({ "date": as_text().ok_or(format!("{name} takes a date YYYY-MM-DD"))? }),
        "CHECKBOX" => {
            let b = match v {
                Value::Bool(b) => *b,
                Value::String(x) => matches!(
                    x.to_ascii_lowercase().as_str(),
                    "true" | "yes" | "1" | "checked"
                ),
                _ => return Err(format!("{name} takes true or false")),
            };
            json!({ "checked": b })
        }
        "PERSON" => {
            let who = as_text().ok_or(format!("{name} takes a teammate"))?;
            json!({ "teammateId": mcp.person(c, ws, &who).await?.id })
        }
        "SINGLE_SELECT" => {
            let x = as_text().ok_or(format!("{name} takes one option"))?;
            json!({ "optionIds": [option(&x)?] })
        }
        "MULTI_SELECT" => {
            let names: Vec<String> = match v {
                Value::Array(a) => a
                    .iter()
                    .filter_map(|x| x.as_str().map(str::to_owned))
                    .collect(),
                Value::String(x) => x
                    .split(',')
                    .map(|p| p.trim().to_owned())
                    .filter(|p| !p.is_empty())
                    .collect(),
                _ => return Err(format!("{name} takes a list of options")),
            };
            let mut ids = Vec::new();
            for n in names {
                ids.push(option(&n)?);
            }
            json!({ "optionIds": ids })
        }
        other => return Err(format!("unsupported field type {other}")),
    })
}

/// A value as readable JSON (option names, person names).
fn value_out(field: &Value, v: &Value, names: &HashMap<String, String>) -> Value {
    let opt_name = |id: &Value| {
        field["options"]
            .as_array()
            .and_then(|o| o.iter().find(|o| o["id"] == *id))
            .map(|o| o["name"].clone())
            .unwrap_or(Value::Null)
    };
    match s(field, "type").as_str() {
        "TEXT" | "URL" => v["text"].clone(),
        "NUMBER" | "CURRENCY" | "PERCENT" => v["number"].clone(),
        "DATE" => v["date"].clone(),
        "CHECKBOX" => v["checked"].clone(),
        "PERSON" => {
            let id = s(v, "teammateId");
            json!({ "id": id, "name": names.get(&id) })
        }
        "SINGLE_SELECT" => v["optionIds"].get(0).map(opt_name).unwrap_or(Value::Null),
        _ => json!(
            v["optionIds"]
                .as_array()
                .map(|a| a.iter().map(opt_name).collect::<Vec<_>>())
        ),
    }
}

fn field_json(f: &Value) -> Value {
    let mut out = json!({
        "id": f["id"], "name": f["name"], "type": f["type"], "archived": f["archived"],
        "projectId": f["projectId"],
    });
    if matches!(s(f, "type").as_str(), "NUMBER" | "CURRENCY" | "PERCENT") {
        out["unit"] = f["unit"].clone();
        out["decimals"] = f["decimals"].clone();
    }
    if let Some(o) = f["options"].as_array().filter(|o| !o.is_empty()) {
        out["options"] = json!(
            o.iter()
                .filter(|o| o["archived"] != true)
                .map(|o| json!({ "id": o["id"], "name": o["name"] }))
                .collect::<Vec<_>>()
        );
    }
    out
}

impl PlanioMcp {
    /// The fields a task may use: its own fields plus the workspace's.
    async fn fields_for_task(
        &self,
        c: &Principal,
        task_id: &str,
        ws: &str,
    ) -> Result<(Vec<Value>, Vec<Value>), String> {
        let d = self
            .gql(
                c,
                &format!("query($t: ID!, $w: ID!) {{ taskCustomFields(taskId: $t) {{ fields {{ {FIELD_SELECTION} }} values {{ fieldId text number date checked teammateId optionIds }} }} workspaceCustomFields(workspaceId: $w) {{ {FIELD_SELECTION} }} }}"),
                json!({ "t": task_id, "w": ws }),
            )
            .await?;
        let mut fields = d["taskCustomFields"]["fields"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        for f in d["workspaceCustomFields"]
            .as_array()
            .cloned()
            .unwrap_or_default()
        {
            if !fields.iter().any(|x| x["id"] == f["id"]) {
                fields.push(f);
            }
        }
        Ok((
            fields,
            d["taskCustomFields"]["values"]
                .as_array()
                .cloned()
                .unwrap_or_default(),
        ))
    }

    fn pick_field<'a>(fields: &'a [Value], key: &str) -> Result<&'a Value, String> {
        let key = key.trim();
        let found: Vec<&Value> = fields
            .iter()
            .filter(|f| f["id"] == key || s(f, "name").eq_ignore_ascii_case(key))
            .collect();
        match found.as_slice() {
            [one] => Ok(one),
            [] => Err(format!(
                "no field `{key}` here (use list_fields or get_task_fields)"
            )),
            many => Err(format!(
                "`{key}` matches several fields; use an id: {}",
                many.iter()
                    .map(|f| s(f, "id"))
                    .collect::<Vec<_>>()
                    .join(", ")
            )),
        }
    }
}

#[tool_router(router = field_tools, vis = "pub(crate)")]
impl PlanioMcp {
    /// List custom fields: a project's fields (with their options), or the
    /// workspace's field library when no project is given.
    #[tool(annotations(title = "List custom fields", read_only_hint = true))]
    async fn list_fields(
        &self,
        Extension(c): Extension<Principal>,
        Parameters(p): Parameters<ListFieldsParams>,
    ) -> ToolResult {
        done(
            async {
                if let Some(project) = p.project_id.as_deref() {
                    self.project(&c, project).await?;
                    let d = self
                        .gql(
                            &c,
                            &format!("query($p: ID!) {{ projectCustomFields(projectId: $p) {{ field {{ {FIELD_SELECTION} }} }} }}"),
                            json!({ "p": project }),
                        )
                        .await?;
                    let fields: Vec<Value> = d["projectCustomFields"]
                        .as_array()
                        .map(|a| a.iter().map(|x| field_json(&x["field"])).collect())
                        .unwrap_or_default();
                    return Ok(json!({ "projectId": project, "fields": fields }));
                }
                let ws = self.workspace(&c, p.workspace_id.as_deref()).await?;
                let d = self
                    .gql(
                        &c,
                        &format!("query($w: ID!) {{ libraryCustomFields(workspaceId: $w) {{ {FIELD_SELECTION} }} }}"),
                        json!({ "w": ws }),
                    )
                    .await?;
                let fields: Vec<Value> = d["libraryCustomFields"]
                    .as_array()
                    .map(|a| a.iter().map(field_json).collect())
                    .unwrap_or_default();
                Ok(json!({ "workspaceId": ws, "fields": fields }))
            }
            .await,
        )
    }

    /// The custom fields of a task and their values (option and people names).
    #[tool(annotations(title = "Get task fields", read_only_hint = true))]
    async fn get_task_fields(
        &self,
        Extension(c): Extension<Principal>,
        Parameters(p): Parameters<TaskFieldsParams>,
    ) -> ToolResult {
        done(
            async {
                let ws = self.task_workspace(&c, &p.task_id).await?;
                let (fields, values) = self.fields_for_task(&c, &p.task_id, &ws).await?;
                let names: HashMap<String, String> = self
                    .people(&c, &ws)
                    .await?
                    .into_iter()
                    .map(|x| (x.id, x.name))
                    .collect();
                let shown: Vec<Value> = fields
                    .iter()
                    .filter(|f| {
                        f["projectId"].is_string() || values.iter().any(|v| v["fieldId"] == f["id"])
                    })
                    .map(|f| {
                        let v = values.iter().find(|v| v["fieldId"] == f["id"]);
                        let mut out = field_json(f);
                        out["value"] = v.map(|v| value_out(f, v, &names)).unwrap_or(Value::Null);
                        out
                    })
                    .collect();
                Ok(json!({ "taskId": p.task_id, "fields": shown }))
            }
            .await,
        )
    }

    /// Set or clear custom field values of a task. Values: text/URL strings,
    /// numbers, dates YYYY-MM-DD, booleans for checkboxes, `me`/email/name
    /// for people, option names (a list for multi-select); `null` clears.
    #[tool(annotations(
        title = "Set field values",
        read_only_hint = false,
        destructive_hint = false
    ))]
    async fn set_field_values(
        &self,
        Extension(c): Extension<Principal>,
        Parameters(p): Parameters<SetFieldValuesParams>,
    ) -> ToolResult {
        done(
            async {
                if p.values.is_empty() || p.values.len() > 50 {
                    return Err("give 1 to 50 values".into());
                }
                let ws = self.task_workspace(&c, &p.task_id).await?;
                let (fields, _) = self.fields_for_task(&c, &p.task_id, &ws).await?;
                let mut out = Vec::new();
                for fv in &p.values {
                    let field = Self::pick_field(&fields, &fv.field)?.clone();
                    let value = value_input(self, &c, &ws, &field, fv.value.as_ref()).await?;
                    self.gql(
                        &c,
                        "mutation($input: SetTaskFieldValueInput!) { setTaskFieldValue(input: $input) { fieldId } }",
                        json!({ "input": { "taskId": p.task_id, "fieldId": field["id"], "workspaceId": ws, "value": value, "requestId": request_id() } }),
                    )
                    .await?;
                    out.push(json!({ "field": field["name"], "cleared": value == json!({}) }));
                }
                Ok(json!({ "taskId": p.task_id, "updated": out }))
            }
            .await,
        )
    }

    /// Change up to 100 tasks at once in one transaction (all or nothing):
    /// assign/unassign, set/clear the due date, set a custom field, add or
    /// remove tags, move to a section or project, complete/reopen, set the
    /// priority, duplicate or delete.
    #[tool(annotations(
        title = "Bulk update tasks",
        read_only_hint = false,
        destructive_hint = true
    ))]
    async fn bulk_update_tasks(
        &self,
        Extension(c): Extension<Principal>,
        Parameters(p): Parameters<BulkUpdateParams>,
    ) -> ToolResult {
        done(
            async {
                if p.task_ids.is_empty() {
                    return Err("task_ids is empty".into());
                }
                if p.task_ids.len() > MAX_BULK_TASKS {
                    return Err(format!("at most {MAX_BULK_TASKS} tasks per call"));
                }
                let ws = self.task_workspace(&c, &p.task_ids[0]).await?;
                let need = |v: &Option<String>, name: &str| {
                    v.clone().filter(|x| !x.trim().is_empty()).ok_or(format!("`{}` needs `{name}`", p.action))
                };
                let action = match p.action.trim().to_ascii_lowercase().as_str() {
                    "assign" => {
                        let who = self.person(&c, &ws, &need(&p.assignee, "assignee")?).await?;
                        json!({ "type": "ASSIGN", "assigneeId": who.id })
                    }
                    "unassign" => json!({ "type": "ASSIGN" }),
                    "set_due_date" => {
                        let (due, _) = due_to_utc(&need(&p.due_date, "due_date")?, None, p.utc_offset.as_deref())?;
                        json!({ "type": "SET_DUE_DATE", "dueDate": due })
                    }
                    "clear_due_date" => json!({ "type": "SET_DUE_DATE" }),
                    "set_field" => {
                        let (fields, _) = self.fields_for_task(&c, &p.task_ids[0], &ws).await?;
                        let field = Self::pick_field(&fields, &need(&p.field, "field")?)?.clone();
                        let value = value_input(self, &c, &ws, &field, p.value.as_ref()).await?;
                        json!({ "type": "SET_FIELD_VALUE", "fieldId": field["id"], "value": value })
                    }
                    a @ ("add_tags" | "remove_tags") => {
                        let names = p.tags.clone().filter(|t| !t.is_empty()).ok_or(format!("`{a}` needs `tags`"))?;
                        let mut ids = Vec::new();
                        for n in names {
                            ids.push(s(&self.tag(&c, &ws, &n, a == "add_tags").await?, "id"));
                        }
                        json!({ "type": if a == "add_tags" { "ADD_TAGS" } else { "REMOVE_TAGS" }, "tagIds": ids })
                    }
                    "move" => json!({ "type": "MOVE", "sectionId": need(&p.section_id, "section_id")?, "fromProjectId": p.from_project_id }),
                    "complete" => json!({ "type": "SET_COMPLETED", "completed": true }),
                    "reopen" => json!({ "type": "SET_COMPLETED", "completed": false }),
                    "set_priority" => {
                        let pr = self.priority(&c, &need(&p.priority, "priority")?).await?;
                        json!({ "type": "SET_PRIORITY", "priorityId": pr })
                    }
                    "duplicate" => json!({ "type": "DUPLICATE" }),
                    "delete" => json!({ "type": "DELETE" }),
                    other => return Err(format!("unknown action `{other}`")),
                };
                let d = self
                    .gql(
                        &c,
                        "mutation($input: BulkUpdateTasksInput!) { bulkUpdateTasks(input: $input) { taskIds createdTaskIds deletedTaskIds } }",
                        json!({ "input": { "workspaceId": ws, "taskIds": p.task_ids, "action": action, "requestId": request_id() } }),
                    )
                    .await?;
                let r = &d["bulkUpdateTasks"];
                Ok(json!({
                    "action": p.action,
                    "changed": r["taskIds"].as_array().map(Vec::len).unwrap_or(0),
                    "createdTaskIds": r["createdTaskIds"],
                    "deletedTaskIds": r["deletedTaskIds"],
                }))
            }
            .await,
        )
    }

    /// List saved views: a project's (shared ones and yours) or your My Tasks views.
    #[tool(annotations(title = "List saved views", read_only_hint = true))]
    async fn list_saved_views(
        &self,
        Extension(c): Extension<Principal>,
        Parameters(p): Parameters<ListViewsParams>,
    ) -> ToolResult {
        done(
            async {
                let ws = match p.project_id.as_deref() {
                    Some(project) => self.project(&c, project).await?.0,
                    None => self.workspace(&c, p.workspace_id.as_deref()).await?,
                };
                let d = self
                    .gql(
                        &c,
                        "query($w: ID!, $p: ID) { savedViews(workspaceId: $w, projectId: $p) { id name viewKind shared isDefault config } }",
                        json!({ "w": ws, "p": p.project_id }),
                    )
                    .await?;
                Ok(json!({ "workspaceId": ws, "projectId": p.project_id, "views": d["savedViews"] }))
            }
            .await,
        )
    }

    /// Run a saved view: the tasks it shows (its completed filter, custom
    /// field filters and sort), as compact tasks.
    #[tool(annotations(title = "Apply saved view", read_only_hint = true))]
    async fn apply_saved_view(
        &self,
        Extension(c): Extension<Principal>,
        Parameters(p): Parameters<ApplyViewParams>,
    ) -> ToolResult {
        done(
            async {
                let d = self
                    .gql(
                        &c,
                        "query($id: ID!) { savedView(id: $id) { id name viewKind workspaceId projectId config } }",
                        json!({ "id": p.view_id }),
                    )
                    .await?;
                let view = d["savedView"].clone();
                if view.is_null() {
                    return Err(format!("saved view {} not found", p.view_id));
                }
                let ws = s(&view, "workspaceId");
                let cfg = &view["config"];
                let completed = match s(cfg, "completed").as_str() {
                    "ALL" => Value::Null,
                    "" | "INCOMPLETE" => json!(false),
                    _ => json!(true),
                };
                let mut filter = json!({
                    "completed": completed,
                    "fieldFilters": cfg["filters"].as_array().cloned().unwrap_or_default(),
                    "sort": match s(cfg, "sort").as_str() { "ALPHABETICAL" => "NAME", "CREATION_TIME" => "CREATED_AT", _ => "DUE_DATE" },
                });
                match view["projectId"].as_str() {
                    Some(pid) => filter["projectIds"] = json!([pid]),
                    None => filter["assigneeIds"] = json!([c.teammate_id]),
                }
                let limit = p.limit.unwrap_or(50).clamp(1, 200);
                let d = self
                    .gql(
                        &c,
                        &format!("query($w: ID!, $f: TaskSearchInput, $n: Int) {{ searchTasks(workspaceId: $w, filter: $f, limit: $n) {{ {TASK_FIELDS} }} }}"),
                        json!({ "w": ws, "f": filter, "n": limit }),
                    )
                    .await?;
                let names: HashMap<String, String> =
                    self.people(&c, &ws).await?.into_iter().map(|x| (x.id, x.name)).collect();
                let tasks: Vec<Value> = d["searchTasks"]
                    .as_array()
                    .map(|a| a.iter().map(|t| task_summary(t, &names)).collect())
                    .unwrap_or_default();
                Ok(json!({ "view": { "id": view["id"], "name": view["name"], "viewKind": view["viewKind"] }, "tasks": tasks }))
            }
            .await,
        )
    }
}
