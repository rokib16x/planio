//! `…/task/:taskId` and `…/task/:taskId/feed/:feedId`: the task detail over the
//! current view (`features::task_detail`). My Tasks and projects show the drawer,
//! home the modal, the inbox the side panel. Navigating between tasks keeps it open;
//! closing navigates back to the parent route.

use leptos::prelude::*;
use leptos_router::hooks::{use_location, use_navigate, use_params_map};

use crate::features::task_detail::{Mode, TaskDetailView};

/// The route without its `/task/...` suffix (e.g. `/my_tasks/task/1` → `/my_tasks`).
pub fn parent_of_task_route(path: &str) -> String {
    match path.find("/task/") {
        Some(0) => "/".to_owned(),
        Some(i) => path[..i].to_owned(),
        None => path.to_owned(),
    }
}

/// Which presentation a task route uses.
pub fn mode_for(path: &str) -> Mode {
    if path.starts_with("/inbox") {
        Mode::Side
    } else if path.starts_with("/task/") {
        Mode::Modal
    } else {
        Mode::Drawer
    }
}

#[component]
pub fn TaskDetail() -> impl IntoView {
    let params = use_params_map();
    let location = use_location();
    let navigate = use_navigate();
    let task_id = Signal::derive(move || params.with(|p| p.get("taskId")).unwrap_or_default());
    let feed_id = Signal::derive(move || params.with(|p| p.get("feedId")));
    let mode = mode_for(&location.pathname.get_untracked());
    let base = Signal::derive(move || {
        let p = parent_of_task_route(&location.pathname.get());
        if p == "/" { String::new() } else { p }
    });
    let nav = navigate.clone();
    let on_close = Callback::new(move |_| {
        nav(
            &parent_of_task_route(&location.pathname.get_untracked()),
            Default::default(),
        );
    });
    let on_navigate = Callback::new(move |path: String| navigate(&path, Default::default()));
    view! { <TaskDetailView task_id=task_id feed_id=feed_id base=base mode=mode on_close=on_close on_navigate=on_navigate /> }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parent() {
        assert_eq!(parent_of_task_route("/my_tasks/task/0BA1"), "/my_tasks");
        assert_eq!(
            parent_of_task_route("/projects/1/task/2/feed/3"),
            "/projects/1"
        );
        assert_eq!(parent_of_task_route("/task/2"), "/");
    }

    #[test]
    fn modes() {
        assert_eq!(mode_for("/my_tasks/task/1"), Mode::Drawer);
        assert_eq!(mode_for("/projects/1/task/2/feed/3"), Mode::Drawer);
        assert_eq!(mode_for("/task/2"), Mode::Modal);
        assert_eq!(mode_for("/inbox/task/2"), Mode::Side);
    }
}
