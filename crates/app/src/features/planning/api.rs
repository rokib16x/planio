//! Planning data shapes and API calls, plus browser helpers (download, print,
//! reading a picked file).

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::graphql as q;
use crate::api::{ApiError, gql};

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TimelineSection {
    pub id: String,
    pub name: String,
    pub position: f64,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TimelineTask {
    pub id: String,
    pub project_task_id: String,
    pub project_task_section_id: String,
    pub name: String,
    pub start_date: Option<String>,
    pub due_date: Option<String>,
    pub completed: bool,
    pub assignee_id: Option<String>,
    /// `TASK`, `MILESTONE` or `APPROVAL`.
    pub task_kind: String,
    pub position: f64,
}

impl TimelineTask {
    /// Local start date (a task with only a due date starts that day).
    pub fn start(&self) -> Option<NaiveDate> {
        self.start_date
            .as_deref()
            .and_then(local_date)
            .or_else(|| self.due())
    }

    pub fn due(&self) -> Option<NaiveDate> {
        self.due_date.as_deref().and_then(local_date)
    }

    pub fn is_milestone(&self) -> bool {
        self.task_kind == "MILESTONE"
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Dependency {
    pub id: String,
    pub task_id: String,
    pub depends_on_task_id: String,
    pub created_by: String,
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct StatusUpdate {
    pub id: String,
    pub project_id: String,
    pub author_id: String,
    /// `ON_TRACK`, `AT_RISK`, `OFF_TRACK`, `ON_HOLD`, `COMPLETE`.
    pub status: String,
    pub title: String,
    pub note: String,
    pub created_at: String,
}

/// Label and CSS modifier of a status (`pl-status--on-track`, …).
pub fn status_label(status: &str) -> (&'static str, &'static str) {
    match status {
        "AT_RISK" => ("At risk", "at-risk"),
        "OFF_TRACK" => ("Off track", "off-track"),
        "ON_HOLD" => ("On hold", "on-hold"),
        "COMPLETE" => ("Complete", "complete"),
        _ => ("On track", "on-track"),
    }
}

/// Every status, in menu order.
pub const STATUSES: [&str; 5] = ["ON_TRACK", "AT_RISK", "OFF_TRACK", "ON_HOLD", "COMPLETE"];

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TimelineData {
    pub project_id: String,
    pub sections: Vec<TimelineSection>,
    pub tasks: Vec<TimelineTask>,
    pub dependencies: Vec<Dependency>,
    pub status_update: Option<StatusUpdate>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Bucket {
    pub key: String,
    pub label: String,
    pub incomplete: i64,
    pub completed: i64,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct BurnupPoint {
    pub date: String,
    pub total: i64,
    pub completed: i64,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct UpcomingTask {
    pub id: String,
    pub name: String,
    pub due_date: String,
    pub assignee_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DashboardData {
    pub project_id: String,
    pub today: String,
    pub total: i64,
    pub completed: i64,
    pub incomplete: i64,
    pub overdue: i64,
    pub milestones: i64,
    pub by_section: Vec<Bucket>,
    pub by_assignee: Vec<Bucket>,
    pub burnup: Vec<BurnupPoint>,
    pub upcoming: Vec<UpcomingTask>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ProjectLink {
    pub id: String,
    pub project_id: String,
    pub title: String,
    pub url: String,
    pub created_by: String,
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct KeyResources {
    pub project_id: String,
    pub brief: String,
    pub brief_updated_by: Option<String>,
    pub brief_updated_at: Option<String>,
    pub links: Vec<ProjectLink>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DependencyTask {
    pub dependency_id: String,
    pub id: String,
    pub name: String,
    pub completed: bool,
    pub due_date: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TaskDependencies {
    pub task_id: String,
    pub blocked_by: Vec<DependencyTask>,
    pub blocking: Vec<DependencyTask>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ExportFile {
    pub filename: String,
    pub mime_type: String,
    pub content: String,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CalendarFeed {
    pub id: String,
    pub path: String,
    pub created_at: String,
}

/// A project of the archive or the trash.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ProjectRow {
    pub id: String,
    pub name: String,
    pub is_private: bool,
    pub archived_at: Option<String>,
    pub deleted_at: Option<String>,
    pub purge_at: Option<String>,
    pub project_base_color_id: String,
    pub project_icon_id: String,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PrintSubtask {
    pub id: String,
    pub name: String,
    pub completed: bool,
    pub due_date: Option<String>,
    pub assignee_name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PrintComment {
    pub author_name: String,
    pub created_at: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TaskPrint {
    pub id: String,
    pub name: String,
    pub completed: bool,
    pub task_kind: String,
    pub description: String,
    pub assignee_name: Option<String>,
    pub start_date: Option<String>,
    pub due_date: Option<String>,
    pub created_at: String,
    pub project_names: Vec<String>,
    pub tag_names: Vec<String>,
    pub subtasks: Vec<PrintSubtask>,
    pub comments: Vec<PrintComment>,
}

/// An API timestamp as a local calendar date.
pub fn local_date(s: &str) -> Option<NaiveDate> {
    crate::features::task::dates::local_date(s)
}

/// A local calendar date as the API stores dates (end of the local day, UTC).
pub fn date_to_server(d: NaiveDate) -> String {
    crate::features::task::dates::due_date_to_server(d)
}

pub async fn load_timeline(project_id: &str) -> Result<TimelineData, ApiError> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct D {
        project_timeline: TimelineData,
    }
    Ok(
        gql::<D>(q::PROJECT_TIMELINE, json!({ "projectId": project_id }))
            .await?
            .project_timeline,
    )
}

pub async fn load_dashboard(project_id: &str, today: NaiveDate) -> Result<DashboardData, ApiError> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct D {
        project_dashboard: DashboardData,
    }
    Ok(gql::<D>(
        q::PROJECT_DASHBOARD,
        json!({ "projectId": project_id, "today": today.to_string() }),
    )
    .await?
    .project_dashboard)
}

/// `setTaskDates`: `None` leaves a date as it is, `Some(None)` clears it.
pub async fn set_task_dates(
    task_id: &str,
    workspace_id: &str,
    request_id: &str,
    start: Option<Option<NaiveDate>>,
    due: Option<Option<NaiveDate>>,
) -> Result<(), ApiError> {
    let mut input =
        json!({ "taskId": task_id, "workspaceId": workspace_id, "requestId": request_id });
    match start {
        Some(Some(d)) => input["startDate"] = json!(date_to_server(d)),
        Some(None) => input["clearStartDate"] = json!(true),
        None => {}
    }
    match due {
        Some(Some(d)) => input["dueDate"] = json!(date_to_server(d)),
        Some(None) => input["clearDueDate"] = json!(true),
        None => {}
    }
    gql::<Value>(q::SET_TASK_DATES, json!({ "input": input }))
        .await
        .map(|_| ())
}

/// Run a mutation with `{ "input": input }` and decode `data[field]`.
pub async fn mutate<T: serde::de::DeserializeOwned>(
    doc: &str,
    field: &str,
    input: Value,
) -> Result<T, ApiError> {
    let v = gql::<Value>(doc, json!({ "input": input })).await?;
    serde_json::from_value(v.get(field).cloned().unwrap_or(Value::Null))
        .map_err(|e| ApiError::Decode(e.to_string()))
}

/// Run a query and decode `data[field]`.
pub async fn query<T: serde::de::DeserializeOwned>(
    doc: &str,
    field: &str,
    vars: Value,
) -> Result<T, ApiError> {
    let v = gql::<Value>(doc, vars).await?;
    serde_json::from_value(v.get(field).cloned().unwrap_or(Value::Null))
        .map_err(|e| ApiError::Decode(e.to_string()))
}

/// Save `content` as a file (browser only).
pub fn download(filename: &str, mime_type: &str, content: &str) {
    #[cfg(feature = "hydrate")]
    {
        use wasm_bindgen::JsCast;
        let Some(doc) = web_sys::window().and_then(|w| w.document()) else {
            return;
        };
        let href = format!(
            "data:{mime_type},{}",
            String::from(js_sys::encode_uri_component(content))
        );
        if let Ok(a) = doc.create_element("a") {
            let _ = a.set_attribute("href", &href);
            let _ = a.set_attribute("download", filename);
            let _ = a.set_attribute("style", "display:none");
            if let Some(body) = doc.body() {
                let _ = body.append_child(&a);
                if let Ok(el) = a.clone().dyn_into::<web_sys::HtmlElement>() {
                    el.click();
                }
                let _ = body.remove_child(&a);
            }
        }
    }
    #[cfg(not(feature = "hydrate"))]
    let _ = (filename, mime_type, content);
}

/// Open the browser's print dialog.
pub fn print_page() {
    #[cfg(feature = "hydrate")]
    if let Some(w) = web_sys::window() {
        let _ = w.print();
    }
}

/// Open `url` in a new tab.
pub fn open_in_new_tab(url: &str) {
    #[cfg(feature = "hydrate")]
    if let Some(w) = web_sys::window() {
        let _ = w.open_with_url_and_target(url, "_blank");
    }
    #[cfg(not(feature = "hydrate"))]
    let _ = url;
}

/// Navigate the whole page (e.g. to a `mailto:` link).
pub fn open_url(url: &str) {
    #[cfg(feature = "hydrate")]
    if let Some(w) = web_sys::window() {
        let _ = w.location().set_href(url);
    }
    #[cfg(not(feature = "hydrate"))]
    let _ = url;
}

/// The site origin (`https://planio.example`), `""` outside the browser.
pub fn origin() -> String {
    #[cfg(feature = "hydrate")]
    {
        web_sys::window()
            .and_then(|w| w.location().origin().ok())
            .unwrap_or_default()
    }
    #[cfg(not(feature = "hydrate"))]
    {
        String::new()
    }
}

/// Read the first file picked in `<input type="file">` as text, then call
/// `done` with it (browser only; `File.text()` through JS interop).
pub fn read_picked_file(
    input: &web_sys::HtmlInputElement,
    done: impl FnOnce(String, String) + 'static,
) {
    #[cfg(feature = "hydrate")]
    {
        use wasm_bindgen::{JsCast, prelude::Closure};
        let files = js_sys::Reflect::get(input, &"files".into()).ok();
        let file = files.and_then(|f| js_sys::Reflect::get(&f, &0.into()).ok());
        let Some(file) = file.filter(|f| !f.is_undefined() && !f.is_null()) else {
            return;
        };
        let name = js_sys::Reflect::get(&file, &"name".into())
            .ok()
            .and_then(|n| n.as_string())
            .unwrap_or_default();
        let Ok(text_fn) = js_sys::Reflect::get(&file, &"text".into())
            .and_then(|f| f.dyn_into::<js_sys::Function>())
        else {
            return;
        };
        let Ok(promise) = text_fn
            .call0(&file)
            .and_then(|p| p.dyn_into::<js_sys::Promise>())
        else {
            return;
        };
        let cb = Closure::once(move |v: wasm_bindgen::JsValue| {
            done(name, v.as_string().unwrap_or_default());
        });
        let _ = promise.then(&cb);
        cb.forget();
    }
    #[cfg(not(feature = "hydrate"))]
    let _ = (input, done);
}
