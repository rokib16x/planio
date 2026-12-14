//! Custom fields on the project Timeline (bar tooltips).

use leptos::prelude::*;

use super::{editor::value_text, state::use_fields};
use crate::state::global::GlobalState;

/// Load a project's fields and values while `project_id` is shown.
pub fn use_project_fields(project_id: Signal<String>) {
    let fx = use_fields();
    Effect::new(move |_| {
        let p = project_id.get();
        if !p.is_empty() {
            fx.load_project(&p, false);
        }
    });
}

/// The task's field values as tooltip lines (`\nName: value`, set values
/// only, in the project's field order). Tracked.
pub fn tooltip_text(project_id: &str, task_id: &str) -> String {
    let fx = use_fields();
    let g = expect_context::<GlobalState>();
    let mut out = String::new();
    for s in fx.scope_fields(&format!("p:{project_id}")) {
        let Some(def) = fx.def(&s.field_id).filter(|d| !d.archived) else {
            continue;
        };
        let Some(v) = fx.value(task_id, &s.field_id).filter(|v| !v.is_empty()) else {
            continue;
        };
        let text = value_text(&def, &v, &g);
        if !text.is_empty() {
            out.push_str(&format!("\n{}: {text}", def.name));
        }
    }
    out
}
