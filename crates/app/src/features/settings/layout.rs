//! "Save layout as default" (list header "…" menu): the columns (order, width,
//! shown/hidden, matched by column type), sort and completed filter of the
//! current list are saved in the preferences (`defaultLayout`). "Apply default
//! layout" puts them on the current list; projects created after the layout was
//! saved get it automatically the first time they are opened (remembered in
//! `defaultLayout.appliedTo`).

use leptos::prelude::*;
use planio_core::models::{LAYOUT_APPLIED_CAP, LayoutColumn, PreferencesPatch, TaskLayout};

use super::state::{PreferencesState, use_prefs};
use crate::components::ui::Toasts;
use crate::features::task_views::{TaskScope, ViewCtx};

/// The current list's layout.
pub fn layout_of(ctx: &ViewCtx) -> TaskLayout {
    let columns = untrack(|| ctx.all_columns())
        .into_iter()
        .map(|c| LayoutColumn {
            kind: c.task_column.kind,
            disabled: c.disabled,
            width: c.width,
            order: c.order as i32,
        })
        .collect();
    TaskLayout {
        columns,
        sort_code: untrack(|| ctx.sort_code()),
        completed_code: untrack(|| ctx.completed_code()),
        saved_at: crate::features::task::dates::now_rfc3339(),
        applied_to: Vec::new(),
    }
}

/// Save the current list's layout as the default.
pub fn save_default_layout(ctx: ViewCtx, prefs: PreferencesState, toasts: Option<Toasts>) {
    let mut layout = layout_of(&ctx);
    // Keep the projects it was already applied to.
    layout.applied_to = prefs.prefs.with_untracked(|p| {
        p.default_layout
            .as_ref()
            .map(|l| l.applied_to.clone())
            .unwrap_or_default()
    });
    prefs.update(PreferencesPatch {
        default_layout: Some(Some(layout)),
        ..Default::default()
    });
    if let Some(t) = toasts {
        t.success(
            "",
            "Saved as your default layout. New projects will start with it.",
        );
    }
}

/// Put `layout` on the current list (only what differs is saved).
pub fn apply_layout(ctx: ViewCtx, layout: &TaskLayout) {
    let cols = untrack(|| ctx.all_columns());
    for c in &cols {
        let Some(l) = layout.columns.iter().find(|l| l.kind == c.task_column.kind) else {
            continue;
        };
        if c.customizable && l.disabled != c.disabled {
            ctx.set_column_disabled(&c.id, l.disabled);
        }
        if !l.width.is_empty() && l.width != c.width {
            ctx.set_column_width(&c.id, l.width.clone());
        }
    }
    // Order: saved columns by their saved order, unknown ones keep theirs after.
    let mut ordered: Vec<(i64, i64, String)> = cols
        .iter()
        .map(|c| {
            let saved = layout
                .columns
                .iter()
                .find(|l| l.kind == c.task_column.kind)
                .map(|l| l.order as i64);
            (saved.unwrap_or(i64::MAX), c.order, c.id.clone())
        })
        .collect();
    ordered.sort();
    ctx.set_column_order(ordered.into_iter().map(|(_, _, id)| id).collect());
    if !layout.sort_code.is_empty() && untrack(|| ctx.sort_code()) != layout.sort_code {
        ctx.sort_by(&layout.sort_code);
    }
    if !layout.completed_code.is_empty()
        && untrack(|| ctx.completed_code()) != layout.completed_code
    {
        ctx.set_completed_filter(&layout.completed_code);
    }
}

/// Apply the saved default to the current list.
pub fn apply_default_layout(ctx: ViewCtx, prefs: PreferencesState, toasts: Option<Toasts>) {
    let layout = prefs.prefs.with_untracked(|p| p.default_layout.clone());
    match layout {
        Some(l) => apply_layout(ctx, &l),
        None => {
            if let Some(t) = toasts {
                t.info("", "No default layout saved yet.");
            }
        }
    }
}

/// Whether a project created at `created_at` should get the default layout
/// automatically (created after it was saved, not applied yet).
pub fn should_auto_apply(layout: &TaskLayout, project_id: &str, created_at: &str) -> bool {
    let parse = |s: &str| chrono::DateTime::parse_from_rfc3339(s).ok();
    let (Some(saved), Some(created)) = (parse(&layout.saved_at), parse(created_at)) else {
        return false;
    };
    !layout.applied_to.iter().any(|p| p == project_id) && created > saved
}

/// List views: apply the default layout once to new projects (see module docs).
pub fn use_auto_apply_default_layout(ctx: ViewCtx) {
    let prefs = use_prefs();
    Effect::new(move |_| {
        if !ctx.loaded.get() || !prefs.loaded.get() {
            return;
        }
        let TaskScope::Project(pid) = ctx.scope.get() else {
            return;
        };
        let Some(layout) = prefs.prefs.with_untracked(|p| p.default_layout.clone()) else {
            return;
        };
        let created = ctx
            .g
            .projects
            .with(&pid, |p| p.map(|p| p.created_at.clone()))
            .unwrap_or_default();
        if !should_auto_apply(&layout, &pid, &created) {
            return;
        }
        apply_layout(ctx, &layout);
        let mut next = layout;
        next.applied_to.push(pid);
        let n = next.applied_to.len();
        if n > LAYOUT_APPLIED_CAP {
            next.applied_to.drain(..n - LAYOUT_APPLIED_CAP);
        }
        prefs.update(PreferencesPatch {
            default_layout: Some(Some(next)),
            ..Default::default()
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_apply_only_new_projects_once() {
        let l = TaskLayout {
            saved_at: "2026-11-21T10:00:00.000Z".into(),
            applied_to: vec!["p1".into()],
            ..Default::default()
        };
        assert!(should_auto_apply(&l, "p2", "2026-11-21T11:00:00+00:00"));
        assert!(!should_auto_apply(&l, "p1", "2026-11-21T11:00:00.000Z"));
        assert!(!should_auto_apply(&l, "p3", "2026-11-20T11:00:00.000Z"));
    }
}
