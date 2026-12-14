//! Custom fields, saved views and multi-select in the task views: the
//! [`ViewCtx`] side (columns, filters, sorting, grouping, the active view and
//! the selection). Components live in `features::fields`.

use std::collections::HashSet;

use leptos::prelude::*;
use leptos_router::hooks::{use_navigate, use_query_map};
use planio_core::models::fields::{
    FieldSort, FieldType, ViewColumn, ViewConfig, compare_values, filter_matches, group_keys,
};

use super::{
    TaskScope,
    ctx::{ViewCtx, ViewKind, col, sort},
};
use crate::features::{
    fields::{CurrentView, FieldDef, scope_key},
    task::model::{ColumnRes, TaskColumnInfo},
};

/// Column ids of custom field columns: `field:<field id>`.
pub fn field_column(id: &str) -> Option<&str> {
    id.strip_prefix("field:")
}

/// One group of a grouped list/board.
#[derive(Debug, Clone, PartialEq)]
pub struct FieldGroup {
    /// Option id, teammate id, `checked`, or `""` for "No value".
    pub key: String,
    pub label: String,
    /// Option color (select fields).
    pub color: Option<String>,
}

impl ViewCtx {
    /// `p:<project>` or `my:<workspace>` (tracked).
    pub fn scope_key(&self) -> String {
        let ws = self.g.workspace_id().unwrap_or_default();
        match self.scope.get() {
            TaskScope::Project(p) => scope_key(Some(&p), &ws),
            TaskScope::MyTasks => scope_key(None, &ws),
        }
    }

    /// Field definitions shown in this scope, in order (archived ones left out). Tracked.
    pub fn scope_field_defs(&self) -> Vec<FieldDef> {
        let key = self.scope_key();
        self.fx
            .scope_fields(&key)
            .into_iter()
            .filter_map(|s| self.fx.def(&s.field_id))
            .filter(|d| !d.archived)
            .collect()
    }

    /// Built-in columns plus custom field columns, with the active view's
    /// overrides, ordered. Tracked.
    pub fn merged_columns(&self) -> Vec<ColumnRes> {
        let mut v: Vec<ColumnRes> = self
            .columns
            .get()
            .into_iter()
            .filter(|c| c.task_column.kind != "CUSTOM")
            .collect();
        let key = self.scope_key();
        for s in self.fx.scope_fields(&key) {
            let Some(def) = self.fx.def(&s.field_id).filter(|d| !d.archived) else {
                continue;
            };
            v.push(ColumnRes {
                id: format!("field:{}", s.field_id),
                width: s.column_width.clone(),
                disabled: !s.column_visible,
                customizable: true,
                order: s.column_order,
                task_column_id: s.field_id.clone(),
                task_column: TaskColumnInfo {
                    id: s.field_id.clone(),
                    name: def.name.clone(),
                    kind: "CUSTOM".into(),
                },
            });
        }
        if let Some(over) = self.view_columns.get() {
            for c in v.iter_mut() {
                let k = column_key(c);
                if let Some(o) = over.iter().find(|o| o.key == k) {
                    if c.customizable {
                        c.disabled = !o.visible;
                    }
                    if !o.width.is_empty() {
                        c.width = o.width.clone();
                    }
                    c.order = o.order as i64;
                }
            }
        }
        v.sort_by_key(|c| (c.order, c.task_column.kind != col::TASK_NAME));
        v
    }

    /// Change the active view's column override (`false`: no view active).
    pub(super) fn column_override(&self, id: &str, f: impl FnOnce(&mut ViewColumn)) -> bool {
        if self.view_columns.with_untracked(Option::is_none) {
            return false;
        }
        let Some(c) = untrack(|| self.merged_columns())
            .into_iter()
            .find(|c| c.id == id)
        else {
            return true;
        };
        let k = column_key(&c);
        self.view_columns.update(|v| {
            if let Some(v) = v {
                if !v.iter().any(|x| x.key == k) {
                    v.push(ViewColumn {
                        key: k.clone(),
                        visible: !c.disabled,
                        width: c.width.clone(),
                        order: c.order as i32,
                    });
                }
                if let Some(x) = v.iter_mut().find(|x| x.key == k) {
                    f(x);
                }
            }
        });
        true
    }

    /// The custom field filters pass for a task. Tracked.
    pub fn passes_field_filters(&self, task_id: &str) -> bool {
        self.field_filters.with(|filters| {
            filters.iter().all(|f| {
                let Some(def) = self.fx.def(&f.field_id) else {
                    return true;
                };
                let v = self.fx.value(task_id, &f.field_id);
                filter_matches(def.ty(), f, v.as_ref())
            })
        })
    }

    /// Stable sort by the custom field sort, if any. Tracked.
    pub(super) fn sort_by_field(&self, tasks: &mut [crate::state::entities::Task]) {
        let Some(FieldSort { field_id, desc }) = self.field_sort.get() else {
            return;
        };
        let Some(def) = self.fx.def(&field_id) else {
            return;
        };
        let ty = def.ty();
        let rank = |o: &str| def.option(o).map(|o| o.position).unwrap_or(f64::MAX);
        let g = self.g;
        let name = |t: &str| {
            g.teammates
                .with(t, |m| m.map(|m| m.name.clone()))
                .unwrap_or_default()
        };
        let vals: std::collections::HashMap<
            String,
            Option<planio_core::models::fields::FieldValue>,
        > = tasks
            .iter()
            .map(|t| (t.id.clone(), self.fx.value(&t.id, &field_id)))
            .collect();
        tasks.sort_by(|a, b| {
            compare_values(
                ty,
                vals.get(&a.id).and_then(Option::as_ref),
                vals.get(&b.id).and_then(Option::as_ref),
                desc,
                &rank,
                &name,
            )
        });
    }

    /// The groups of the group-by field, in order, "No value" last. Tracked.
    pub fn field_groups(&self) -> Vec<FieldGroup> {
        let Some(fid) = self.group_by.get() else {
            return Vec::new();
        };
        let Some(def) = self.fx.def(&fid) else {
            return Vec::new();
        };
        let mut out: Vec<FieldGroup> = match def.ty() {
            FieldType::SingleSelect | FieldType::MultiSelect => def
                .options
                .iter()
                .filter(|o| !o.archived)
                .map(|o| FieldGroup {
                    key: o.id.clone(),
                    label: o.name.clone(),
                    color: Some(o.color.clone()),
                })
                .collect(),
            FieldType::Person => {
                let ids: HashSet<String> = self
                    .scope_rows()
                    .into_iter()
                    .filter_map(|(t, _)| self.fx.value(&t.id, &fid).and_then(|v| v.teammate_id))
                    .collect();
                let mut v: Vec<FieldGroup> = ids
                    .into_iter()
                    .map(|id| FieldGroup {
                        label: self
                            .g
                            .teammates
                            .with(&id, |m| m.map(|m| m.name.clone()))
                            .unwrap_or_default(),
                        key: id,
                        color: None,
                    })
                    .collect();
                v.sort_by_key(|g| g.label.to_lowercase());
                v
            }
            FieldType::Checkbox => vec![FieldGroup {
                key: "checked".into(),
                label: format!("{} ✓", def.name),
                color: None,
            }],
            _ => Vec::new(),
        };
        out.push(FieldGroup {
            key: String::new(),
            label: format!("No {}", def.name),
            color: None,
        });
        out
    }

    /// Visible top-level tasks of a group, sorted. Tracked.
    pub fn task_ids_in_group(&self, key: &str) -> Vec<String> {
        let Some(fid) = self.group_by.get() else {
            return Vec::new();
        };
        let Some(def) = self.fx.def(&fid) else {
            return Vec::new();
        };
        let ty = def.ty();
        let mut tasks: Vec<crate::state::entities::Task> = self
            .scope_rows()
            .into_iter()
            .map(|(t, _)| t)
            .filter(|t| t.task_parent_id.is_empty() || self.is_my_tasks())
            .filter(|t| self.passes_filter(t) || t.is_new)
            .filter(|t| {
                let keys = group_keys(ty, self.fx.value(&t.id, &fid).as_ref());
                if key.is_empty() {
                    keys.is_empty()
                } else {
                    keys.iter().any(|k| k == key)
                }
            })
            .collect();
        self.sort_tasks(&mut tasks);
        tasks.into_iter().map(|t| t.id).collect()
    }

    /// Move a task into a group: set its group-by value (board drops).
    pub fn set_task_group(&self, task_id: &str, key: &str) {
        let Some(fid) = self.group_by.get_untracked() else {
            return;
        };
        let Some(def) = self.fx.def(&fid) else {
            return;
        };
        let mut v = planio_core::models::fields::FieldValue::default();
        if !key.is_empty() {
            match def.ty() {
                FieldType::Person => v.teammate_id = Some(key.to_owned()),
                FieldType::Checkbox => v.checked = Some(true),
                _ => v.option_ids = vec![key.to_owned()],
            }
        }
        if self.fx.value(task_id, &fid) != Some(v.clone()) {
            self.fx.set_value(task_id, &fid, v);
        }
    }

    /// The tasks in on-screen order (range selection). Tracked.
    pub fn display_order(&self) -> Vec<String> {
        if self.group_by.with(Option::is_some) {
            return self
                .field_groups()
                .into_iter()
                .flat_map(|g| self.task_ids_in_group(&g.key))
                .collect();
        }
        if self.kind == ViewKind::List {
            match self.sort_code().as_str() {
                sort::LIKES | sort::ALPHABETICAL => return self.flat_task_ids(),
                sort::DUE_DATE => {
                    let mut v = self.flat_task_ids();
                    for s in self.list_section_ids() {
                        v.extend(self.task_ids_in_section(&s));
                    }
                    return v;
                }
                _ => {}
            }
        }
        self.section_ids()
            .into_iter()
            .flat_map(|s| self.task_ids_in_section(&s))
            .collect()
    }

    // ------------------------------------------------------------------ selection

    pub fn is_selected(&self, id: &str) -> bool {
        self.selection.with(|s| s.iter().any(|x| x == id))
    }

    /// Toggle one task (checkbox, Cmd/Ctrl-click).
    pub fn toggle_select(&self, id: &str) {
        self.selection.update(|s| {
            if let Some(i) = s.iter().position(|x| x == id) {
                s.remove(i);
            } else {
                s.push(id.to_owned());
            }
        });
        self.sel_anchor.set(Some(id.to_owned()));
    }

    /// Shift-click: select from the anchor to `id` in display order.
    pub fn select_range(&self, id: &str) {
        let order = untrack(|| self.display_order());
        let anchor = self.sel_anchor.get_untracked();
        let (Some(a), Some(b)) = (
            anchor.and_then(|a| order.iter().position(|x| *x == a)),
            order.iter().position(|x| x == id),
        ) else {
            self.toggle_select(id);
            return;
        };
        let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
        self.selection.update(|s| {
            for x in &order[lo..=hi] {
                if !s.contains(x) {
                    s.push(x.clone());
                }
            }
        });
    }

    /// Select these tasks (a section's "select all"), or unselect them when all are selected.
    pub fn toggle_select_all(&self, ids: Vec<String>) {
        let all = self
            .selection
            .with_untracked(|s| ids.iter().all(|i| s.contains(i)));
        self.selection.update(|s| {
            if all {
                s.retain(|x| !ids.contains(x));
            } else {
                for i in ids {
                    if !s.contains(&i) {
                        s.push(i);
                    }
                }
            }
        });
    }

    pub fn clear_selection(&self) {
        self.selection.set(Vec::new());
        self.sel_anchor.set(None);
    }

    /// Selected ids in display order.
    pub fn selected_in_order(&self) -> Vec<String> {
        let sel: HashSet<String> = self.selection.get_untracked().into_iter().collect();
        let mut v: Vec<String> = untrack(|| self.display_order())
            .into_iter()
            .filter(|i| sel.contains(i))
            .collect();
        for s in self.selection.get_untracked() {
            if !v.contains(&s) {
                v.push(s);
            }
        }
        v
    }

    // ------------------------------------------------------------------ views

    /// What the view shows now, as a saved view config. Tracked.
    pub fn current_config(&self) -> ViewConfig {
        ViewConfig {
            completed: self.completed_code(),
            sort: self.sort_code(),
            field_sort: self.field_sort.get(),
            filters: self.field_filters.get(),
            group_by: self.group_by.get(),
            columns: self
                .merged_columns()
                .iter()
                .map(|c| ViewColumn {
                    key: column_key(c),
                    visible: !c.disabled,
                    width: c.width.clone(),
                    order: c.order as i32,
                })
                .collect(),
            board_fields: {
                let key = self.scope_key();
                self.fx
                    .scope_fields(&key)
                    .into_iter()
                    .filter(|s| s.board_visible)
                    .map(|s| s.field_id)
                    .collect()
            },
        }
    }

    /// Apply a saved view's config (`None`: back to the plain view).
    pub fn apply_config(&self, id: Option<String>, c: Option<ViewConfig>) {
        match c {
            Some(c) => {
                let sort = (!c.sort.is_empty() && untrack(|| self.sort_code()) != c.sort)
                    .then_some(c.sort.as_str());
                let done = (!c.completed.is_empty()
                    && untrack(|| self.completed_code()) != c.completed)
                    .then_some(c.completed.as_str());
                if sort.is_some() || done.is_some() {
                    self.set_status(sort, done);
                }
                self.field_sort.set(c.field_sort.clone());
                self.field_filters.set(c.filters.clone());
                self.group_by.set(c.group_by.clone());
                self.view_columns
                    .set((!c.columns.is_empty()).then(|| c.columns.clone()));
            }
            None => {
                self.field_sort.set(None);
                self.field_filters.set(Vec::new());
                self.group_by.set(None);
                self.view_columns.set(None);
            }
        }
        self.active_view.set(id);
    }

    /// Load the scope's fields, apply `?view=` (or the default view) and
    /// publish the current config for the views menu.
    pub(super) fn use_fields(self) {
        let ctx = self;
        Effect::new(move |_| {
            let Some(ws) = ctx.g.workspace_id() else {
                return;
            };
            match ctx.scope.get() {
                TaskScope::Project(p) => ctx.fx.load_project(&p, false),
                TaskScope::MyTasks => ctx.fx.load_my_tasks(&ws, false),
            }
        });
        // Selections don't survive a scope change.
        Effect::new(move |_| {
            ctx.scope.track();
            ctx.clear_selection();
        });
        let query = use_query_map();
        let location = leptos_router::hooks::use_location();
        let navigate = use_navigate();
        let default_applied = StoredValue::new(false);
        Effect::new(move |_| {
            if !ctx.loaded.get() {
                return;
            }
            let wanted = query.with(|q| q.get("view"));
            let ws = ctx.g.workspace_id().unwrap_or_default();
            let pid = ctx.project_id();
            let views = ctx.fx.scope_views(pid.as_deref(), &ws);
            let kind = match ctx.kind {
                ViewKind::List => "list",
                ViewKind::Board => "board",
                ViewKind::Calendar => "calendar",
                ViewKind::Files => "files",
            };
            match wanted {
                // `?view=` (empty): "All tasks".
                Some(id) if id.is_empty() => {
                    default_applied.set_value(true);
                    if untrack(|| ctx.active_view.get()).is_some() {
                        ctx.apply_config(None, None);
                    }
                }
                Some(id) => {
                    if untrack(|| ctx.active_view.get()).as_deref() == Some(id.as_str()) {
                        return;
                    }
                    if let Some(v) = views.iter().find(|v| v.id == id) {
                        if v.view_kind != kind {
                            let base = untrack(|| ctx.scope.get()).base_path();
                            navigate(
                                &format!("{base}/{}?view={}", v.view_kind, v.id),
                                Default::default(),
                            );
                            return;
                        }
                        ctx.apply_config(Some(v.id.clone()), Some(v.config()));
                    }
                }
                None => {
                    // An open view stays while task routes come and go (they
                    // drop the query); "All tasks" is `?view=`.
                    if untrack(|| ctx.active_view.get()).is_some()
                        || location.pathname.with(|p| p.contains("/task/"))
                    {
                        return;
                    }
                    if default_applied.get_value() || views.is_empty() {
                        return;
                    }
                    default_applied.set_value(true);
                    // The default view of this view type opens with it.
                    if let Some(v) = views.iter().find(|v| v.is_default && v.view_kind == kind) {
                        let default_ok = match &pid {
                            Some(p) => {
                                ctx.g
                                    .projects
                                    .with(p, |x| x.and_then(|x| x.default_view.clone()))
                                    .as_deref()
                                    == Some(kind)
                            }
                            None => true,
                        };
                        if default_ok {
                            // Through the URL, so the switcher shows it and "All tasks" leaves it.
                            let base = untrack(|| ctx.scope.get()).base_path();
                            navigate(
                                &format!("{base}/{kind}?view={}", v.id),
                                leptos_router::NavigateOptions {
                                    replace: true,
                                    ..Default::default()
                                },
                            );
                        }
                    }
                }
            }
        });
        // Publish what is shown (the page header's views menu saves it).
        Effect::new(move |_| {
            if !matches!(ctx.kind, ViewKind::List | ViewKind::Board) {
                return;
            }
            let cur = CurrentView {
                scope: ctx.scope_key(),
                kind: if ctx.kind == ViewKind::Board {
                    "board"
                } else {
                    "list"
                }
                .into(),
                config: ctx.current_config(),
                active_view: ctx.active_view.get(),
            };
            ctx.fx.current.set(Some(cur));
        });
        on_cleanup(move || {
            ctx.fx.current.try_set(None);
        });
    }
}

/// The key of a column in a saved view: the built-in type or the field id.
pub fn column_key(c: &ColumnRes) -> String {
    if c.task_column.kind == "CUSTOM" {
        c.task_column.id.clone()
    } else {
        c.task_column.kind.clone()
    }
}
