//! Per-view state and the scope-aware selectors/commands shared by My Tasks and
//! project views (they dispatch on the scope). One `ViewCtx` is created by each mounted
//! view and provided to its children.

use std::collections::{HashMap, HashSet};

use leptos::{prelude::*, task::spawn_local};
use serde::Deserialize;
use serde_json::{Value, json};

use planio_core::models::fields::{FieldFilter, FieldSort, ViewColumn};

use super::TaskScope;
use crate::{
    api::{Connection, gql, handle_error},
    components::ui::{ActionToasts, provide_action_toasts},
    features::task::{
        AddTaskScope, TaskCommands,
        commands::{StoreExt, is_temp, local_position, run, temp_id},
        components::{priority_rank, teammate_name},
        dates, graphql as q,
        model::*,
        subscriptions::{
            PtsUndeleteDeletePayload, PtsUndeleteKeepPayload, TtsUndeleteDeletePayload,
            TtsUndeleteKeepPayload, move_project_tasks, move_teammate_tasks,
        },
    },
    realtime::use_subscription,
    state::{
        entities::{
            EntityState, OrderKey, ProjectTask, ProjectTaskSection, Task, TeammateTask,
            TeammateTaskSection,
        },
        global::GlobalState,
    },
};

pub const DEFAULT_SECTION_NAME: &str = "Untitled Section";

/// `TaskListSortStatusCode`
pub mod sort {
    pub const NONE: &str = "NONE";
    pub const DUE_DATE: &str = "DUE_DATE";
    pub const LIKES: &str = "LIKES";
    pub const ALPHABETICAL: &str = "ALPHABETICAL";
    pub const PROJECT: &str = "PROJECT";
    pub const ASSIGNEE: &str = "ASSIGNEE";
    pub const CREATION_TIME: &str = "CREATION_TIME";
    pub const PRIORITY: &str = "PRIORITY";
}

/// `TaskListCompletedStatusCode`
pub mod completed {
    pub const INCOMPLETE: &str = "INCOMPLETE";
    pub const COMPLETED: &str = "COMPLETED";
    pub const TODAY: &str = "COMPLETED_TODAY";
    pub const YESTERDAY: &str = "COMPLETED_YESTERDAY";
    pub const WEEK1: &str = "COMPLETED_1_WEEK";
    pub const WEEKS2: &str = "COMPLETED_2_WEEKS";
    pub const WEEKS3: &str = "COMPLETED_3_WEEKS";
    pub const ALL: &str = "ALL";
}

/// `TaskColumnType`
pub mod col {
    pub const TASK_NAME: &str = "TASK_NAME";
    pub const ASSIGNEE: &str = "ASSIGNEE";
    pub const DUE_DATE: &str = "DUE_DATE";
    pub const PROJECT: &str = "PROJECT";
    pub const PROJECTS: &str = "PROJECTS";
    pub const TAGS: &str = "TAGS";
    pub const PRIORITY: &str = "PRIORITY";
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewKind {
    List,
    Board,
    Calendar,
    Files,
}

/// A section of the current scope (teammate or project task section).
#[derive(Clone, Debug, PartialEq)]
pub struct SectionInfo {
    pub id: String,
    pub name: String,
    pub assigned: bool,
    pub created_at: String,
    pub updated_at: String,
    pub position: Option<f64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MyTasksPage {
    teammate_task_sections: Connection<TeammateTaskSectionRes>,
    teammate_task_columns: Connection<ColumnRes>,
    teammate_task_list_status: Option<ListStatusRes>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProjectsPage {
    project_task_sections: Connection<ProjectTaskSectionRes>,
    project_task_columns: Connection<ColumnRes>,
    project_task_list_status: Option<ListStatusRes>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PrioritiesData {
    task_priorities: Connection<TaskPriorityRes>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ColumnUpdated {
    teammate_task_column_updated: ColumnRes,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ListStatusUpdated {
    teammate_task_list_status_updated: ListStatusRes,
}

#[derive(Clone, Copy)]
pub struct ViewCtx {
    pub scope: Signal<TaskScope>,
    pub kind: ViewKind,
    pub es: EntityState,
    pub g: GlobalState,
    pub cmd: TaskCommands,
    pub columns: RwSignal<Vec<ColumnRes>>,
    pub status: RwSignal<ListStatusRes>,
    /// The page query finished for the current scope.
    pub loaded: RwSignal<bool>,
    /// Short skeleton while sorting/filtering (`contentLoading`).
    pub content_loading: RwSignal<bool>,
    /// Sections whose name input is open (`isNew`).
    pub new_sections: RwSignal<HashSet<String>>,
    pub undo: ActionToasts,
    /// Section id whose "delete section" dialog is open.
    pub delete_modal: RwSignal<Option<String>>,
    pub customize_open: RwSignal<bool>,
    /// Task row currently being dragged (dimmed in place).
    pub dragging: RwSignal<Option<String>>,
    /// Custom fields (definitions, values, column settings, saved views).
    pub fx: crate::features::fields::FieldsState,
    /// Sort by a custom field (wins over the built-in sort).
    pub field_sort: RwSignal<Option<FieldSort>>,
    /// Custom field filters (all must match).
    pub field_filters: RwSignal<Vec<FieldFilter>>,
    /// Group the list/board by a custom field.
    pub group_by: RwSignal<Option<String>>,
    /// Columns of the active saved view (local; saved with the view).
    pub view_columns: RwSignal<Option<Vec<ViewColumn>>>,
    /// The saved view applied (`?view=`), if any.
    pub active_view: RwSignal<Option<String>>,
    /// Selected task ids (bulk actions), in selection order.
    pub selection: RwSignal<Vec<String>>,
    /// Where a shift-click range starts.
    pub sel_anchor: RwSignal<Option<String>>,
}

impl ViewCtx {
    /// Create, load and provide the view state for `scope`.
    pub fn provide(scope: Signal<TaskScope>, kind: ViewKind) -> Self {
        let cmd = TaskCommands::new();
        let ctx = Self {
            scope,
            kind,
            es: cmd.es,
            g: cmd.g,
            cmd,
            columns: RwSignal::new(Vec::new()),
            status: RwSignal::new(ListStatusRes {
                task_list_completed_status: StatusCode {
                    id: String::new(),
                    status_code: completed::INCOMPLETE.into(),
                },
                task_list_sort_status: StatusCode {
                    id: String::new(),
                    status_code: sort::NONE.into(),
                },
                ..Default::default()
            }),
            loaded: RwSignal::new(false),
            content_loading: RwSignal::new(false),
            new_sections: RwSignal::new(HashSet::new()),
            undo: provide_action_toasts(),
            delete_modal: RwSignal::new(None),
            customize_open: RwSignal::new(false),
            dragging: RwSignal::new(None),
            fx: crate::features::fields::use_fields(),
            field_sort: RwSignal::new(None),
            field_filters: RwSignal::new(Vec::new()),
            group_by: RwSignal::new(None),
            view_columns: RwSignal::new(None),
            active_view: RwSignal::new(None),
            selection: RwSignal::new(Vec::new()),
            sel_anchor: RwSignal::new(None),
        };
        provide_context(ctx);
        ctx.load();
        ctx.live_settings();
        ctx.use_fields();
        ctx
    }

    fn load(self) {
        let ctx = self;
        Effect::new(move |_| {
            let scope = ctx.scope.get();
            let (Some(me), Some(ws)) = (ctx.g.me_id(), ctx.g.workspace_id()) else {
                return;
            };
            ctx.loaded.set(false);
            let es = ctx.es;
            if untrack(|| es.task_priorities.is_empty()) {
                spawn_local(async move {
                    if let Ok(d) = gql::<PrioritiesData>(q::TASK_PRIORITIES, json!({})).await {
                        crate::features::task::model::normalize_priorities(
                            &es,
                            d.task_priorities.into_nodes(),
                        );
                    }
                });
            }
            spawn_local(async move {
                let res = match scope.clone() {
                    TaskScope::MyTasks => gql::<MyTasksPage>(
                        q::MY_TASKS_PAGE,
                        json!({ "workspaceId": ws, "teammateId": me }),
                    )
                    .await
                    .map(|d| {
                        normalize_teammate_sections(&es, d.teammate_task_sections.into_nodes());
                        (
                            d.teammate_task_columns.into_nodes(),
                            d.teammate_task_list_status,
                        )
                    }),
                    TaskScope::Project(pid) => {
                        gql::<ProjectsPage>(q::PROJECTS_PAGE, json!({ "projectId": pid }))
                            .await
                            .map(|d| {
                                normalize_project_sections(
                                    &es,
                                    d.project_task_sections.into_nodes(),
                                );
                                (
                                    d.project_task_columns.into_nodes(),
                                    d.project_task_list_status,
                                )
                            })
                    }
                };
                // Ignore a late answer for a scope we already left.
                if ctx.scope.try_get_untracked().as_ref() != Some(&scope) {
                    return;
                }
                match res {
                    Ok((cols, status)) => {
                        ctx.columns.set(cols);
                        if let Some(s) = status {
                            ctx.status.set(s);
                        }
                    }
                    Err(e) => {
                        let e = handle_error(e);
                        ctx.cmd
                            .toasts
                            .error("Couldn't load the tasks", e.to_string());
                    }
                }
                ctx.loaded.set(true);
            });
        });
    }

    /// Live list settings of My Tasks (columns, sort/filter) from other tabs.
    fn live_settings(self) {
        let ctx = self;
        let rid = ctx.cmd.request_id();
        let r2 = rid.clone();
        use_subscription::<ListStatusUpdated, _, _>(
            q::TEAMMATE_TASK_LIST_STATUS_UPDATED,
            move || {
                let id = ctx.status.with(|s| s.id.clone());
                (ctx.is_my_tasks() && !id.is_empty()).then(|| json!({ "id": id, "requestId": rid }))
            },
            move |d| ctx.status.set(d.teammate_task_list_status_updated),
        );
        // One subscription per column; columns are few (≤ 8).
        for i in 0..8usize {
            let rid = r2.clone();
            use_subscription::<ColumnUpdated, _, _>(
                q::TEAMMATE_TASK_COLUMN_UPDATED,
                move || {
                    let id = ctx.columns.with(|c| c.get(i).map(|c| c.id.clone()))?;
                    ctx.is_my_tasks()
                        .then(|| json!({ "id": id, "requestId": rid }))
                },
                move |d| {
                    let c = d.teammate_task_column_updated;
                    ctx.columns.update(|cols| {
                        if let Some(x) = cols.iter_mut().find(|x| x.id == c.id) {
                            *x = c;
                        }
                    });
                },
            );
        }
    }

    pub fn is_my_tasks(&self) -> bool {
        matches!(self.scope.get(), TaskScope::MyTasks)
    }

    pub fn project_id(&self) -> Option<String> {
        match self.scope.get() {
            TaskScope::Project(id) => Some(id),
            TaskScope::MyTasks => None,
        }
    }

    fn workspace_id(&self) -> String {
        self.g
            .workspace
            .with_untracked(|w| w.as_ref().map(|w| w.id.clone()))
            .unwrap_or_default()
    }

    fn me(&self) -> String {
        self.g.me_id().unwrap_or_default()
    }

    // ------------------------------------------------------------------ status

    pub fn sort_code(&self) -> String {
        self.status
            .with(|s| s.task_list_sort_status.status_code.clone())
    }

    pub fn completed_code(&self) -> String {
        self.status
            .with(|s| s.task_list_completed_status.status_code.clone())
    }

    pub fn is_sorted(&self, code: &str) -> bool {
        self.status
            .with(|s| s.task_list_sort_status.status_code == code)
    }

    pub(super) fn set_status(&self, sort: Option<&str>, completed: Option<&str>) {
        let ctx = *self;
        let mut input = json!({});
        if let Some(s) = sort {
            input["taskListSortStatusCode"] = json!(s);
        }
        if let Some(c) = completed {
            input["taskListCompletedStatusCode"] = json!(c);
        }
        let apply = {
            let sort = sort.map(str::to_owned);
            let completed = completed.map(str::to_owned);
            move |s: &mut ListStatusRes| {
                if let Some(v) = sort {
                    s.task_list_sort_status.status_code = v;
                }
                if let Some(v) = completed {
                    s.task_list_completed_status.status_code = v;
                }
            }
        };
        let id = self.status.with_untracked(|s| s.id.clone());
        if !untrack(|| self.is_my_tasks()) || id.is_empty() {
            // Projects keep the list status locally (not saved).
            self.status.update(apply);
            return;
        }
        input["id"] = json!(id);
        input["workspaceId"] = json!(self.workspace_id());
        input["requestId"] = json!(self.cmd.request_id());
        crate::state::optimistic(
            ctx.status,
            apply,
            async move {
                gql::<Value>(
                    q::UPDATE_TEAMMATE_TASK_LIST_STATUS,
                    json!({ "input": input }),
                )
                .await
                .map(|_| ())
            },
            "Couldn't save the list settings",
        );
    }

    /// Apply a sort, showing the content skeleton for 200ms.
    pub fn sort_by(&self, code: &str) {
        let ctx = *self;
        let code = code.to_owned();
        ctx.content_loading.set(true);
        set_timeout(
            move || {
                ctx.set_status(Some(&code), None);
                ctx.content_loading.set(false);
            },
            std::time::Duration::from_millis(200),
        );
    }

    /// Header column click: toggle between this sort and none (no skeleton).
    pub fn toggle_sort(&self, code: &str) {
        if self.is_sorted(code) {
            self.set_status(Some(sort::NONE), None);
        } else {
            self.set_status(Some(code), None);
        }
    }

    pub fn set_completed_filter(&self, code: &str) {
        let ctx = *self;
        let code = code.to_owned();
        ctx.content_loading.set(true);
        set_timeout(
            move || {
                ctx.set_status(None, Some(&code));
                ctx.content_loading.set(false);
            },
            std::time::Duration::from_millis(200),
        );
    }

    // ------------------------------------------------------------------ sections

    /// All sections of the scope in their manual order (`position`). Tracked.
    pub fn sections(&self) -> Vec<SectionInfo> {
        let mut v: Vec<SectionInfo> = match self.scope.get() {
            TaskScope::MyTasks => {
                let me = self.me();
                self.es
                    .teammate_task_sections
                    .all()
                    .into_iter()
                    .filter(|s| s.teammate_id == me)
                    .map(|s| SectionInfo {
                        id: s.id,
                        name: s.name,
                        assigned: s.assigned,
                        created_at: s.created_at,
                        updated_at: s.updated_at,
                        position: s.position,
                    })
                    .collect()
            }
            TaskScope::Project(pid) => self
                .es
                .project_task_sections
                .all()
                .into_iter()
                .filter(|s| s.project_id == pid)
                .map(|s| SectionInfo {
                    id: s.id,
                    name: s.name,
                    assigned: false,
                    created_at: s.created_at,
                    updated_at: s.updated_at,
                    position: s.position,
                })
                .collect(),
        };
        v.sort_by(|a, b| {
            OrderKey::new(a.position, &a.created_at)
                .order(&OrderKey::new(b.position, &b.created_at))
        });
        v
    }

    pub fn section_ids(&self) -> Vec<String> {
        self.sections().into_iter().map(|s| s.id).collect()
    }

    pub fn section(&self, id: &str) -> Option<SectionInfo> {
        self.sections().into_iter().find(|s| s.id == id)
    }

    /// (task, section id) of every task row in scope. Tracked.
    pub fn scope_rows(&self) -> Vec<(Task, String)> {
        let rows: Vec<(String, String)> = match self.scope.get() {
            TaskScope::MyTasks => {
                let me = self.me();
                self.es
                    .teammate_tasks
                    .all()
                    .into_iter()
                    .filter(|t| t.teammate_id == me)
                    .map(|t| (t.task_id, t.teammate_task_section_id))
                    .collect()
            }
            TaskScope::Project(pid) => self
                .es
                .project_tasks
                .all()
                .into_iter()
                .filter(|t| t.project_id == pid && !t.project_task_section_id.is_empty())
                .map(|t| (t.task_id, t.project_task_section_id))
                .collect(),
        };
        let mut seen = HashSet::new();
        rows.into_iter()
            .filter(|(id, _)| seen.insert(id.clone()))
            .filter_map(|(id, sid)| self.es.tasks.get(&id).map(|t| (t, sid)))
            .collect()
    }

    /// Task id → (section index, order key of its row) in this scope: the
    /// manual order shared by the list and the board. Tracked.
    fn placements(&self) -> HashMap<String, (usize, OrderKey)> {
        let sections: HashMap<String, usize> = self
            .section_ids()
            .into_iter()
            .enumerate()
            .map(|(i, s)| (s, i))
            .collect();
        let idx = |s: &str| sections.get(s).copied().unwrap_or(usize::MAX);
        match self.scope.get() {
            TaskScope::MyTasks => {
                let me = self.me();
                self.es.teammate_tasks.with_all(|v| {
                    v.iter()
                        .filter(|t| t.teammate_id == me)
                        .map(|t| {
                            (
                                t.task_id.clone(),
                                (
                                    idx(&t.teammate_task_section_id),
                                    OrderKey::new(t.position, &t.created_at),
                                ),
                            )
                        })
                        .collect()
                })
            }
            TaskScope::Project(pid) => self.es.project_tasks.with_all(|v| {
                v.iter()
                    .filter(|t| t.project_id == pid)
                    .map(|t| {
                        (
                            t.task_id.clone(),
                            (
                                idx(&t.project_task_section_id),
                                OrderKey::new(t.position, &t.created_at),
                            ),
                        )
                    })
                    .collect()
            }),
        }
    }

    pub fn section_of_task(&self, task_id: &str) -> Option<String> {
        self.scope_rows()
            .into_iter()
            .find(|(t, _)| t.id == task_id)
            .map(|(_, s)| s)
    }

    /// `filterTasks` by the completed status and the custom field filters.
    pub fn passes_filter(&self, t: &Task) -> bool {
        if !self.passes_field_filters(&t.id) {
            return false;
        }
        let code = self.completed_code();
        let days = || dates::days_since(&t.completed_at);
        match code.as_str() {
            completed::INCOMPLETE => !t.completed,
            completed::COMPLETED => t.completed,
            completed::TODAY => t.completed && days().is_some_and(|d| d == 0),
            completed::YESTERDAY => t.completed && days().is_some_and(|d| d <= 1),
            completed::WEEK1 => t.completed && days().is_some_and(|d| d <= 7),
            completed::WEEKS2 => t.completed && days().is_some_and(|d| d <= 14),
            completed::WEEKS3 => t.completed && days().is_some_and(|d| d <= 21),
            _ => true,
        }
    }

    /// The manual order: section, then `position` of the task's row. Tracked.
    fn sort_manual(&self, tasks: &mut [Task]) {
        let keys = self.placements();
        let key = |t: &Task| {
            keys.get(&t.id)
                .copied()
                .unwrap_or((usize::MAX, OrderKey::new(None, &t.created_at)))
        };
        tasks.sort_by(|a, b| {
            let (sa, ka) = key(a);
            let (sb, kb) = key(b);
            sa.cmp(&sb)
                .then_with(|| ka.order(&kb))
                .then_with(|| sort_created(&a.created_at, &b.created_at))
        });
    }

    /// Sort tasks: the manual order (section, then `position`), then the sort
    /// status (stable, so ties keep it).
    pub fn sort_tasks(&self, tasks: &mut [Task]) {
        self.sort_manual(tasks);
        let code = self.sort_code();
        match code.as_str() {
            sort::DUE_DATE => {
                tasks.sort_by(
                    |a, b| match (a.due_date.is_empty(), b.due_date.is_empty()) {
                        (true, true) => std::cmp::Ordering::Equal,
                        (true, false) => std::cmp::Ordering::Greater,
                        (false, true) => std::cmp::Ordering::Less,
                        _ => sort_created(&a.due_date, &b.due_date),
                    },
                )
            }
            sort::LIKES => {
                let likes = self.es.task_likes.all();
                let n = |id: &str| likes.iter().filter(|l| l.task_id == id).count();
                tasks.sort_by_key(|t| std::cmp::Reverse(n(&t.id)));
            }
            sort::ALPHABETICAL => tasks.sort_by_key(|t| t.name.to_lowercase()),
            sort::ASSIGNEE => {
                let name = |t: &Task| {
                    if t.assignee_id.is_empty() {
                        None
                    } else {
                        Some(teammate_name(&self.g, &self.es, &t.assignee_id))
                    }
                };
                tasks.sort_by(|a, b| match (name(a), name(b)) {
                    (None, None) => std::cmp::Ordering::Equal,
                    (None, _) => std::cmp::Ordering::Greater,
                    (_, None) => std::cmp::Ordering::Less,
                    (Some(x), Some(y)) => x.cmp(&y),
                });
            }
            sort::PRIORITY => {
                let rank = |t: &Task| {
                    if t.task_priority_id.is_empty() {
                        9
                    } else {
                        self.es
                            .task_priorities
                            .with(&t.task_priority_id, |p| p.map(|p| priority_rank(&p.name)))
                            .unwrap_or(9)
                    }
                };
                tasks.sort_by_key(rank);
            }
            _ => {}
        }
        self.sort_by_field(tasks);
    }

    /// Visible task ids of a section. In the list
    /// sorted by due date, a section holds only the tasks without a due date.
    pub fn task_ids_in_section(&self, section_id: &str) -> Vec<String> {
        let mut tasks: Vec<Task> = self
            .scope_rows()
            .into_iter()
            .filter(|(t, s)| s == section_id && (t.task_parent_id.is_empty() || self.is_my_tasks()))
            .map(|(t, _)| t)
            .filter(|t| self.passes_filter(t) || t.is_new)
            .collect();
        if self.kind == ViewKind::List && self.is_sorted(sort::DUE_DATE) {
            tasks.retain(|t| t.due_date.is_empty());
        }
        self.sort_tasks(&mut tasks);
        tasks.into_iter().map(|t| t.id).collect()
    }

    /// All visible tasks, sorted; the due-date list shows only dated tasks.
    pub fn flat_task_ids(&self) -> Vec<String> {
        let mut tasks: Vec<Task> = self
            .scope_rows()
            .into_iter()
            .map(|(t, _)| t)
            .filter(|t| self.passes_filter(t) || t.is_new)
            .collect();
        self.sort_tasks(&mut tasks);
        if self.kind == ViewKind::List && self.is_sorted(sort::DUE_DATE) {
            tasks.retain(|t| !t.due_date.is_empty());
        }
        tasks.into_iter().map(|t| t.id).collect()
    }

    /// Sections shown in the list for the current sort (`taskSectionIdsState`).
    pub fn list_section_ids(&self) -> Vec<String> {
        let ids = self.section_ids();
        if self.kind != ViewKind::List {
            return ids;
        }
        match self.sort_code().as_str() {
            sort::LIKES | sort::ALPHABETICAL => Vec::new(),
            sort::DUE_DATE => {
                let any_undated = self.scope_rows().iter().any(|(t, _)| t.due_date.is_empty());
                if any_undated { ids } else { Vec::new() }
            }
            _ => ids,
        }
    }

    /// Project ids with My Tasks tasks (sort by project), in the sidebar's order.
    pub fn my_task_project_ids(&self) -> Vec<String> {
        let task_ids: HashSet<String> = self.scope_rows().into_iter().map(|(t, _)| t.id).collect();
        let used: HashSet<String> = self
            .es
            .project_tasks
            .all()
            .into_iter()
            .filter(|p| task_ids.contains(&p.task_id))
            .map(|p| p.project_id)
            .collect();
        self.g
            .projects
            .ids()
            .into_iter()
            .filter(|p| used.contains(p))
            .collect()
    }

    pub fn task_ids_by_project(&self, project_id: Option<&str>) -> Vec<String> {
        let pts = self.es.project_tasks.all();
        let mut tasks: Vec<Task> = self
            .scope_rows()
            .into_iter()
            .map(|(t, _)| t)
            .filter(|t| match project_id {
                Some(p) => pts.iter().any(|x| x.task_id == t.id && x.project_id == p),
                None => !pts.iter().any(|x| x.task_id == t.id),
            })
            .filter(|t| self.passes_filter(t) || t.is_new)
            .collect();
        self.sort_tasks(&mut tasks);
        tasks.into_iter().map(|t| t.id).collect()
    }

    /// Tasks due on `date` (calendar), ignoring the completed filter.
    pub fn task_ids_due_on(&self, date: chrono::NaiveDate) -> Vec<String> {
        let mut tasks: Vec<Task> = self
            .scope_rows()
            .into_iter()
            .map(|(t, _)| t)
            .filter(|t| dates::local_date(&t.due_date) == Some(date))
            .collect();
        self.sort_manual(&mut tasks);
        tasks.into_iter().map(|t| t.id).collect()
    }

    /// Task counts of a section: (completed, incomplete).
    pub fn section_task_counts(&self, section_id: &str) -> (usize, usize) {
        let rows = self.scope_rows();
        let in_section = rows.iter().filter(|(_, s)| s == section_id);
        let done = in_section.clone().filter(|(t, _)| t.completed).count();
        let total = in_section.count();
        (done, total - done)
    }

    // ------------------------------------------------------------------ manual order

    /// Put `task_id` at `index` of the visible tasks of `section_id` (moving it
    /// there if needed): an optimistic local move, then `moveTeammateTask` /
    /// `moveProjectTask` relative to its new visible neighbour.
    pub fn move_task_to(&self, task_id: &str, section_id: &str, index: usize) {
        let from = untrack(|| self.section_of_task(task_id));
        let ids = untrack(|| self.task_ids_in_section(section_id));
        let others: Vec<String> = ids.iter().filter(|i| *i != task_id).cloned().collect();
        let index = index.min(others.len());
        if from.as_deref() == Some(section_id)
            && ids.iter().position(|i| i == task_id) == Some(index)
        {
            return;
        }
        let (after, before) = neighbours(&others, index);
        match untrack(|| self.scope.get()) {
            TaskScope::MyTasks => self
                .cmd
                .place_teammate_task(task_id, section_id, after, before),
            TaskScope::Project(pid) => self
                .cmd
                .place_project_task(&pid, task_id, section_id, after, before),
        }
    }

    /// Put section `section_id` at `index` of the scope's sections.
    pub fn move_section_to(&self, section_id: &str, index: usize) {
        let sections = untrack(|| self.sections());
        let Some(cur) = sections.iter().position(|s| s.id == section_id) else {
            return;
        };
        if is_temp(section_id) {
            return;
        }
        let others: Vec<&SectionInfo> = sections.iter().filter(|s| s.id != section_id).collect();
        let index = index.min(others.len());
        if cur == index {
            return;
        }
        let positions: Vec<Option<f64>> = others.iter().map(|s| s.position).collect();
        let position = local_position(&positions, index);
        let ids: Vec<String> = others.iter().map(|s| s.id.clone()).collect();
        let (after, before) = neighbours(&ids, index);
        let es = self.es;
        let input = json!({ "input": {
            "id": section_id, "afterId": after, "beforeId": before,
            "workspaceId": self.workspace_id(), "requestId": self.cmd.request_id(),
        } });
        match untrack(|| self.scope.get()) {
            TaskScope::MyTasks => {
                let Some(prev) = untrack(|| es.teammate_task_sections.get(section_id)) else {
                    return;
                };
                es.teammate_task_sections
                    .update(section_id, |s| s.position = Some(position));
                #[derive(Deserialize)]
                #[serde(rename_all = "camelCase")]
                struct D {
                    move_teammate_task_section: Vec<TeammateTaskSectionRes>,
                }
                run::<D>(
                    self.cmd.toasts,
                    "Couldn't move the section",
                    q::MOVE_TEAMMATE_TASK_SECTION,
                    input,
                    move |d| {
                        for s in d.move_teammate_task_section {
                            es.teammate_task_sections
                                .update(&s.id, |x| x.position = s.position);
                        }
                    },
                    move || es.teammate_task_sections.upsert(prev),
                );
            }
            TaskScope::Project(_) => {
                let Some(prev) = untrack(|| es.project_task_sections.get(section_id)) else {
                    return;
                };
                es.project_task_sections
                    .update(section_id, |s| s.position = Some(position));
                #[derive(Deserialize)]
                #[serde(rename_all = "camelCase")]
                struct D {
                    move_project_task_section: Vec<ProjectTaskSectionRes>,
                }
                run::<D>(
                    self.cmd.toasts,
                    "Couldn't move the section",
                    q::MOVE_PROJECT_TASK_SECTION,
                    input,
                    move |d| {
                        for s in d.move_project_task_section {
                            es.project_task_sections
                                .update(&s.id, |x| x.position = s.position);
                        }
                    },
                    move || es.project_task_sections.upsert(prev),
                );
            }
        }
    }

    // ------------------------------------------------------------------ task commands

    pub fn add_task(&self, section_id: &str) -> String {
        self.add_task_due(section_id, None)
    }

    pub fn add_task_due(&self, section_id: &str, due: Option<chrono::NaiveDate>) -> String {
        let scope = match untrack(|| self.scope.get()) {
            TaskScope::MyTasks => AddTaskScope::MyTasks {
                section_id: section_id.to_owned(),
            },
            TaskScope::Project(pid) => AddTaskScope::Project {
                project_id: pid,
                section_id: section_id.to_owned(),
            },
        };
        self.cmd.add_task(scope, due)
    }

    /// `setTaskSectionId` (move tasks between sections).
    pub fn set_task_section(&self, task_id: &str, section_id: &str) {
        match untrack(|| self.scope.get()) {
            TaskScope::MyTasks => self.cmd.move_teammate_task(task_id, section_id.to_owned()),
            TaskScope::Project(pid) => {
                self.cmd
                    .move_project_task(&pid, task_id, section_id.to_owned())
            }
        }
    }

    /// Delete with the "was deleted · Undo" toast.
    pub fn delete_task_with_undo(&self, task_id: &str) {
        let name = untrack(|| self.es.tasks.get(task_id).map(|t| t.name)).unwrap_or_default();
        let ctx = *self;
        let id = task_id.to_owned();
        self.cmd.delete_task(task_id, move || {
            let id2 = id.clone();
            ctx.undo
                .show(format!("{name} was deleted"), "Undo", move || {
                    ctx.cmd.undelete_task(&id2)
                });
        });
    }

    // ------------------------------------------------------------------ section commands

    /// `addTaskSection`: an optimistic section with its name input open.
    pub fn add_section(&self) {
        let ctx = *self;
        let es = self.es;
        let tmp = temp_id("section");
        let now = dates::now_rfc3339();
        ctx.new_sections.update(|s| {
            s.insert(tmp.clone());
        });
        let rid = self.cmd.request_id();
        let ws = self.workspace_id();
        match untrack(|| self.scope.get()) {
            TaskScope::MyTasks => {
                let me = self.me();
                es.teammate_task_sections.upsert(TeammateTaskSection {
                    id: tmp.clone(),
                    teammate_id: me.clone(),
                    workspace_id: ws.clone(),
                    name: String::new(),
                    created_at: now.clone(),
                    updated_at: now,
                    ..Default::default()
                });
                #[derive(Deserialize)]
                #[serde(rename_all = "camelCase")]
                struct D {
                    create_teammate_task_section: TeammateTaskSectionRes,
                }
                let t2 = tmp.clone();
                run::<D>(
                    ctx.cmd.toasts,
                    "Couldn't add the section",
                    q::CREATE_TEAMMATE_TASK_SECTION,
                    json!({ "input": { "teammateId": me, "workspaceId": ws, "requestId": rid } }),
                    move |d| {
                        ctx.replace_temp_section(
                            &t2,
                            d.create_teammate_task_section.id.clone(),
                            |es| {
                                normalize_teammate_sections(
                                    &es,
                                    vec![d.create_teammate_task_section],
                                )
                            },
                        )
                    },
                    move || es.teammate_task_sections.remove(&tmp),
                );
            }
            TaskScope::Project(pid) => {
                es.project_task_sections.upsert(ProjectTaskSection {
                    id: tmp.clone(),
                    project_id: pid.clone(),
                    name: String::new(),
                    created_at: now.clone(),
                    updated_at: now,
                    position: None,
                });
                #[derive(Deserialize)]
                #[serde(rename_all = "camelCase")]
                struct D {
                    create_project_task_section: ProjectTaskSectionRes,
                }
                let t2 = tmp.clone();
                run::<D>(
                    ctx.cmd.toasts,
                    "Couldn't add the section",
                    q::CREATE_PROJECT_TASK_SECTION,
                    json!({ "input": { "projectId": pid, "workspaceId": ws, "requestId": rid } }),
                    move |d| {
                        ctx.replace_temp_section(
                            &t2,
                            d.create_project_task_section.id.clone(),
                            |es| {
                                normalize_project_sections(&es, vec![d.create_project_task_section])
                            },
                        )
                    },
                    move || es.project_task_sections.remove(&tmp),
                );
            }
        }
    }

    fn replace_temp_section(&self, tmp: &str, id: String, insert: impl FnOnce(EntityState)) {
        // A name typed while creating is kept and saved.
        let typed = untrack(|| self.section(tmp))
            .map(|s| s.name)
            .unwrap_or_default();
        let still_editing = self.new_sections.with_untracked(|s| s.contains(tmp));
        self.es.teammate_task_sections.remove(tmp);
        self.es.project_task_sections.remove(tmp);
        insert(self.es);
        self.new_sections.update(|s| {
            s.remove(tmp);
            if still_editing {
                s.insert(id.clone());
            }
        });
        if !typed.is_empty() {
            self.rename_section(&id, typed);
        }
    }

    /// `setSectionName` (empty → "Untitled Section").
    pub fn rename_section(&self, id: &str, name: String) {
        self.new_sections.update(|s| {
            s.remove(id);
        });
        let Some(prev) = untrack(|| self.section(id)) else {
            return;
        };
        if !prev.name.is_empty() && !name.is_empty() && prev.name == name {
            return;
        }
        let name = if name.is_empty() {
            DEFAULT_SECTION_NAME.to_owned()
        } else {
            name
        };
        let rid = self.cmd.request_id();
        let ws = self.workspace_id();
        if is_temp(id) {
            self.es
                .teammate_task_sections
                .update(id, |s| s.name = name.clone());
            self.es.project_task_sections.update(id, |s| s.name = name);
            return;
        }
        let n = name.clone();
        match untrack(|| self.scope.get()) {
            TaskScope::MyTasks => self.es.teammate_task_sections.optimistic_update(
                id,
                move |s| s.name = n,
                {
                    let input = json!({ "input": { "id": id, "name": name, "workspaceId": ws, "requestId": rid } });
                    async move { gql::<Value>(q::UPDATE_TEAMMATE_TASK_SECTION, input).await.map(|_| ()) }
                },
                "Couldn't rename the section",
            ),
            TaskScope::Project(pid) => self.es.project_task_sections.optimistic_update(
                id,
                move |s| s.name = n,
                {
                    let input = json!({ "input": { "id": id, "name": name, "projectId": pid, "workspaceId": ws, "requestId": rid } });
                    async move { gql::<Value>(q::UPDATE_PROJECT_TASK_SECTION, input).await.map(|_| ()) }
                },
                "Couldn't rename the section",
            ),
        }
    }

    /// Whether a section can be deleted, and why not.
    pub fn can_delete_section(&self, id: &str) -> (bool, &'static str) {
        if self.is_my_tasks() {
            let assigned = self.section(id).is_some_and(|s| s.assigned);
            (
                !assigned,
                "This section can't be deleted because new tasks assigned to you appear here.",
            )
        } else {
            (
                self.sections().len() > 1,
                "This section can't be deleted because new tasks appear here.",
            )
        }
    }

    pub fn section_has_tasks(&self, id: &str) -> bool {
        self.scope_rows().iter().any(|(_, s)| s == id)
    }

    /// "Delete section": opens the dialog when it has tasks, else deletes it.
    pub fn request_delete_section(&self, id: &str) {
        if untrack(|| self.section_has_tasks(id)) {
            self.delete_modal.set(Some(id.to_owned()));
            return;
        }
        let es = self.es;
        let rid = self.cmd.request_id();
        let ws = self.workspace_id();
        match untrack(|| self.scope.get()) {
            TaskScope::MyTasks => {
                let Some(prev) = es.teammate_task_sections.with(id, |s| s.cloned()) else {
                    return;
                };
                es.teammate_task_sections.remove(id);
                run::<Value>(
                    self.cmd.toasts,
                    "Couldn't delete the section",
                    q::DELETE_TEAMMATE_TASK_SECTION,
                    json!({ "input": { "id": id, "workspaceId": ws, "requestId": rid } }),
                    |_| {},
                    move || es.teammate_task_sections.upsert(prev),
                );
            }
            TaskScope::Project(_) => {
                let Some(prev) = es.project_task_sections.with(id, |s| s.cloned()) else {
                    return;
                };
                es.project_task_sections.remove(id);
                run::<Value>(
                    self.cmd.toasts,
                    "Couldn't delete the section",
                    q::DELETE_PROJECT_TASK_SECTION,
                    json!({ "input": { "id": id, "workspaceId": ws, "requestId": rid } }),
                    |_| {},
                    move || es.project_task_sections.upsert(prev),
                );
            }
        }
    }

    /// "Delete this section and keep its tasks" (+ Undo).
    pub fn delete_section_keep_tasks(&self, id: &str) {
        let ctx = *self;
        let es = self.es;
        let rid = self.cmd.request_id();
        let ws = self.workspace_id();
        let toasts = self.cmd.toasts;
        match untrack(|| self.scope.get()) {
            TaskScope::MyTasks => {
                let Some(prev) = es.teammate_task_sections.with(id, |s| s.cloned()) else {
                    return;
                };
                let rows: Vec<TeammateTask> = es.teammate_tasks.with_all(|v| {
                    v.iter()
                        .filter(|t| t.teammate_task_section_id == id)
                        .cloned()
                        .collect()
                });
                es.teammate_task_sections.remove(id);
                #[derive(Deserialize)]
                #[serde(rename_all = "camelCase")]
                struct D {
                    delete_teammate_task_section_and_keep_tasks: P,
                }
                #[derive(Deserialize)]
                #[serde(rename_all = "camelCase")]
                struct P {
                    teammate_task_ids: Vec<String>,
                    teammate_task_section: TeammateTaskSectionRes,
                    kept_teammate_task_section: IdOnly,
                }
                let p2 = prev.clone();
                run::<D>(
                    toasts,
                    "Couldn't delete the section",
                    q::DELETE_TEAMMATE_TASK_SECTION_AND_KEEP_TASKS,
                    json!({ "input": { "id": id, "workspaceId": ws, "requestId": rid } }),
                    move |d| {
                        let p = d.delete_teammate_task_section_and_keep_tasks;
                        let ids: Vec<String> = rows.iter().map(|r| r.id.clone()).collect();
                        move_teammate_tasks(&es, &ids, &p.kept_teammate_task_section.id);
                        let s = p.teammate_task_section;
                        let kept_ids = p.teammate_task_ids;
                        ctx.undo.show(format!("{} was deleted and its tasks are being moved.", p2.name), "Undo", move || {
                            #[derive(Deserialize)]
                            #[serde(rename_all = "camelCase")]
                            struct U {
                                undelete_teammate_task_section_and_keep_tasks: TtsUndeleteKeepPayload,
                            }
                            run::<U>(
                                toasts,
                                "Couldn't restore the section",
                                q::UNDELETE_TEAMMATE_TASK_SECTION_AND_KEEP_TASKS,
                                json!({ "input": {
                                    "name": s.name, "teammateId": s.teammate_id, "workspaceId": s.workspace_id.clone().unwrap_or_default(),
                                    "createdAt": s.created_at, "updatedAt": s.updated_at, "keptTeammateTaskIds": kept_ids,
                                    "requestId": rid,
                                } }),
                                move |u| {
                                    let p = u.undelete_teammate_task_section_and_keep_tasks;
                                    let sid = p.teammate_task_section.id.clone();
                                    normalize_teammate_sections(&es, vec![p.teammate_task_section]);
                                    move_teammate_tasks(&es, &p.teammate_task_ids, &sid);
                                },
                                || {},
                            );
                        });
                    },
                    move || es.teammate_task_sections.upsert(prev),
                );
            }
            TaskScope::Project(pid) => {
                let Some(prev) = es.project_task_sections.with(id, |s| s.cloned()) else {
                    return;
                };
                let rows: Vec<ProjectTask> = es.project_tasks.with_all(|v| {
                    v.iter()
                        .filter(|t| t.project_task_section_id == id)
                        .cloned()
                        .collect()
                });
                es.project_task_sections.remove(id);
                #[derive(Deserialize)]
                #[serde(rename_all = "camelCase")]
                struct D {
                    delete_project_task_section_and_keep_tasks: P,
                }
                #[derive(Deserialize)]
                #[serde(rename_all = "camelCase")]
                struct P {
                    project_task_ids: Vec<String>,
                    project_task_section: ProjectTaskSectionRes,
                    kept_project_task_section: IdOnly,
                }
                let p2 = prev.clone();
                run::<D>(
                    toasts,
                    "Couldn't delete the section",
                    q::DELETE_PROJECT_TASK_SECTION_AND_KEEP_TASKS,
                    json!({ "input": { "id": id, "workspaceId": ws, "requestId": rid } }),
                    move |d| {
                        let p = d.delete_project_task_section_and_keep_tasks;
                        let ids: Vec<String> = rows.iter().map(|r| r.id.clone()).collect();
                        move_project_tasks(&es, &ids, &p.kept_project_task_section.id);
                        let s = p.project_task_section;
                        let kept_ids = p.project_task_ids;
                        ctx.undo.show(format!("{} was deleted and its tasks are being moved.", p2.name), "Undo", move || {
                            #[derive(Deserialize)]
                            #[serde(rename_all = "camelCase")]
                            struct U {
                                undelete_project_task_section_and_keep_tasks: PtsUndeleteKeepPayload,
                            }
                            run::<U>(
                                toasts,
                                "Couldn't restore the section",
                                q::UNDELETE_PROJECT_TASK_SECTION_AND_KEEP_TASKS,
                                json!({ "input": {
                                    "name": s.name, "projectId": pid, "workspaceId": ws,
                                    "createdAt": s.created_at, "updatedAt": s.updated_at, "keptProjectTaskIds": kept_ids,
                                    "requestId": rid,
                                } }),
                                move |u| {
                                    let p = u.undelete_project_task_section_and_keep_tasks;
                                    let sid = p.project_task_section.id.clone();
                                    normalize_project_sections(&es, vec![p.project_task_section]);
                                    move_project_tasks(&es, &p.project_task_ids, &sid);
                                },
                                || {},
                            );
                        });
                    },
                    move || es.project_task_sections.upsert(prev),
                );
            }
        }
    }

    /// "Delete this section and delete its tasks" (+ Undo).
    pub fn delete_section_delete_tasks(&self, id: &str) {
        let ctx = *self;
        let es = self.es;
        let rid = self.cmd.request_id();
        let ws = self.workspace_id();
        let toasts = self.cmd.toasts;
        match untrack(|| self.scope.get()) {
            TaskScope::MyTasks => {
                let Some(prev) = es.teammate_task_sections.with(id, |s| s.cloned()) else {
                    return;
                };
                let rows: Vec<TeammateTask> = es.teammate_tasks.with_all(|v| {
                    v.iter()
                        .filter(|t| t.teammate_task_section_id == id)
                        .cloned()
                        .collect()
                });
                es.teammate_task_sections.remove(id);
                for r in &rows {
                    es.teammate_tasks.remove(&r.id);
                }
                #[derive(Deserialize)]
                #[serde(rename_all = "camelCase")]
                struct D {
                    delete_teammate_task_section_and_delete_tasks: P,
                }
                #[derive(Deserialize)]
                #[serde(rename_all = "camelCase")]
                struct P {
                    teammate_task_ids: Vec<String>,
                    teammate_task_section: TeammateTaskSectionRes,
                    task_ids: Vec<String>,
                }
                let p2 = prev.clone();
                let rows2 = rows.clone();
                run::<D>(
                    toasts,
                    "Couldn't delete the section",
                    q::DELETE_TEAMMATE_TASK_SECTION_AND_DELETE_TASKS,
                    json!({ "input": { "id": id, "workspaceId": ws, "requestId": rid } }),
                    move |d| {
                        let p = d.delete_teammate_task_section_and_delete_tasks;
                        let s = p.teammate_task_section;
                        let (tt_ids, task_ids) = (p.teammate_task_ids, p.task_ids);
                        ctx.undo.show(format!("{} was deleted and its tasks are being deleted.", p2.name), "Undo", move || {
                            #[derive(Deserialize)]
                            #[serde(rename_all = "camelCase")]
                            struct U {
                                undelete_teammate_task_section_and_delete_tasks: TtsUndeleteDeletePayload,
                            }
                            run::<U>(
                                toasts,
                                "Couldn't restore the section",
                                q::UNDELETE_TEAMMATE_TASK_SECTION_AND_DELETE_TASKS,
                                json!({ "input": {
                                    "name": s.name, "teammateId": s.teammate_id, "workspaceId": s.workspace_id.clone().unwrap_or_default(),
                                    "createdAt": s.created_at, "updatedAt": s.updated_at,
                                    "deletedTeammateTaskIds": tt_ids, "deletedTaskIds": task_ids, "requestId": rid,
                                } }),
                                move |u| {
                                    normalize_teammate_sections(&es, vec![u.undelete_teammate_task_section_and_delete_tasks.teammate_task_section])
                                },
                                || {},
                            );
                        });
                    },
                    move || {
                        es.teammate_task_sections.upsert(prev);
                        es.teammate_tasks.upsert_many(rows2);
                    },
                );
            }
            TaskScope::Project(pid) => {
                let Some(prev) = es.project_task_sections.with(id, |s| s.cloned()) else {
                    return;
                };
                let rows: Vec<ProjectTask> = es.project_tasks.with_all(|v| {
                    v.iter()
                        .filter(|t| t.project_task_section_id == id)
                        .cloned()
                        .collect()
                });
                es.project_task_sections.remove(id);
                for r in &rows {
                    es.project_tasks.remove(&r.id);
                }
                #[derive(Deserialize)]
                #[serde(rename_all = "camelCase")]
                struct D {
                    delete_project_task_section_and_delete_tasks: P,
                }
                #[derive(Deserialize)]
                #[serde(rename_all = "camelCase")]
                struct P {
                    project_task_ids: Vec<String>,
                    project_task_section: ProjectTaskSectionRes,
                    task_ids: Vec<String>,
                }
                let p2 = prev.clone();
                let rows2 = rows.clone();
                run::<D>(
                    toasts,
                    "Couldn't delete the section",
                    q::DELETE_PROJECT_TASK_SECTION_AND_DELETE_TASKS,
                    json!({ "input": { "id": id, "workspaceId": ws, "requestId": rid } }),
                    move |d| {
                        let p = d.delete_project_task_section_and_delete_tasks;
                        let s = p.project_task_section;
                        let (pt_ids, task_ids) = (p.project_task_ids, p.task_ids);
                        ctx.undo.show(format!("{} was deleted and its tasks are being deleted.", p2.name), "Undo", move || {
                            #[derive(Deserialize)]
                            #[serde(rename_all = "camelCase")]
                            struct U {
                                undelete_project_task_section_and_delete_tasks: PtsUndeleteDeletePayload,
                            }
                            run::<U>(
                                toasts,
                                "Couldn't restore the section",
                                q::UNDELETE_PROJECT_TASK_SECTION_AND_DELETE_TASKS,
                                json!({ "input": {
                                    "name": s.name, "projectId": pid, "workspaceId": ws,
                                    "createdAt": s.created_at, "updatedAt": s.updated_at,
                                    "deletedProjectTaskIds": pt_ids, "deletedTaskIds": task_ids, "requestId": rid,
                                } }),
                                move |u| {
                                    normalize_project_sections(&es, vec![u.undelete_project_task_section_and_delete_tasks.project_task_section])
                                },
                                || {},
                            );
                        });
                    },
                    move || {
                        es.project_task_sections.upsert(prev);
                        es.project_tasks.upsert_many(rows2);
                    },
                );
            }
        }
    }

    // ------------------------------------------------------------------ columns

    /// Visible columns in order (custom field columns included). Tracked.
    pub fn visible_columns(&self) -> Vec<ColumnRes> {
        self.merged_columns()
            .into_iter()
            .filter(|c| !c.disabled)
            // Custom field columns stay hidden while the Fields bundle is off.
            .filter(|c| {
                c.task_column.kind != "CUSTOM"
                    || crate::features::onboarding::has_bundle(
                        planio_core::models::features::Bundle::Fields,
                    )
            })
            .collect()
    }

    /// Every column (customize drawer), ordered.
    pub fn all_columns(&self) -> Vec<ColumnRes> {
        self.merged_columns()
    }

    pub fn column(&self, id: &str) -> Option<ColumnRes> {
        self.merged_columns().into_iter().find(|c| c.id == id)
    }

    fn save_column(&self, id: &str, input: Value) {
        let mut input = input;
        input["id"] = json!(id);
        input["requestId"] = json!(self.cmd.request_id());
        let doc = if untrack(|| self.is_my_tasks()) {
            q::UPDATE_TEAMMATE_TASK_COLUMN
        } else {
            q::UPDATE_PROJECT_TASK_COLUMN
        };
        let cols = self.columns;
        let snapshot = cols.get_untracked();
        run::<Value>(
            self.cmd.toasts,
            "Couldn't save the column",
            doc,
            json!({ "input": input }),
            |_| {},
            move || cols.set(snapshot),
        );
    }

    pub fn set_column_width(&self, id: &str, width: String) {
        if self.column_override(id, |c| c.width = width.clone()) {
            return;
        }
        if let Some(fid) = super::fields_ctx::field_column(id) {
            self.fx.update_column(
                &untrack(|| self.scope_key()),
                fid,
                crate::features::fields::ColumnPatch {
                    width: Some(width),
                    ..Default::default()
                },
            );
            return;
        }
        let w = width.clone();
        self.columns.update(|c| {
            if let Some(x) = c.iter_mut().find(|x| x.id == id) {
                x.width = w;
            }
        });
        self.save_column(id, json!({ "width": width }));
    }

    pub fn set_column_disabled(&self, id: &str, disabled: bool) {
        if self.column_override(id, |c| c.visible = !disabled) {
            return;
        }
        if let Some(fid) = super::fields_ctx::field_column(id) {
            self.fx.update_column(
                &untrack(|| self.scope_key()),
                fid,
                crate::features::fields::ColumnPatch {
                    visible: Some(!disabled),
                    ..Default::default()
                },
            );
            return;
        }
        self.columns.update(|c| {
            if let Some(x) = c.iter_mut().find(|x| x.id == id) {
                x.disabled = disabled;
            }
        });
        self.save_column(id, json!({ "disabled": disabled }));
    }

    /// `setTaskColumnOrder`: order = position in `ids` (custom field
    /// columns share the order space).
    pub fn set_column_order(&self, ids: Vec<String>) {
        if self.view_columns.with_untracked(Option::is_some) {
            for (i, id) in ids.iter().enumerate() {
                self.column_override(id, |c| c.order = i as i32);
            }
            return;
        }
        let merged = untrack(|| self.merged_columns());
        for (i, id) in ids.iter().enumerate() {
            if let Some(fid) = super::fields_ctx::field_column(id)
                && merged.iter().any(|c| &c.id == id && c.order != i as i64)
            {
                self.fx.update_column(
                    &untrack(|| self.scope_key()),
                    fid,
                    crate::features::fields::ColumnPatch {
                        order: Some(i as i64),
                        ..Default::default()
                    },
                );
            }
        }
        let has_fields = ids
            .iter()
            .any(|id| super::fields_ctx::field_column(id).is_some());
        let snapshot = self.columns.get_untracked();
        // Built-in columns keep their index in the whole list as `order`.
        let changed: Vec<(String, i64)> = ids
            .iter()
            .enumerate()
            .filter(|(i, id)| {
                snapshot
                    .iter()
                    .any(|c| &c.id == *id && c.order != *i as i64)
            })
            .map(|(i, id)| (id.clone(), i as i64))
            .collect();
        if changed.is_empty() {
            return;
        }
        self.columns.update(|c| {
            for (id, order) in &changed {
                if let Some(x) = c.iter_mut().find(|x| &x.id == id) {
                    x.order = *order;
                }
            }
        });
        let cols = self.columns;
        if untrack(|| self.is_my_tasks()) && !has_fields {
            run::<Value>(
                self.cmd.toasts,
                "Couldn't reorder the columns",
                q::UPDATE_TEAMMATE_TASK_COLUMN_ORDER,
                json!({ "input": { "ids": ids } }),
                |_| {},
                move || cols.set(snapshot),
            );
        } else {
            for (id, order) in changed {
                self.save_column(&id, json!({ "order": order }));
            }
        }
    }

    /// Move a visible column left/right (header "Move left/right").
    pub fn move_column(&self, id: &str, delta: i64) {
        let mut ids: Vec<String> = untrack(|| self.all_columns())
            .into_iter()
            .map(|c| c.id)
            .collect();
        let visible: Vec<String> = untrack(|| self.visible_columns())
            .into_iter()
            .map(|c| c.id)
            .collect();
        let Some(vi) = visible.iter().position(|x| x == id) else {
            return;
        };
        let target = vi as i64 + delta;
        if target < 1 || target as usize >= visible.len() {
            return;
        }
        let other = visible[target as usize].clone();
        let a = ids.iter().position(|x| x == id).unwrap_or(0);
        let b = ids.iter().position(|x| *x == other).unwrap_or(0);
        ids.swap(a, b);
        self.set_column_order(ids);
    }

    /// Navigate to the task detail route of this scope.
    pub fn task_path(&self, task_id: &str) -> String {
        match untrack(|| self.scope.get()) {
            TaskScope::MyTasks => format!("/my_tasks/task/{task_id}"),
            TaskScope::Project(pid) => format!("/projects/{pid}/task/{task_id}"),
        }
    }
}

#[derive(Deserialize, Default)]
struct IdOnly {
    #[serde(default)]
    id: String,
}

pub fn use_view() -> ViewCtx {
    expect_context::<ViewCtx>()
}

fn sort_created(a: &str, b: &str) -> std::cmp::Ordering {
    match (a.is_empty(), b.is_empty()) {
        (true, true) => std::cmp::Ordering::Equal,
        (true, false) => std::cmp::Ordering::Greater,
        (false, true) => std::cmp::Ordering::Less,
        _ => {
            let pa = crate::state::entities::parse_time(a);
            let pb = crate::state::entities::parse_time(b);
            match (pa, pb) {
                (Some(x), Some(y)) => x.cmp(&y),
                _ => a.cmp(b),
            }
        }
    }
}

/// `(afterId, beforeId)` for an item put at `index` of `others` (the list
/// without it): the row before it, or the first row when it goes on top.
pub fn neighbours(others: &[String], index: usize) -> (Option<String>, Option<String>) {
    if index > 0 {
        (others.get(index - 1).cloned(), None)
    } else {
        (None, others.first().cloned())
    }
}
