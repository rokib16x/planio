//! Inbox: the viewer's notifications (API `notifications`, see
//! `features::notify`) in two tabs, Activity and Archive, grouped by day
//! (Today / Yesterday / Past 7 days / Earlier). An entry says what happened
//! ("Alex assigned you a task"), lists its task(s) and opens the task drawer
//! (`/inbox/task/:id`), the project or the workspace messages.
//!
//! - The Activity tab filters by kind (assigned, @mentioned), "assigned by me"
//!   and read state; Settings → Notifications decides which kinds show.
//! - Opening an entry marks it read; entries can be marked read / unread,
//!   archived and moved back, and "Mark all as read" / "Archive all" work on
//!   the whole tab. Every change is optimistic and rolled back with an error
//!   toast if the server refuses.
//! - Live: new and coalesced entries, and read / archive changes from the
//!   viewer's other tabs, arrive through `notificationEvents` (`NotifySync`).

use leptos::prelude::*;
use leptos_router::hooks::{use_location, use_navigate};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    api::gql,
    components::ui::{
        Avatar, AvatarSize, Button, ButtonSize, ButtonVariant, Icon, IconButton, IconName,
        IconSize, Menu, MenuItem, MenuTrigger, Placement, Skeleton, Tooltip, TooltipSize,
        dates::{DayBucket, day_bucket, tz_offset},
        use_toasts,
    },
    features::{
        home::tasks::{CheckIcon, DueDateText, FeedCount, LikeCount, set_task_completed},
        notify::{NotificationItem, RawNotification, graphql, use_notify},
        task_detail::time::format_feed_created_at,
    },
    realtime::request_id,
    state::{
        entities::{EntityState, ProjectTask, Task, TaskFeed, TaskLike},
        global::{GlobalState, Project},
    },
};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct InboxProjectTask {
    #[serde(flatten)]
    project_task: ProjectTask,
    project: Option<Project>,
}

/// A task as the Inbox loads it (with its feeds, likes and project rows).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct InboxTask {
    #[serde(flatten)]
    task: Task,
    task_feeds: Vec<TaskFeed>,
    task_likes: Vec<TaskLike>,
    project_tasks: Vec<InboxProjectTask>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct InboxPageData {
    notifications: Vec<RawNotification>,
    notification_unread_count: i64,
}

/// Which feed a list shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InboxTab {
    Activity,
    Archive,
}

/// Load a tab: its entries (newest first), their task objects and the unread count.
pub async fn load_inbox(
    workspace_id: Option<String>,
    tab: InboxTab,
) -> Result<(Vec<NotificationItem>, Vec<Value>, i64), String> {
    let Some(workspace_id) = workspace_id else {
        return Ok(Default::default());
    };
    let data: InboxPageData = gql(
        graphql::NOTIFICATIONS,
        json!({ "workspaceId": workspace_id, "archived": tab == InboxTab::Archive }),
    )
    .await
    .map_err(|e| e.to_string())?;
    let mut items = Vec::new();
    let mut tasks = Vec::new();
    for raw in data.notifications {
        let (item, t) = raw.split();
        items.push(item);
        tasks.extend(t);
    }
    Ok((items, tasks, data.notification_unread_count))
}

/// Put tasks (with feeds, likes and project links) into the shared stores.
pub fn seed_tasks(tasks: Vec<Value>) {
    let Some(e) = use_context::<EntityState>() else {
        return;
    };
    seed_tasks_into(e, use_context::<GlobalState>(), tasks);
}

/// [`seed_tasks`] with explicit stores (for callbacks outside the reactive owner).
pub fn seed_tasks_into(e: EntityState, g: Option<GlobalState>, tasks: Vec<Value>) {
    for v in tasks {
        let Ok(t) = serde_json::from_value::<InboxTask>(v) else {
            continue;
        };
        e.task_feeds.upsert_many(t.task_feeds);
        e.task_likes.upsert_many(t.task_likes);
        for pt in t.project_tasks {
            if let (Some(g), Some(p)) = (g, pt.project)
                && untrack(|| !g.projects.with(&p.id, |x| x.is_some()))
            {
                g.projects.upsert(p);
            }
            e.project_tasks.upsert(pt.project_task);
        }
        e.tasks.upsert(t.task);
    }
}

/// The current Inbox lists (provided by the Inbox page).
#[derive(Clone, Copy)]
pub struct InboxState {
    pub activity: RwSignal<Vec<NotificationItem>>,
    pub archive: RwSignal<Vec<NotificationItem>>,
    /// The Activity tab's filter.
    pub filter: RwSignal<InboxFilter>,
}

impl InboxState {
    pub fn new() -> Self {
        Self {
            activity: RwSignal::new(Vec::new()),
            archive: RwSignal::new(Vec::new()),
            filter: RwSignal::new(InboxFilter::All),
        }
    }

    fn list(&self, tab: InboxTab) -> RwSignal<Vec<NotificationItem>> {
        match tab {
            InboxTab::Activity => self.activity,
            InboxTab::Archive => self.archive,
        }
    }
}

impl Default for InboxState {
    fn default() -> Self {
        Self::new()
    }
}

/// The Activity tab's filter menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InboxFilter {
    All,
    AssignedToMe,
    Mentioned,
    AssignedByMe,
    Unread,
}

impl InboxFilter {
    pub const ALL: [(InboxFilter, &'static str); 5] = [
        (InboxFilter::All, "All"),
        (InboxFilter::AssignedToMe, "Assigned To Me"),
        (InboxFilter::Mentioned, "@Mentioned"),
        (InboxFilter::AssignedByMe, "Assigned By Me"),
        (InboxFilter::Unread, "Unread only"),
    ];
}

fn sort(v: &mut [NotificationItem]) {
    v.sort_by(|a, b| b.updated_at.cmp(&a.updated_at).then(b.id.cmp(&a.id)));
}

/// Whether an entry passes the Activity filter. Tracked.
fn matches(filter: InboxFilter, item: &NotificationItem) -> bool {
    match filter {
        InboxFilter::All => true,
        InboxFilter::Unread => !item.is_read,
        InboxFilter::AssignedToMe => item.kind == "assigned",
        InboxFilter::Mentioned => item.kind == "mentioned",
        InboxFilter::AssignedByMe => {
            let g = expect_context::<GlobalState>();
            let e = expect_context::<EntityState>();
            let me = g.me_id().unwrap_or_default();
            item.task_list().iter().any(|tid| {
                e.tasks.with(tid, |t| {
                    t.is_some_and(|t| {
                        t.created_by == me && !t.assignee_id.is_empty() && t.assignee_id != me
                    })
                })
            })
        }
    }
}

/// Apply a live event to the lists (`NotifySync` → `NotifyState::last_event`).
pub fn apply_event(state: InboxState, ev: &crate::features::notify::NotifyEvent) {
    let ids = &ev.ids;
    match ev.action.as_str() {
        "upsert" => {
            let Some(raw) = &ev.notification else { return };
            let item = raw.item.clone();
            let list = if item.is_archived {
                state.archive
            } else {
                state.activity
            };
            state.activity.update(|v| v.retain(|i| i.id != item.id));
            state.archive.update(|v| v.retain(|i| i.id != item.id));
            list.update(|v| {
                v.push(item);
                sort(v);
            });
        }
        "delete" => {
            state
                .activity
                .update(|v| v.retain(|i| !ids.contains(&i.id)));
            state.archive.update(|v| v.retain(|i| !ids.contains(&i.id)));
        }
        "read" | "unread" => {
            let read = ev.action == "read";
            for list in [state.activity, state.archive] {
                list.update(|v| {
                    for i in v.iter_mut().filter(|i| ids.contains(&i.id)) {
                        i.is_read = read;
                    }
                });
            }
        }
        "archive" | "unarchive" => {
            let archived = ev.action == "archive";
            let (from, to) = if archived {
                (state.activity, state.archive)
            } else {
                (state.archive, state.activity)
            };
            let moved: Vec<NotificationItem> = from
                .with_untracked(|v| v.iter().filter(|i| ids.contains(&i.id)).cloned().collect());
            from.update(|v| v.retain(|i| !ids.contains(&i.id)));
            to.update(|v| {
                for mut i in moved {
                    i.is_archived = archived;
                    if archived {
                        i.is_read = true;
                    }
                    v.retain(|x| x.id != i.id);
                    v.push(i);
                }
                sort(v);
            });
        }
        _ => {}
    }
}

/// Mark entries read or unread (`ids: None` = all), optimistically.
pub fn mark_read(state: InboxState, ids: Option<Vec<String>>, read: bool) {
    let g = expect_context::<GlobalState>();
    let notify = use_notify();
    let toasts = use_toasts();
    let Some(ws) = untrack(|| g.workspace_id()) else {
        return;
    };
    let targets: Vec<String> = state.activity.with_untracked(|v| {
        v.iter()
            .chain(state.archive.with_untracked(|a| a.clone()).iter())
            .filter(|i| i.is_read != read && ids.as_ref().is_none_or(|ids| ids.contains(&i.id)))
            .map(|i| i.id.clone())
            .collect()
    });
    if targets.is_empty() {
        return;
    }
    let before = (
        state.activity.get_untracked(),
        state.archive.get_untracked(),
        notify.unread.get_untracked(),
    );
    let unread_delta = state
        .activity
        .with_untracked(|v| v.iter().filter(|i| targets.contains(&i.id)).count() as i64);
    for list in [state.activity, state.archive] {
        list.update(|v| {
            for i in v.iter_mut().filter(|i| targets.contains(&i.id)) {
                i.is_read = read;
            }
        });
    }
    notify.adjust(if read { -unread_delta } else { unread_delta });
    let input = json!({
        "workspaceId": ws,
        "ids": if ids.is_some() { json!(targets) } else { Value::Null },
        "read": read,
        "requestId": request_id(),
    });
    leptos::task::spawn_local(async move {
        if let Err(e) = gql::<Value>(graphql::MARK_READ, json!({ "input": input })).await {
            state.activity.set(before.0);
            state.archive.set(before.1);
            notify.unread.set(before.2);
            toasts.error("Couldn't update the notification", e.to_string());
        }
    });
}

/// Archive entries (`ids: None` = the whole Activity tab) or move them back, optimistically.
pub fn archive(state: InboxState, ids: Option<Vec<String>>, archived: bool) {
    let g = expect_context::<GlobalState>();
    let notify = use_notify();
    let toasts = use_toasts();
    let Some(ws) = untrack(|| g.workspace_id()) else {
        return;
    };
    let from = if archived {
        state.activity
    } else {
        state.archive
    };
    let targets: Vec<String> = from.with_untracked(|v| {
        v.iter()
            .filter(|i| ids.as_ref().is_none_or(|ids| ids.contains(&i.id)))
            .map(|i| i.id.clone())
            .collect()
    });
    if targets.is_empty() {
        return;
    }
    let before = (
        state.activity.get_untracked(),
        state.archive.get_untracked(),
        notify.unread.get_untracked(),
    );
    let unread = from.with_untracked(|v| {
        v.iter()
            .filter(|i| targets.contains(&i.id) && !i.is_read)
            .count() as i64
    });
    apply_event(
        state,
        &crate::features::notify::NotifyEvent {
            action: if archived { "archive" } else { "unarchive" }.into(),
            ids: targets.clone(),
            ..Default::default()
        },
    );
    if archived {
        notify.adjust(-unread);
    }
    let input = json!({
        "workspaceId": ws,
        "ids": if ids.is_some() { json!(targets) } else { Value::Null },
        "archived": archived,
        "requestId": request_id(),
    });
    leptos::task::spawn_local(async move {
        if let Err(e) = gql::<Value>(graphql::ARCHIVE, json!({ "input": input })).await {
            state.activity.set(before.0);
            state.archive.set(before.1);
            notify.unread.set(before.2);
            toasts.error(
                if archived {
                    "Couldn't archive the notification"
                } else {
                    "Couldn't move the notification to Inbox"
                },
                e.to_string(),
            );
        }
    });
}

/// Sticky day header of the Inbox list.
#[component]
fn ListHeader(#[prop(into)] text: String) -> impl IntoView {
    view! { <div class="pl-inbox-list-header">{text}</div> }
}

/// One task row of an entry.
#[component]
fn TaskRow(task_id: String, first: bool, last: bool) -> impl IntoView {
    let e = expect_context::<EntityState>();
    let location = use_location();
    let navigate = use_navigate();
    let id = StoredValue::new(task_id);
    let task = Signal::derive(move || id.with_value(|id| e.tasks.get(id)).unwrap_or_default());
    let selected = move || {
        id.with_value(|id| {
            location
                .pathname
                .with(|p| p.ends_with(&format!("/task/{id}")))
        })
    };
    let transitioning = RwSignal::new(false);
    let toggle = move || {
        let completed = task.with_untracked(|t| t.completed);
        if !completed {
            transitioning.set(true);
            set_timeout(
                move || {
                    id.with_value(|id| set_task_completed(id, true));
                    transitioning.set(false);
                },
                std::time::Duration::from_millis(1000),
            );
        } else {
            id.with_value(|id| set_task_completed(id, false));
        }
    };
    view! {
        <div
            class="pl-inbox-task"
            data-first=first.then_some("")
            data-last=last.then_some("")
            data-selected=move || selected().then_some("")
            data-transitioning=move || transitioning.get().then_some("")
            role="link"
            tabindex="0"
            on:click=move |ev| {
                ev.stop_propagation();
                id.with_value(|id| navigate(&format!("/inbox/task/{id}"), Default::default()));
            }
        >
            <span class="pl-inbox-task__done"></span>
            <CheckIcon
                completed=Signal::derive(move || task.with(|t| t.completed))
                transitioning=transitioning
                on_toggle=Callback::new(move |_| toggle())
            />
            <span class="pl-inbox-task__name">
                {move || task.with(|t| if t.name.is_empty() { "Untitled task".to_owned() } else { t.name.clone() })}
            </span>
            <span class="pl-inbox-task__meta">
                <DueDateText due_date=Signal::derive(move || task.with(|t| t.due_date.clone())) />
                <LikeCount task_id=id.get_value() />
                <FeedCount task_id=id.get_value() />
            </span>
        </div>
    }
}

/// The icon of an entry without an actor (scheduled entries).
fn kind_icon(kind: &str) -> IconName {
    match kind {
        "due_soon" | "overdue" => IconName::CalendarAlt,
        "reminder" => IconName::Time,
        "status_update" => IconName::BarChart,
        "task_added" | "project_added" => IconName::OutlineProject,
        "mentioned" => IconName::At,
        "commented" => IconName::CommentDots,
        "liked" => IconName::OutlineLike,
        _ => IconName::Bell,
    }
}

/// One Inbox entry.
#[component]
fn Entry(item: NotificationItem, tab: InboxTab) -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let e = expect_context::<EntityState>();
    let state = expect_context::<InboxState>();
    let navigate = use_navigate();
    let id = StoredValue::new(item.id.clone());
    let read = Signal::derive(move || {
        state.list(tab).with(|v| {
            v.iter()
                .find(|i| i.id == id.get_value())
                .is_none_or(|i| i.is_read)
        })
    });
    let item_v = StoredValue::new(item.clone());
    let headline = move || item_v.with_value(|i| i.headline(&g));
    let actor = item
        .actor_ids
        .last()
        .cloned()
        .or(item.actor_id.clone())
        .unwrap_or_default();
    let actor_name = Signal::derive({
        let a = actor.clone();
        move || g.person(&a).map(|p| p.name).unwrap_or_default()
    });
    let actor_src = Signal::derive({
        let a = actor.clone();
        move || g.person(&a).map(|p| p.image).unwrap_or_default()
    });
    // Context: the project (or the task's first project) and workspace.
    let context = move || {
        item_v.with_value(|i| {
            let project = i.project_id.clone().or_else(|| {
                i.task_list().first().and_then(|t| {
                    e.project_tasks
                        .all()
                        .into_iter()
                        .find(|pt| pt.task_id == *t)
                        .map(|pt| pt.project_id)
                })
            });
            let name = project
                .and_then(|p| g.projects.with(&p, |p| p.map(|p| p.name.clone())))
                .unwrap_or_default();
            if name.is_empty() {
                g.workspace_name()
            } else {
                format!("{} · {}", g.workspace_name(), name)
            }
        })
    };
    let detail = {
        let i = &item;
        let excerpt = i.data_str("excerpt");
        match i.kind.as_str() {
            "status_update" => Some(format!(
                "{} — {}",
                planio_core::models::notification::status_label(&i.data_str("status")),
                if i.data_str("title").is_empty() {
                    excerpt
                } else {
                    i.data_str("title")
                }
            )),
            "reminder" if !i.data_str("note").is_empty() => Some(i.data_str("note")),
            "invite_accepted" => Some(format!("{} joined the workspace", i.data_str("email"))),
            "mentioned" if i.data_str("source") == "message" && !i.data_str("title").is_empty() => {
                Some(format!("{}: “{}”", i.data_str("title"), excerpt))
            }
            _ if !excerpt.is_empty() => Some(format!("“{excerpt}”")),
            _ => None,
        }
    };
    let tasks = item.task_list();
    let n = tasks.len();
    let href = item.href();
    let kind = item.kind.clone();
    let open = move |_| {
        if !read.get_untracked() && tab == InboxTab::Activity {
            mark_read(state, Some(vec![id.get_value()]), true);
        }
        navigate(&href, Default::default());
    };
    view! {
        <div class="pl-inbox-item" data-unread=move || (!read.get()).then_some("") data-kind=item.kind.clone() on:click=open>
            <div class="pl-inbox-item__avatar">
                {if actor.is_empty() {
                    view! {
                        <span class="pl-inbox-item__kind-icon">
                            <Icon icon=kind_icon(&kind) size=IconSize::Sm color="fg.muted" />
                        </span>
                    }
                        .into_any()
                } else {
                    view! { <Avatar name=actor_name src=actor_src size=AvatarSize::Sm /> }.into_any()
                }}
            </div>
            <div class="pl-inbox-item__body">
                <div class="pl-inbox-item__workspace">
                    <span class="pl-text pl-text--xs">{context}</span>
                </div>
                <p class="pl-inbox-item__title">
                    <span>{headline}</span>
                    <span class="pl-inbox-item__time">{format_feed_created_at(&item.updated_at)}</span>
                </p>
                {detail.map(|d| view! { <p class="pl-inbox-item__info">{d}</p> })}
                <Show when=move || { n > 0 }>
                    <div class="pl-inbox-item__tasks">
                        {tasks
                            .iter()
                            .enumerate()
                            .map(|(i, t)| {
                                view! {
                                    <div class="pl-inbox-item__task-line">
                                        <TaskRow task_id=t.clone() first=i == 0 last=i + 1 == n />
                                    </div>
                                }
                            })
                            .collect_view()}
                    </div>
                </Show>
            </div>
            <ItemActions item_id=id.get_value() tab=tab read=read />
        </div>
    }
}

/// The action box shown on hover: read / unread, archive / move to Inbox.
#[component]
fn ItemActions(item_id: String, tab: InboxTab, read: Signal<bool>) -> impl IntoView {
    let state = expect_context::<InboxState>();
    let id = StoredValue::new(item_id);
    let (icon, label) = match tab {
        InboxTab::Activity => (IconName::TrashAlt, "Archive notification"),
        InboxTab::Archive => (IconName::ArrowLeftAlt, "Move to Inbox"),
    };
    view! {
        <div class="pl-inbox-actions" on:click=|ev| ev.stop_propagation()>
            {(tab == InboxTab::Activity)
                .then(|| {
                    view! {
                        <Tooltip
                            content=Signal::derive(move || if read.get() { "Mark as unread".to_owned() } else { "Mark as read".to_owned() })
                            size=TooltipSize::Md
                            open_delay=300
                        >
                            <IconButton
                                label="Toggle read"
                                variant=ButtonVariant::Ghost
                                class="pl-inbox-actions__button"
                                on:click=move |_| mark_read(state, Some(vec![id.get_value()]), !read.get_untracked())
                            >
                                <Icon icon=IconName::Check color="fg.muted" size=IconSize::Xs />
                            </IconButton>
                        </Tooltip>
                    }
                })}
            <Tooltip content=label size=TooltipSize::Md open_delay=300>
                <IconButton
                    label=label
                    variant=ButtonVariant::Ghost
                    class="pl-inbox-actions__button"
                    on:click=move |_| archive(state, Some(vec![id.get_value()]), tab == InboxTab::Activity)
                >
                    <Icon icon=icon color="fg.muted" size=IconSize::Xs />
                </IconButton>
            </Tooltip>
        </div>
    }
}

/// The Inbox list: the entries grouped by day.
#[component]
pub fn InboxList(tab: InboxTab) -> impl IntoView {
    let state = expect_context::<InboxState>();
    let prefs = crate::features::settings::use_prefs();
    // Settings → Notifications decides which kinds show; the Activity tab's
    // filter menu narrows them further.
    let items = move || {
        let notify = prefs.prefs.with(|p| p.inbox_notifications);
        let filter = state.filter.get();
        state
            .list(tab)
            .get()
            .into_iter()
            .filter(|i| notify.category(&i.category))
            .filter(|i| tab == InboxTab::Archive || matches(filter, i))
            .collect::<Vec<_>>()
    };
    let groups = move || {
        let tz = tz_offset();
        let mut groups: [(DayBucket, &'static str, Vec<NotificationItem>); 4] = [
            (DayBucket::Today, "Today", Vec::new()),
            (DayBucket::Yesterday, "Yesterday", Vec::new()),
            (DayBucket::PastSevenDays, "Past 7 days", Vec::new()),
            (DayBucket::Earlier, "Earlier", Vec::new()),
        ];
        for item in items() {
            let b = day_bucket(&item.updated_at, tz);
            if let Some(g) = groups.iter_mut().find(|g| g.0 == b) {
                g.2.push(item);
            }
        }
        groups
            .into_iter()
            .filter(|g| !g.2.is_empty())
            .map(|(_, label, items)| (label, items))
            .collect::<Vec<_>>()
    };
    view! {
        <div class="pl-inbox-list">
            <For
                each=groups
                key=|(label, items)| {
                    (*label, items.iter().map(|i| (i.id.clone(), i.updated_at.clone(), i.count)).collect::<Vec<_>>())
                }
                let:group
            >
                <section class="pl-flex-col">
                    <ListHeader text=group.0 />
                    {group.1.into_iter().map(|item| view! { <Entry item=item tab=tab /> }).collect_view()}
                </section>
            </For>
            <Show when=move || items().is_empty()>
                <div class="pl-inbox-empty">
                    <Icon icon=IconName::Bell size=IconSize::Xl3 color="gray.300" />
                    <p class="pl-text pl-text--sm" style="color:var(--fg-muted)">
                        {move || match tab {
                            InboxTab::Activity if state.filter.get() != InboxFilter::All => "Nothing matches this filter.",
                            InboxTab::Activity => "You're all caught up. New activity on your tasks shows up here.",
                            InboxTab::Archive => "Archived notifications show up here.",
                        }}
                    </p>
                </div>
            </Show>
        </div>
    }
}

/// The Inbox header (Activity tab: Filter + more actions).
#[component]
pub fn InboxHeader(tab: InboxTab) -> impl IntoView {
    let state = expect_context::<InboxState>();
    let navigate = use_navigate();
    view! {
        <div class="pl-inbox-header">
            {(tab == InboxTab::Activity)
                .then(|| {
                    view! {
                        <div class="pl-inbox-header__right">
                            <Menu placement=Placement::BottomStart>
                                <MenuTrigger slot>
                                    <Button variant=ButtonVariant::Ghost size=ButtonSize::Xs attr:aria-label="Filter notifications">
                                        <Icon icon=IconName::Filter />
                                        "Filter"
                                    </Button>
                                </MenuTrigger>
                                {InboxFilter::ALL
                                    .into_iter()
                                    .map(|(f, t)| {
                                        view! {
                                            <MenuItem on_select=move || state.filter.set(f) class="pl-menu-item--radio">
                                                <span class="pl-flex-1">{t}</span>
                                                <Show when=move || state.filter.get() == f>
                                                    <Icon icon=IconName::Check size=IconSize::Sm />
                                                </Show>
                                            </MenuItem>
                                        }
                                    })
                                    .collect_view()}
                            </Menu>
                            <Menu placement=Placement::BottomStart>
                                <MenuTrigger slot>
                                    <IconButton label="More actions" variant=ButtonVariant::Ghost size=ButtonSize::Sm class="pl-inbox-header__more">
                                        <Icon icon=IconName::DotsHorizontalRounded color="fg.muted" />
                                    </IconButton>
                                </MenuTrigger>
                                <MenuItem on_select=move || mark_read(state, None, true)>"Mark all as read"</MenuItem>
                                <MenuItem on_select=move || archive(state, None, true)>"Archive all"</MenuItem>
                                <MenuItem on_select={
                                    let navigate = navigate.clone();
                                    move || navigate("/settings/notifications", Default::default())
                                }>
                                    "Manage notifications"
                                </MenuItem>
                            </Menu>
                        </div>
                    }
                })}
        </div>
    }
}

/// Loading skeleton of the Inbox.
#[component]
pub fn InboxSkeleton() -> impl IntoView {
    view! {
        <div class="pl-inbox">
            <div class="pl-inbox__left">
                <div class="pl-inbox-header"></div>
                <div class="pl-flex-col" style="padding:var(--spacing-4) var(--spacing-6);gap:var(--spacing-3)">
                    {(0..4)
                        .map(|_| {
                            view! {
                                <Skeleton h="14px" w="120px" />
                                <Skeleton h="20px" w="240px" />
                                <Skeleton h="36px" w="90%" />
                                <Skeleton h="36px" w="90%" />
                            }
                        })
                        .collect_view()}
                </div>
            </div>
            <div class="pl-inbox__right"></div>
        </div>
    }
}
