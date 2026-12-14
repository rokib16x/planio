//! Task views shared by My Tasks and project pages: list, board, calendar,
//! files. The signatures here are a contract other features build against;
//! keep them stable.
//!
//! Each view is self-contained: it loads its scope's page query
//! (`MyTasksPage` / `ProjectsPage`) into the shared stores, subscribes to the live
//! task topics and renders from the shared stores (`state::entities`).

mod board;
mod calendar;
mod cells;
mod ctx;
pub(crate) mod dnd;
mod fields_ctx;
mod files;
mod header;
mod list;

use leptos::prelude::*;

pub use cells::px as px_width;
pub use ctx::{ViewCtx, ViewKind};
pub use fields_ctx::{FieldGroup, column_key, field_column};

use crate::features::task::use_task_subscriptions;

/// Whose tasks a view shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TaskScope {
    /// The signed-in teammate's My Tasks in the current workspace.
    MyTasks,
    /// A project's tasks.
    Project(String),
}

impl TaskScope {
    /// Route prefix of the scope (`/my_tasks`, `/projects/:id`).
    pub fn base_path(&self) -> String {
        match self {
            TaskScope::MyTasks => "/my_tasks".into(),
            TaskScope::Project(id) => format!("/projects/{id}"),
        }
    }

    pub fn board_path(&self) -> String {
        format!("{}/board", self.base_path())
    }
}

#[component]
pub fn TaskListView(#[prop(into)] scope: Signal<TaskScope>) -> impl IntoView {
    let ctx = ViewCtx::provide(scope, ViewKind::List);
    use_task_subscriptions();
    // Settings: default layout for new projects, Alt+↑/↓ reorder.
    crate::features::settings::layout::use_auto_apply_default_layout(ctx);
    crate::features::settings::shortcuts::use_reorder_shortcuts(ctx);
    view! { <list::ListView /> }
}

#[component]
pub fn TaskBoardView(#[prop(into)] scope: Signal<TaskScope>) -> impl IntoView {
    ViewCtx::provide(scope, ViewKind::Board);
    use_task_subscriptions();
    view! { <board::BoardView /> }
}

#[component]
pub fn TaskCalendarView(#[prop(into)] scope: Signal<TaskScope>) -> impl IntoView {
    ViewCtx::provide(scope, ViewKind::Calendar);
    use_task_subscriptions();
    view! { <calendar::CalendarView /> }
}

#[component]
pub fn TaskFilesView(#[prop(into)] scope: Signal<TaskScope>) -> impl IntoView {
    ViewCtx::provide(scope, ViewKind::Files);
    use_task_subscriptions();
    view! { <files::FilesView /> }
}
