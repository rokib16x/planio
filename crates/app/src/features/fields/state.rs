//! Client state of custom fields: definitions, per-scope column settings,
//! task values and saved views, shared by every view (list, board, detail,
//! timeline). Loaded per scope; kept live by [`FieldsSync`].

use std::collections::{HashMap, HashSet};

use leptos::{prelude::*, task::spawn_local};
use planio_core::models::fields::{FieldType, FieldValue, NumberFormat, ViewConfig};
use serde::Deserialize;
use serde_json::{Value, json};

use super::graphql as q;
use crate::{
    api::{gql, handle_error},
    components::ui::use_toasts,
    features::task::{
        commands::StoreExt,
        model::{TaskRes, normalize_task},
    },
    realtime::{request_id, use_subscription},
    state::{
        entities::{EntityState, ProjectTask, TeammateTask},
        global::GlobalState,
    },
};

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct OptionDef {
    pub id: String,
    pub field_id: String,
    pub name: String,
    pub color: String,
    pub position: f64,
    pub archived: bool,
}

/// A custom field definition (`CustomField`).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FieldDef {
    pub id: String,
    pub workspace_id: String,
    pub project_id: Option<String>,
    pub name: String,
    pub description: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub number_format: String,
    pub unit: String,
    pub decimals: i32,
    pub archived: bool,
    pub options: Vec<OptionDef>,
}

impl FieldDef {
    pub fn ty(&self) -> FieldType {
        FieldType::parse(&self.kind).unwrap_or_default()
    }
    pub fn number_format(&self) -> NumberFormat {
        NumberFormat {
            format: self.number_format.clone(),
            unit: self.unit.clone(),
            decimals: self.decimals,
        }
    }
    pub fn option(&self, id: &str) -> Option<&OptionDef> {
        self.options.iter().find(|o| o.id == id)
    }
    /// Options that can be picked.
    pub fn live_options(&self) -> Vec<OptionDef> {
        self.options
            .iter()
            .filter(|o| !o.archived)
            .cloned()
            .collect()
    }
}

/// A field's column/board settings in a project or My Tasks.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FieldSettings {
    pub field_id: String,
    pub position: f64,
    pub column_width: String,
    pub column_order: i64,
    pub column_visible: bool,
    pub board_visible: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct ScopedRes {
    #[serde(flatten)]
    settings: FieldSettings,
    field: FieldDef,
}

/// `TaskFieldValue`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ValueRes {
    pub task_id: String,
    pub field_id: String,
    pub text: Option<String>,
    pub number: Option<f64>,
    pub date: Option<String>,
    pub checked: Option<bool>,
    pub teammate_id: Option<String>,
    pub option_ids: Vec<String>,
}

impl ValueRes {
    pub fn value(&self) -> FieldValue {
        FieldValue {
            text: self.text.clone(),
            number: self.number,
            date: self.date.clone(),
            checked: self.checked,
            teammate_id: self.teammate_id.clone(),
            option_ids: self.option_ids.clone(),
        }
    }
}

/// `SavedView`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SavedViewRes {
    pub id: String,
    pub workspace_id: String,
    pub project_id: Option<String>,
    pub teammate_id: String,
    pub name: String,
    pub view_kind: String,
    pub shared: bool,
    pub is_default: bool,
    pub config: Value,
    pub position: f64,
}

impl SavedViewRes {
    pub fn config(&self) -> ViewConfig {
        serde_json::from_value(self.config.clone()).unwrap_or_default()
    }
}

/// Where views and column settings live: `p:<project>` or `my:<workspace>`.
pub fn scope_key(project_id: Option<&str>, workspace_id: &str) -> String {
    match project_id {
        Some(p) => format!("p:{p}"),
        None => format!("my:{workspace_id}"),
    }
}

/// What the current list/board shows (published by the mounted view so the
/// page header's views menu can save it).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CurrentView {
    pub scope: String,
    pub kind: String,
    pub config: ViewConfig,
    pub active_view: Option<String>,
}

#[derive(Clone, Copy)]
pub struct FieldsState {
    pub defs: RwSignal<HashMap<String, FieldDef>>,
    /// Column settings per scope key, in field order.
    pub scoped: RwSignal<HashMap<String, Vec<FieldSettings>>>,
    /// The workspace library (field ids, by name).
    pub library: RwSignal<Vec<String>>,
    pub values: RwSignal<HashMap<(String, String), FieldValue>>,
    pub views: RwSignal<HashMap<String, Vec<SavedViewRes>>>,
    /// Scopes loaded (fields + values), views loaded.
    loaded: RwSignal<HashSet<String>>,
    views_loaded: RwSignal<HashSet<String>>,
    pub current: RwSignal<Option<CurrentView>>,
}

pub fn provide_fields() -> FieldsState {
    let s = FieldsState {
        defs: RwSignal::new(HashMap::new()),
        scoped: RwSignal::new(HashMap::new()),
        library: RwSignal::new(Vec::new()),
        values: RwSignal::new(HashMap::new()),
        views: RwSignal::new(HashMap::new()),
        loaded: RwSignal::new(HashSet::new()),
        views_loaded: RwSignal::new(HashSet::new()),
        current: RwSignal::new(None),
    };
    provide_context(s);
    s
}

pub fn use_fields() -> FieldsState {
    use_context::<FieldsState>().unwrap_or_else(provide_fields)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProjectFieldsData {
    project_custom_fields: Vec<ScopedRes>,
    project_field_values: Vec<ValueRes>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MyFieldsData {
    my_tasks_custom_fields: Vec<ScopedRes>,
    my_tasks_field_values: Vec<ValueRes>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LibraryData {
    library_custom_fields: Vec<FieldDef>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ViewsData {
    saved_views: Vec<SavedViewRes>,
}

fn ws_of(g: &GlobalState) -> String {
    untrack(|| g.workspace_id()).unwrap_or_default()
}

impl FieldsState {
    pub fn def(&self, id: &str) -> Option<FieldDef> {
        self.defs.with(|d| d.get(id).cloned())
    }

    /// A task's value (tracked).
    pub fn value(&self, task_id: &str, field_id: &str) -> Option<FieldValue> {
        self.values
            .with(|m| m.get(&(task_id.to_owned(), field_id.to_owned())).cloned())
    }

    fn put_defs(&self, defs: impl IntoIterator<Item = FieldDef>) {
        self.defs.update(|m| {
            for d in defs {
                m.insert(d.id.clone(), d);
            }
        });
    }

    /// Replace the values of `tasks` with `values` (tasks without a value are cleared).
    pub fn put_values(&self, tasks: Option<&HashSet<String>>, values: Vec<ValueRes>) {
        self.values.update(|m| {
            if let Some(tasks) = tasks {
                m.retain(|(t, _), _| !tasks.contains(t));
            }
            for v in values {
                let val = v.value();
                m.insert((v.task_id, v.field_id), val);
            }
        });
    }

    fn put_scoped(&self, key: String, rows: Vec<ScopedRes>) {
        let settings: Vec<FieldSettings> = rows.iter().map(|r| r.settings.clone()).collect();
        self.put_defs(rows.into_iter().map(|r| r.field));
        self.scoped.update(|m| {
            m.insert(key, settings);
        });
    }

    /// Column settings of a scope (tracked).
    pub fn scope_fields(&self, key: &str) -> Vec<FieldSettings> {
        self.scoped
            .with(|m| m.get(key).cloned().unwrap_or_default())
    }

    /// Load a project's fields and values (again when `force`).
    pub fn load_project(&self, project_id: &str, force: bool) {
        let key = format!("p:{project_id}");
        if !force && self.loaded.with_untracked(|l| l.contains(&key)) {
            return;
        }
        self.loaded.update(|l| {
            l.insert(key.clone());
        });
        let s = *self;
        let pid = project_id.to_owned();
        spawn_local(async move {
            match gql::<ProjectFieldsData>(q::PROJECT_FIELDS, json!({ "p": pid })).await {
                Ok(d) => {
                    s.put_scoped(key, d.project_custom_fields);
                    s.put_values(None, d.project_field_values);
                }
                Err(e) => {
                    s.loaded.update(|l| {
                        l.remove(&key);
                    });
                    let _ = handle_error(e);
                }
            }
        });
    }

    /// Load the viewer's My Tasks field columns and values.
    pub fn load_my_tasks(&self, workspace_id: &str, force: bool) {
        let key = format!("my:{workspace_id}");
        if workspace_id.is_empty() || (!force && self.loaded.with_untracked(|l| l.contains(&key))) {
            return;
        }
        self.loaded.update(|l| {
            l.insert(key.clone());
        });
        let s = *self;
        let ws = workspace_id.to_owned();
        spawn_local(async move {
            match gql::<MyFieldsData>(q::MY_TASKS_FIELDS, json!({ "w": ws })).await {
                Ok(d) => {
                    s.put_scoped(key, d.my_tasks_custom_fields);
                    s.put_values(None, d.my_tasks_field_values);
                }
                Err(e) => {
                    s.loaded.update(|l| {
                        l.remove(&key);
                    });
                    let _ = handle_error(e);
                }
            }
        });
    }

    /// Load the workspace library.
    pub fn load_library(&self, workspace_id: &str) {
        if workspace_id.is_empty() {
            return;
        }
        let s = *self;
        let ws = workspace_id.to_owned();
        spawn_local(async move {
            if let Ok(d) = gql::<LibraryData>(q::LIBRARY_FIELDS, json!({ "w": ws })).await {
                s.library.set(
                    d.library_custom_fields
                        .iter()
                        .map(|f| f.id.clone())
                        .collect(),
                );
                s.put_defs(d.library_custom_fields);
            }
        });
    }

    /// Load the values of some tasks (task detail, bulk results).
    pub fn load_task_values(&self, task_ids: Vec<String>) {
        if task_ids.is_empty() {
            return;
        }
        let s = *self;
        spawn_local(async move {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct D {
                task_field_values: Vec<ValueRes>,
            }
            if let Ok(d) = gql::<D>(q::TASK_VALUES, json!({ "t": task_ids })).await {
                let set: HashSet<String> = task_ids.into_iter().collect();
                s.put_values(Some(&set), d.task_field_values);
            }
        });
    }

    /// Saved views of a scope (tracked); loads them the first time.
    pub fn scope_views(&self, project_id: Option<&str>, workspace_id: &str) -> Vec<SavedViewRes> {
        let key = scope_key(project_id, workspace_id);
        if !self.views_loaded.with_untracked(|l| l.contains(&key)) && !workspace_id.is_empty() {
            self.views_loaded.update_untracked(|l| {
                l.insert(key.clone());
            });
            self.reload_views(project_id.map(str::to_owned), workspace_id.to_owned());
        }
        self.views
            .with(|m| m.get(&key).cloned().unwrap_or_default())
    }

    pub fn reload_views(&self, project_id: Option<String>, workspace_id: String) {
        let s = *self;
        spawn_local(async move {
            if let Ok(d) = gql::<ViewsData>(
                q::SAVED_VIEWS,
                json!({ "w": workspace_id, "p": project_id }),
            )
            .await
            {
                let key = scope_key(project_id.as_deref(), &workspace_id);
                s.views.update(|m| {
                    m.insert(key, d.saved_views);
                });
            }
        });
    }

    pub fn view(&self, id: &str) -> Option<SavedViewRes> {
        self.views
            .with(|m| m.values().flatten().find(|v| v.id == id).cloned())
    }

    // ------------------------------------------------------------------ writes

    /// Set (or clear, with an empty value) a task's value, optimistically.
    pub fn set_value(&self, task_id: &str, field_id: &str, value: FieldValue) {
        let s = *self;
        let key = (task_id.to_owned(), field_id.to_owned());
        let prev = self.values.with_untracked(|m| m.get(&key).cloned());
        self.values.update(|m| {
            if value.is_empty() {
                m.remove(&key);
            } else {
                m.insert(key.clone(), value.clone());
            }
        });
        let g = expect_context::<GlobalState>();
        let input = json!({ "input": {
            "taskId": task_id, "fieldId": field_id, "workspaceId": ws_of(&g),
            "value": value_input(&value), "requestId": request_id(),
        } });
        let toasts = use_toasts();
        spawn_local(async move {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct D {
                set_task_field_value: P,
            }
            #[derive(Deserialize)]
            struct P {
                value: Option<ValueRes>,
            }
            match gql::<D>(q::SET_VALUE, input).await {
                Ok(d) => s.values.update(|m| match d.set_task_field_value.value {
                    Some(v) => {
                        m.insert(key, v.value());
                    }
                    None => {
                        m.remove(&key);
                    }
                }),
                Err(e) => {
                    s.values.update(|m| match prev {
                        Some(p) => {
                            m.insert(key, p);
                        }
                        None => {
                            m.remove(&key);
                        }
                    });
                    toasts.error("Couldn't save the field", handle_error(e).to_string());
                }
            }
        });
    }

    /// Run a mutation returning a field definition, then refresh `scope`.
    pub fn field_mutation(
        &self,
        doc: &'static str,
        root: &'static str,
        input: Value,
        error: &'static str,
        after: impl FnOnce(FieldDef) + 'static,
    ) {
        let s = *self;
        let toasts = use_toasts();
        spawn_local(async move {
            match gql::<Value>(doc, json!({ "input": input })).await {
                Ok(d) => {
                    if let Ok(f) = serde_json::from_value::<FieldDef>(d[root].clone()) {
                        if !f.id.is_empty() {
                            s.put_defs([f.clone()]);
                        }
                        after(f);
                    }
                }
                Err(e) => {
                    toasts.error(error, handle_error(e).to_string());
                }
            }
        });
    }

    /// Change a field's column/board settings in a scope, optimistically.
    pub fn update_column(&self, scope: &str, field_id: &str, patch: ColumnPatch) {
        let key = scope.to_owned();
        let prev = self.scoped.with_untracked(|m| m.get(&key).cloned());
        let mut found = false;
        self.scoped.update(|m| {
            if let Some(rows) = m.get_mut(&key) {
                for r in rows.iter_mut().filter(|r| r.field_id == field_id) {
                    found = true;
                    if let Some(w) = &patch.width {
                        r.column_width = w.clone();
                    }
                    if let Some(o) = patch.order {
                        r.column_order = o;
                    }
                    if let Some(v) = patch.visible {
                        r.column_visible = v;
                    }
                    if let Some(b) = patch.board_visible {
                        r.board_visible = b;
                    }
                }
            }
        });
        if !found {
            return;
        }
        let g = expect_context::<GlobalState>();
        let (doc, mut input) = match key.strip_prefix("p:") {
            Some(p) => (
                q::UPDATE_PROJECT_FIELD,
                json!({ "projectId": p, "fieldId": field_id }),
            ),
            None => (
                q::UPDATE_MY_COLUMN,
                json!({ "workspaceId": ws_of(&g), "fieldId": field_id }),
            ),
        };
        input["columnWidth"] = json!(patch.width);
        input["columnOrder"] = json!(patch.order);
        input["columnVisible"] = json!(patch.visible);
        input["boardVisible"] = json!(patch.board_visible);
        input["requestId"] = json!(request_id());
        let s = *self;
        let toasts = use_toasts();
        spawn_local(async move {
            if let Err(e) = gql::<Value>(doc, json!({ "input": input })).await {
                s.scoped.update(|m| {
                    if let Some(p) = prev {
                        m.insert(key, p);
                    }
                });
                toasts.error("Couldn't save the column", handle_error(e).to_string());
            }
        });
    }

    /// Re-read a scope after a definition change.
    pub fn refresh_scope(&self, scope: &str) {
        if let Some(p) = scope.strip_prefix("p:") {
            self.load_project(p, true);
        } else if let Some(w) = scope.strip_prefix("my:") {
            self.load_my_tasks(w, true);
        }
    }

    /// Add a library field to a project (a new list column).
    pub fn add_to_project(&self, project_id: &str, field_id: &str) {
        let s = *self;
        let pid = project_id.to_owned();
        let input = json!({ "input": { "projectId": project_id, "fieldId": field_id, "requestId": request_id() } });
        let toasts = use_toasts();
        spawn_local(async move {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct D {
                add_custom_field_to_project: Vec<ScopedRes>,
            }
            match gql::<D>(q::ADD_TO_PROJECT, input).await {
                Ok(d) => s.put_scoped(format!("p:{pid}"), d.add_custom_field_to_project),
                Err(e) => {
                    toasts.error("Couldn't add the field", handle_error(e).to_string());
                }
            }
        });
    }

    pub fn remove_from_project(&self, project_id: &str, field_id: &str) {
        let s = *self;
        let pid = project_id.to_owned();
        let input = json!({ "input": { "projectId": project_id, "fieldId": field_id, "requestId": request_id() } });
        let toasts = use_toasts();
        spawn_local(async move {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct D {
                remove_custom_field_from_project: Vec<ScopedRes>,
            }
            match gql::<D>(q::REMOVE_FROM_PROJECT, input).await {
                Ok(d) => s.put_scoped(format!("p:{pid}"), d.remove_custom_field_from_project),
                Err(e) => {
                    toasts.error("Couldn't remove the field", handle_error(e).to_string());
                }
            }
        });
    }
}

/// Column settings to change.
#[derive(Debug, Clone, Default)]
pub struct ColumnPatch {
    pub width: Option<String>,
    pub order: Option<i64>,
    pub visible: Option<bool>,
    pub board_visible: Option<bool>,
}

/// `CustomFieldValueInput` of a value.
pub fn value_input(v: &FieldValue) -> Value {
    if v.is_empty() {
        return json!({});
    }
    json!({
        "text": v.text, "number": v.number, "date": v.date,
        "checked": v.checked, "teammateId": v.teammate_id, "optionIds": v.option_ids,
    })
}

// ------------------------------------------------------------------ bulk results

/// A `BulkTasksChange` (mutation result or live event).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct BulkChange {
    pub task_ids: Vec<String>,
    pub created_task_ids: Vec<String>,
    pub deleted_task_ids: Vec<String>,
    pub removed_teammate_task_ids: Vec<String>,
    pub removed_project_task_ids: Vec<String>,
    pub tasks: Vec<TaskRes>,
    pub teammate_tasks: Vec<TeammateTask>,
    pub project_tasks: Vec<ProjectTask>,
    pub field_values: Vec<ValueRes>,
}

/// Put a bulk result into the stores (tasks, rows, tags, values).
pub fn apply_bulk(es: &EntityState, fx: &FieldsState, c: BulkChange) {
    untrack(|| {
        for id in &c.removed_teammate_task_ids {
            es.teammate_tasks.remove(id);
        }
        for id in &c.removed_project_task_ids {
            es.project_tasks.remove(id);
        }
        let ids: HashSet<String> = c.tasks.iter().map(|t| t.id.clone()).collect();
        for t in c.tasks {
            // Tags removed by the batch disappear from the task.
            let keep: HashSet<String> = t.task_tags.iter().map(|x| x.id.clone()).collect();
            let gone: Vec<String> = es.task_tags.with_all(|v| {
                v.iter()
                    .filter(|x| x.task_id == t.id && !keep.contains(&x.id))
                    .map(|x| x.id.clone())
                    .collect()
            });
            for g in gone {
                es.task_tags.remove(&g);
            }
            normalize_task(es, t);
        }
        // My Tasks / project rows of these tasks: the result is the truth.
        let tt_keep: HashSet<String> = c.teammate_tasks.iter().map(|r| r.id.clone()).collect();
        let stale: Vec<String> = es.teammate_tasks.with_all(|v| {
            v.iter()
                .filter(|r| ids.contains(&r.task_id) && !tt_keep.contains(&r.id))
                .map(|r| r.id.clone())
                .collect()
        });
        for s in stale {
            es.teammate_tasks.remove(&s);
        }
        es.teammate_tasks.upsert_many(c.teammate_tasks);
        let pt_keep: HashSet<String> = c.project_tasks.iter().map(|r| r.id.clone()).collect();
        let stale: Vec<String> = es.project_tasks.with_all(|v| {
            v.iter()
                .filter(|r| ids.contains(&r.task_id) && !pt_keep.contains(&r.id))
                .map(|r| r.id.clone())
                .collect()
        });
        for s in stale {
            es.project_tasks.remove(&s);
        }
        es.project_tasks.upsert_many(c.project_tasks);
        fx.put_values(Some(&ids), c.field_values);
    });
}

// ------------------------------------------------------------------ live

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FieldsChanged {
    custom_fields_changed: FieldsChange,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FieldsChange {
    project_id: Option<String>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ValuesChanged {
    task_field_values_changed: ValuesChange,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ValuesChange {
    values: Vec<ValueRes>,
    cleared: Vec<ValueRes>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ViewsChanged {
    saved_views_changed: ViewsChange,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ViewsChange {
    workspace_id: String,
    project_id: Option<String>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BulkChanged {
    tasks_bulk_changed: BulkChange,
}

/// Live updates of fields, values, views and bulk actions (mount once, in the shell).
#[component]
pub fn FieldsSync() -> impl IntoView {
    let fx = use_fields();
    let es = expect_context::<EntityState>();
    let g = expect_context::<GlobalState>();
    let rid = request_id();
    let vars = move || {
        g.workspace_id()
            .map(|w| json!({ "workspaceId": w, "requestId": rid.clone() }))
    };
    use_subscription::<FieldsChanged, _, _>(q::FIELDS_CHANGED, vars.clone(), move |d| {
        let ws = ws_of(&g);
        // Re-read what is loaded: the project's fields, My Tasks, the library.
        let loaded: Vec<String> = fx.loaded.with_untracked(|l| l.iter().cloned().collect());
        for key in loaded {
            let hit = match &d.custom_fields_changed.project_id {
                Some(p) => key == format!("p:{p}"),
                None => true,
            };
            if hit {
                fx.refresh_scope(&key);
            }
        }
        fx.load_library(&ws);
    });
    use_subscription::<ValuesChanged, _, _>(q::VALUES_CHANGED, vars.clone(), move |d| {
        let c = d.task_field_values_changed;
        fx.values.update(|m| {
            for r in c.cleared {
                m.remove(&(r.task_id, r.field_id));
            }
            for v in c.values {
                let val = v.value();
                m.insert((v.task_id, v.field_id), val);
            }
        });
    });
    use_subscription::<ViewsChanged, _, _>(q::VIEWS_CHANGED, vars.clone(), move |d| {
        let c = d.saved_views_changed;
        fx.reload_views(c.project_id, c.workspace_id);
    });
    use_subscription::<BulkChanged, _, _>(q::BULK_CHANGED, vars, move |d| {
        let mut c = d.tasks_bulk_changed;
        for t in c.tasks.iter_mut() {
            t.is_new = false;
        }
        apply_bulk(&es, &fx, c);
    });
    // The library of the current workspace.
    Effect::new(move |_| {
        if let Some(ws) = g.workspace_id() {
            fx.load_library(&ws);
        }
    });
}
