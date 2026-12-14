//! Notifications: which events notify me in the Inbox and by email (the
//! server only creates / emails the types that are on), how often emails are
//! sent, muted tasks and projects, and desktop notifications for new Inbox
//! entries while Planio is open.

use leptos::prelude::*;
use planio_core::models::{
    EmailFrequency, InboxNotifications, InboxNotificationsPatch, PreferencesPatch,
};
use serde_json::{Value, json};

use super::{
    browser,
    state::use_prefs,
    widgets::{Row, Section},
};
use crate::{
    api::gql,
    components::ui::{Button, ButtonSize, ButtonVariant, Palette, Switch},
    features::notify::{graphql as nq, set_muted},
    state::{entities::EntityState, global::GlobalState},
};

type Getter = fn(&InboxNotifications) -> bool;
type Setter = fn(&mut InboxNotificationsPatch, bool);

/// `(label, hint, get, set)` per notification category.
const EVENTS: &[(&str, &str, Getter, Setter)] = &[
    (
        "Assigned to me",
        "Tasks assigned to me or unassigned from me.",
        |n| n.assigned,
        |p, v| p.assigned = Some(v),
    ),
    (
        "Mentions",
        "@mentions in task descriptions, comments and messages.",
        |n| n.mentions,
        |p, v| p.mentions = Some(v),
    ),
    (
        "Comments",
        "New comments on tasks I'm assigned to, created or follow.",
        |n| n.comments,
        |p, v| p.comments = Some(v),
    ),
    (
        "Task updates",
        "Tasks I follow are completed or their due date changes.",
        |n| n.task_updates,
        |p, v| p.task_updates = Some(v),
    ),
    (
        "Due dates",
        "My tasks due within a day, and overdue ones.",
        |n| n.due_soon,
        |p, v| p.due_soon = Some(v),
    ),
    (
        "Reminders",
        "Reminders I set with \"Remind me\".",
        |n| n.reminders,
        |p, v| p.reminders = Some(v),
    ),
    (
        "Likes",
        "Likes on my tasks and comments.",
        |n| n.likes,
        |p, v| p.likes = Some(v),
    ),
    (
        "Added to tasks and projects",
        "Added as a collaborator or to a project; invites I sent are accepted.",
        |n| n.membership,
        |p, v| p.membership = Some(v),
    ),
    (
        "Project updates",
        "Status updates and new tasks in my projects.",
        |n| n.project_updates,
        |p, v| p.project_updates = Some(v),
    ),
];

const FREQUENCIES: &[(EmailFrequency, &str, &str)] = &[
    (
        EmailFrequency::Instant,
        "Right away",
        "One email per notification, a couple of minutes later, unless I've read it in Planio by then.",
    ),
    (
        EmailFrequency::Hourly,
        "Hourly digest",
        "At most one email an hour with everything I haven't read.",
    ),
    (
        EmailFrequency::Daily,
        "Daily digest",
        "At most one email a day with everything I haven't read.",
    ),
    (EmailFrequency::Off, "Off", "No notification emails."),
];

#[component]
pub fn NotificationsTab() -> impl IntoView {
    let prefs = use_prefs();
    let g = expect_context::<GlobalState>();
    let permission = RwSignal::new(String::from("default"));
    // The permission is a browser fact: read it after hydration.
    Effect::new(move |_| permission.set(browser::permission()));
    let enabled = Signal::derive(move || prefs.prefs.with(|p| p.browser_notifications));
    let set_browser = move |on: bool| {
        prefs.update(PreferencesPatch {
            browser_notifications: Some(on),
            ..Default::default()
        });
        if on && permission.get_untracked() == "default" {
            browser::request_permission(move |p| permission.set(p));
        }
    };
    let email_off = Signal::derive(move || {
        prefs
            .prefs
            .with(|p| p.email_frequency == EmailFrequency::Off)
    });
    let email = move || {
        g.me.with(|m| m.as_ref().map(|m| m.email.clone()))
            .unwrap_or_default()
    };
    view! {
        <Section title="Notify me about" description="Turn a type off in the Inbox and Planio stops creating those notifications. Emails are sent for the Inbox notifications whose Email switch is on.">
            <div class="pl-notify-prefs" role="table" aria-label="Notification types">
                <div class="pl-notify-prefs__head" role="row">
                    <span role="columnheader"></span>
                    <span role="columnheader">"Inbox"</span>
                    <span role="columnheader">"Email"</span>
                </div>
                {EVENTS
                    .iter()
                    .map(|(label, hint, get, set)| {
                        let (get, set) = (*get, *set);
                        view! {
                            <div class="pl-notify-prefs__row" role="row">
                                <div class="pl-notify-prefs__label" role="cell">
                                    <span class="pl-settings__label">{*label}</span>
                                    <span class="pl-settings__hint">{*hint}</span>
                                </div>
                                <div role="cell">
                                    <Switch
                                        palette=Palette::Teal
                                        label=format!("{label} in the Inbox")
                                        checked=Signal::derive(move || prefs.prefs.with(|p| get(&p.inbox_notifications)))
                                        on_change=Callback::new(move |v: bool| {
                                            let mut n = InboxNotificationsPatch::default();
                                            set(&mut n, v);
                                            prefs.update(PreferencesPatch { inbox_notifications: n, ..Default::default() });
                                        })
                                    />
                                </div>
                                <div role="cell" data-disabled=move || email_off.get().then_some("")>
                                    <Switch
                                        palette=Palette::Teal
                                        label=format!("{label} by email")
                                        checked=Signal::derive(move || prefs.prefs.with(|p| get(&p.email_notifications) && get(&p.inbox_notifications)))
                                        on_change=Callback::new(move |v: bool| {
                                            let mut n = InboxNotificationsPatch::default();
                                            set(&mut n, v);
                                            prefs.update(PreferencesPatch { email_notifications: n, ..Default::default() });
                                        })
                                    />
                                </div>
                            </div>
                        }
                    })
                    .collect_view()}
            </div>
        </Section>
        <Section title="Email" description="How often Planio emails you about unread notifications.">
            <div class="pl-notify-freq" role="radiogroup" aria-label="Email frequency">
                {FREQUENCIES
                    .iter()
                    .map(|(f, label, hint)| {
                        let f = *f;
                        view! {
                            <label class="pl-notify-freq__option" data-checked=move || prefs.prefs.with(|p| p.email_frequency == f).then_some("")>
                                <input
                                    type="radio"
                                    name="email-frequency"
                                    prop:checked=move || prefs.prefs.with(|p| p.email_frequency == f)
                                    on:change=move |_| prefs.update(PreferencesPatch { email_frequency: Some(f), ..Default::default() })
                                />
                                <span class="pl-notify-freq__text">
                                    <span class="pl-settings__label">{*label}</span>
                                    <span class="pl-settings__hint">{*hint}</span>
                                </span>
                            </label>
                        }
                    })
                    .collect_view()}
            </div>
            <p class="pl-settings__hint">
                {move || {
                    let e = email();
                    if e.is_empty() { String::new() } else { format!("Emails go to {e}. Every email has a one-click unsubscribe link.") }
                }}
            </p>
        </Section>
        <MutedList />
        <Section title="Desktop notifications" description="Show a notification on this computer for new Inbox activity while Planio is open in a tab.">
            <Row label="Browser notifications" hint="The browser asks for permission when you turn this on.">
                <Switch palette=Palette::Teal label="Browser notifications" checked=enabled on_change=Callback::new(set_browser) />
            </Row>
            <p class="pl-settings__hint" data-testid="NotificationPermission">
                {move || match permission.get().as_str() {
                    "granted" => "Allowed in this browser.",
                    "denied" => "Blocked in this browser: allow notifications for this site in the browser's site settings.",
                    "unsupported" => "This browser doesn't support notifications.",
                    _ => "Not allowed yet in this browser.",
                }}
            </p>
            <div class="pl-settings__actions">
                <Show when=move || permission.get() == "default">
                    <Button
                        variant=ButtonVariant::Outline
                        size=ButtonSize::Sm
                        on:click=move |_| browser::request_permission(move |p| permission.set(p))
                    >
                        "Allow notifications"
                    </Button>
                </Show>
                <Button
                    variant=ButtonVariant::Outline
                    size=ButtonSize::Sm
                    disabled=Signal::derive(move || permission.get() != "granted")
                    on:click=move |_| browser::show("Planio", "Desktop notifications are working.", "/inbox")
                >
                    "Send a test notification"
                </Button>
            </div>
        </Section>
    }
}

/// Muted tasks and projects, with Unmute.
#[component]
fn MutedList() -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let e = expect_context::<EntityState>();
    let ids = RwSignal::new(Vec::<String>::new());
    Effect::new(move |_| {
        leptos::task::spawn_local(async move {
            if let Ok(v) = gql::<Value>(nq::MUTED_TARGETS, json!({})).await
                && let Some(list) = v.get("mutedNotificationTargets").and_then(Value::as_array)
            {
                ids.set(
                    list.iter()
                        .filter_map(|i| i.as_str().map(str::to_owned))
                        .collect(),
                );
            }
        });
    });
    let label = move |id: &str| {
        g.projects
            .with(id, |p| p.map(|p| format!("Project: {}", p.name)))
            .or_else(|| e.tasks.with(id, |t| t.map(|t| format!("Task: {}", t.name))))
            .unwrap_or_else(|| {
                if planio_core::id::table_for(id) == Some("projects") {
                    "A project".into()
                } else {
                    "A task".into()
                }
            })
    };
    view! {
        <Section title="Muted" description="You get no notifications about muted tasks and projects (mute from a task's bell or the project menu).">
            <Show
                when=move || !ids.with(Vec::is_empty)
                fallback=|| view! { <p class="pl-settings__hint">"Nothing is muted."</p> }
            >
                <ul class="pl-notify-muted">
                    <For each=move || ids.get() key=|id| id.clone() let:id>
                        {
                            let id2 = id.clone();
                            let muted = RwSignal::new(true);
                            Effect::new(move |_| {
                                if !muted.get() {
                                    let gone = id2.clone();
                                    ids.update(|v| v.retain(|x| *x != gone));
                                }
                            });
                            let target = id.clone();
                            view! {
                                <li class="pl-notify-muted__row">
                                    <span>{label(&id)}</span>
                                    <Button size=ButtonSize::Xs variant=ButtonVariant::Outline on:click=move |_| set_muted(target.clone(), false, muted)>
                                        "Unmute"
                                    </Button>
                                </li>
                            }
                        }
                    </For>
                </ul>
            </Show>
        </Section>
    }
}
