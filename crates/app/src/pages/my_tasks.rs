//! `/my_tasks/{list,board,calendar,files}` (+ `/task/:taskId[/feed/:feedId]`).
//!
//! The header has the view tabs; the selected tab is persisted per teammate
//! (`teammateTaskTabStatus`) and restored when the URL has no tab (`/my_tasks`, or a
//! task route opened directly).

use leptos::{prelude::*, task::spawn_local};
use leptos_meta::Title;
use leptos_router::{
    NavigateOptions,
    components::Outlet,
    hooks::{use_location, use_navigate},
};
use serde::Deserialize;
use serde_json::{Value, json};

use super::active_tab;
use crate::{
    api::gql,
    components::{
        layout::{MainHeader, PageHeader, PageTab, TitleMenuItem, use_modals},
        ui::{Avatar, AvatarSize, IconName},
    },
    features::{
        planning::project_actions::{self as actions, EmailTarget, FeedTarget, use_planning_ui},
        task::{graphql as q, model::TabStatusRes},
        task_views::{TaskBoardView, TaskCalendarView, TaskFilesView, TaskListView, TaskScope},
    },
    realtime::request_id,
    state::global::GlobalState,
};

const TABS: [&str; 4] = ["list", "board", "calendar", "files"];

/// Keeps the last tab while a task route (no tab in the URL) is open.
pub fn use_tab(
    prefix: &'static str,
    tabs: &'static [&'static str],
    default: &'static str,
) -> Memo<String> {
    let location = use_location();
    Memo::new(move |prev: Option<&String>| {
        let path = location.pathname.get();
        let rest = path.strip_prefix(prefix).unwrap_or(&path);
        if rest.split('/').any(|s| tabs.contains(&s)) {
            active_tab(rest, tabs, default)
        } else {
            prev.cloned().unwrap_or_else(|| default.to_owned())
        }
    })
}

/// `TeammateTaskTabStatusCode` ↔ tab value.
fn tab_of(code: &str) -> &'static str {
    match code {
        "BOARD" => "board",
        "CALENDAR" => "calendar",
        "FILES" => "files",
        _ => "list",
    }
}

fn code_of(tab: &str) -> &'static str {
    match tab {
        "board" => "BOARD",
        "calendar" => "CALENDAR",
        "files" => "FILES",
        _ => "LIST",
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TabStatusData {
    teammate_task_tab_status: Option<TabStatusRes>,
}

#[component]
pub fn MyTasksPage() -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let modals = use_modals();
    let location = use_location();
    let navigate = use_navigate();
    let rid = request_id();
    let saved = RwSignal::new(None::<TabStatusRes>);

    // The tab in the URL, else the last one shown, else the saved tab status.
    let tab_src = Memo::new(move |prev: Option<&(String, bool)>| {
        let path = location.pathname.get();
        let rest = path.strip_prefix("/my_tasks").unwrap_or(&path);
        if rest.split('/').any(|s| TABS.contains(&s)) {
            return (active_tab(rest, &TABS, "list"), true);
        }
        if let Some(p) = prev.filter(|p| p.1) {
            return p.clone();
        }
        let saved_tab = saved.with(|s| s.as_ref().map(|s| tab_of(&s.status_code).to_owned()));
        (saved_tab.unwrap_or_else(|| "list".to_owned()), false)
    });
    let tab = Memo::new(move |_| tab_src.get().0);

    // Load the persisted tab status (browser only).
    Effect::new(move |done: Option<bool>| {
        if done == Some(true) {
            return true;
        }
        let (Some(me), Some(ws)) = (g.me_id(), g.workspace_id()) else {
            return false;
        };
        spawn_local(async move {
            if let Ok(d) = gql::<TabStatusData>(
                q::TEAMMATE_TASK_TAB_STATUS,
                json!({ "where": { "teammateID": me, "workspaceID": ws } }),
            )
            .await
            {
                saved.try_set(d.teammate_task_tab_status);
            }
        });
        true
    });

    // `/my_tasks` alone → the saved tab.
    {
        let navigate = navigate.clone();
        Effect::new(move |_| {
            let path = location.pathname.get();
            let bare = path.trim_end_matches('/') == "/my_tasks";
            if bare && let Some(s) = saved.with(|s| s.as_ref().map(|s| tab_of(&s.status_code))) {
                navigate(
                    &format!("/my_tasks/{s}"),
                    NavigateOptions {
                        replace: true,
                        ..Default::default()
                    },
                );
            }
        });
    }

    // Persist the tab when it changes (`setTabStatus`).
    Effect::new(move |_| {
        let t = tab.get();
        let Some(s) = saved.get() else { return };
        let code = code_of(&t);
        if s.status_code == code || s.id.is_empty() {
            return;
        }
        let prev = s.clone();
        saved.update(|x| {
            if let Some(x) = x {
                x.status_code = code.to_owned();
            }
        });
        let input = json!({ "input": { "id": s.id, "statusCode": code, "requestId": rid } });
        spawn_local(async move {
            if gql::<Value>(q::UPDATE_TEAMMATE_TASK_TAB_STATUS, input)
                .await
                .is_err()
            {
                saved.try_set(Some(prev));
            }
        });
    });

    let name = Signal::derive(move || {
        g.me.with(|m| m.as_ref().map(|m| m.name.clone()))
            .unwrap_or_default()
    });
    let image = Signal::derive(move || {
        g.me.with(|m| m.as_ref().map(|m| m.image.clone()))
            .unwrap_or_default()
    });
    let title = move || {
        let t = tab.get();
        let mut c = t.chars();
        let label = c
            .next()
            .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
            .unwrap_or_default();
        format!("{label} - My Tasks | Planio")
    };
    let scope = Signal::derive(|| TaskScope::MyTasks);

    // The title menu: the planning dialogs and exports, for My Tasks.
    let ui = use_planning_ui();
    let ws = move || untrack(|| g.workspace_id()).unwrap_or_default();
    let title_menu = vec![
        TitleMenuItem::new("Sync to Calendar", Some(IconName::Calendar), move || {
            ui.calendar.set(Some(FeedTarget::MyTasks(ws())))
        }),
        TitleMenuItem::new(
            "Add tasks via Email",
            Some(IconName::MailOutline),
            move || ui.import_email.set(Some(EmailTarget::MyTasks(ws()))),
        ),
        TitleMenuItem::new("Export CSV", Some(IconName::Download), move || {
            actions::export_my_tasks(ws())
        }),
        TitleMenuItem::new("Print", Some(IconName::FileBlank), move || {
            actions::print_my_tasks(&ws())
        }),
    ];

    // Calendar and Files follow their workspace feature bundles.
    let tabs: Vec<PageTab> = [
        ("list", "List"),
        ("board", "Board"),
        ("calendar", "Calendar"),
        ("files", "Files"),
    ]
    .into_iter()
    .filter(|(id, _)| crate::features::onboarding::shown_view(id) == *id)
    .map(|(id, label)| PageTab::new(id, label))
    .collect();
    view! {
        <Title text=title />
        <div class="pl-page pl-page--tasks" data-testid="MyTasks">
            <MainHeader>
                <PageHeader
                    leading=move || view! { <Avatar name=name src=image size=AvatarSize::Md /> }
                    title="My Tasks"
                    tabs=tabs
                    active=tab
                    on_tab=Callback::new(move |t: String| navigate(&format!("/my_tasks/{t}"), Default::default()))
                    title_menu=title_menu
                    share=true
                    on_share=move || modals.invite.set(true)
                />
            </MainHeader>
            <div class="pl-page__body pl-page__body--tasks">
                <crate::features::onboarding::BundleGate bundle=planio_core::models::features::Bundle::Automation><crate::features::automation::MyTimeTotalsBar /></crate::features::onboarding::BundleGate>
                {move || match tab.get().as_str() {
                    "board" => view! { <TaskBoardView scope=scope /> }.into_any(),
                    "calendar" => view! { <TaskCalendarView scope=scope /> }.into_any(),
                    "files" => view! { <TaskFilesView scope=scope /> }.into_any(),
                    _ => view! { <TaskListView scope=scope /> }.into_any(),
                }}
            </div>
            <Outlet />
        </div>
    }
}
