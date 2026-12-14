//! The task drawer's bell: "Remind me" (presets, a custom date and time, the
//! pending reminders with Cancel) and "Mute notifications" for the task.

use chrono::{Datelike, Duration, NaiveDateTime, NaiveTime, Timelike};
use leptos::prelude::*;
use serde::Deserialize;
use serde_json::{Value, json};

use super::{graphql, load_muted, set_muted};
use crate::{
    api::gql,
    components::ui::{
        Button, ButtonSize, ButtonVariant, Icon, IconButton, IconName, IconSize, Palette,
        Placement, Popover, PopoverBody, PopoverTrigger, Switch, Tooltip, TooltipSize,
        dates::date_prefs, use_toasts,
    },
    features::task_detail::time::{local_to_iso, now, to_local},
    realtime::request_id,
    state::{entities::parse_time, global::GlobalState},
};

/// A pending reminder.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Reminder {
    pub id: String,
    pub task_id: String,
    pub remind_at: String,
    pub note: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RemindersData {
    my_task_reminders: Vec<Reminder>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CreatedData {
    create_task_reminder: Reminder,
}

/// "Tue, Nov 24, 9:00 am" in the viewer's formats.
pub fn reminder_label(s: &str) -> String {
    let Some(t) = parse_time(s).map(to_local) else {
        return String::new();
    };
    let p = date_prefs();
    format!(
        "{}, {}",
        crate::components::ui::dates::relative_day(t.date(), to_local(now()).date(), &p),
        p.time(t.time())
    )
}

/// The preset times offered (label, local time).
fn presets() -> Vec<(&'static str, NaiveDateTime)> {
    let local = to_local(now());
    let nine = NaiveTime::from_hms_opt(9, 0, 0).expect("valid time");
    let five = NaiveTime::from_hms_opt(17, 0, 0).expect("valid time");
    let mut out = vec![(
        "In 1 hour",
        (local + Duration::hours(1)).with_second(0).unwrap_or(local),
    )];
    if local.time() < NaiveTime::from_hms_opt(16, 0, 0).expect("valid time") {
        out.push(("Later today", local.date().and_time(five)));
    }
    out.push((
        "Tomorrow",
        (local.date() + Duration::days(1)).and_time(nine),
    ));
    let to_monday = (7 - local.weekday().num_days_from_monday() as i64) % 7;
    let monday = local.date() + Duration::days(if to_monday == 0 { 7 } else { to_monday });
    out.push(("Next week", monday.and_time(nine)));
    out
}

/// Bell button + popover for a task.
#[component]
pub fn TaskNotifyMenu(#[prop(into)] task_id: Signal<String>) -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let toasts = use_toasts();
    let open = RwSignal::new(false);
    let reminders = RwSignal::new(Vec::<Reminder>::new());
    let muted = RwSignal::new(false);
    let custom = RwSignal::new(String::new());
    let note = RwSignal::new(String::new());
    let busy = RwSignal::new(false);

    let load = move || {
        let id = task_id.get_untracked();
        if id.is_empty() {
            return;
        }
        load_muted(id.clone(), true, muted);
        leptos::task::spawn_local(async move {
            if let Ok(d) = gql::<RemindersData>(graphql::REMINDERS, json!({ "taskId": id })).await {
                reminders.set(d.my_task_reminders);
            }
        });
    };
    // Browser only: on open and when the task changes.
    Effect::new(move |_| {
        task_id.track();
        load();
    });
    Effect::new(move |_| {
        if open.get() {
            load();
        }
    });

    let create = move |at: NaiveDateTime| {
        let Some(ws) = untrack(|| g.workspace_id()) else {
            return;
        };
        let iso = local_to_iso(at);
        if parse_time(&iso).is_some_and(|t| t <= now()) {
            toasts.error("Pick a time in the future", "");
            return;
        }
        busy.set(true);
        let vars = json!({ "input": {
            "taskId": task_id.get_untracked(), "workspaceId": ws, "remindAt": iso,
            "note": note.get_untracked().trim(), "requestId": request_id(),
        } });
        leptos::task::spawn_local(async move {
            match gql::<CreatedData>(graphql::CREATE_REMINDER, vars).await {
                Ok(d) => {
                    let r = d.create_task_reminder;
                    toasts.success("Reminder set", reminder_label(&r.remind_at));
                    reminders.update(|v| {
                        v.push(r);
                        v.sort_by(|a, b| a.remind_at.cmp(&b.remind_at));
                    });
                    note.set(String::new());
                    custom.set(String::new());
                    open.set(false);
                }
                Err(e) => {
                    toasts.error("Couldn't set the reminder", e.to_string());
                }
            }
            busy.set(false);
        });
    };
    let cancel = move |id: String| {
        let before = reminders.get_untracked();
        reminders.update(|v| v.retain(|r| r.id != id));
        leptos::task::spawn_local(async move {
            if let Err(e) = gql::<Value>(
                graphql::DELETE_REMINDER,
                json!({ "input": { "id": id, "requestId": request_id() } }),
            )
            .await
            {
                reminders.set(before);
                toasts.error("Couldn't cancel the reminder", e.to_string());
            }
        });
    };
    let set_custom = move || {
        let v = custom.get_untracked();
        match NaiveDateTime::parse_from_str(&v, "%Y-%m-%dT%H:%M") {
            Ok(at) => create(at),
            Err(_) => {
                toasts.error("Pick a date and time", "");
            }
        }
    };

    view! {
        <Popover open=open placement=Placement::BottomEnd content_class="pl-notify-pop">
            <PopoverTrigger slot>
                <Tooltip
                    content=Signal::derive(move || {
                        if muted.get() {
                            "Notifications muted".to_owned()
                        } else if reminders.with(Vec::is_empty) {
                            "Remind me".to_owned()
                        } else {
                            format!("Reminder: {}", reminders.with(|v| reminder_label(&v[0].remind_at)))
                        }
                    })
                    size=TooltipSize::Md
                    open_delay=400
                >
                    <IconButton label="Reminders and notifications" variant=ButtonVariant::Ghost size=ButtonSize::Sm class="pl-notify-bell">
                        <span class="pl-notify-bell__icon" data-muted=move || muted.get().then_some("")>
                            <Icon icon=IconName::Bell color="fg.muted" />
                        </span>
                        <Show when=move || !reminders.with(Vec::is_empty)>
                            <span class="pl-notify-bell__dot"></span>
                        </Show>
                    </IconButton>
                </Tooltip>
            </PopoverTrigger>
            <PopoverBody>
                <div class="pl-notify-pop__section" data-testid="RemindMe">
                    <div class="pl-notify-pop__title">
                        <Icon icon=IconName::Time size=IconSize::Sm color="fg.muted" />
                        "Remind me"
                    </div>
                    <div class="pl-notify-pop__presets">
                        {presets()
                            .into_iter()
                            .map(|(label, at)| {
                                let p = date_prefs();
                                let hint = format!(
                                    "{} {}",
                                    crate::components::ui::dates::relative_day(at.date(), to_local(now()).date(), &p),
                                    p.time(at.time()),
                                );
                                view! {
                                    <button
                                        type="button"
                                        class="pl-notify-preset"
                                        disabled=move || busy.get()
                                        on:click=move |_| create(at)
                                    >
                                        <span>{label}</span>
                                        <span class="pl-notify-preset__hint">{hint}</span>
                                    </button>
                                }
                            })
                            .collect_view()}
                    </div>
                    <div class="pl-notify-pop__custom">
                        <input
                            type="datetime-local"
                            class="pl-notify-input"
                            aria-label="Custom reminder time"
                            prop:value=move || custom.get()
                            on:input=move |ev| custom.set(event_target_value(&ev))
                        />
                        <Button size=ButtonSize::Sm variant=ButtonVariant::Outline disabled=Signal::derive(move || busy.get() || custom.with(String::is_empty)) on:click=move |_| set_custom()>
                            "Set"
                        </Button>
                    </div>
                    <input
                        type="text"
                        class="pl-notify-input pl-notify-input--note"
                        placeholder="Note (optional)"
                        maxlength="500"
                        prop:value=move || note.get()
                        on:input=move |ev| note.set(event_target_value(&ev))
                    />
                    <Show when=move || !reminders.with(Vec::is_empty)>
                        <ul class="pl-notify-reminders" aria-label="Your reminders">
                            <For each=move || reminders.get() key=|r| r.id.clone() let:r>
                                {
                                    let id = r.id.clone();
                                    view! {
                                        <li class="pl-notify-reminder">
                                            <Icon icon=IconName::Time size=IconSize::Xs color="fg.muted" />
                                            <span class="pl-notify-reminder__when">{reminder_label(&r.remind_at)}</span>
                                            <span class="pl-notify-reminder__note">{r.note.clone()}</span>
                                            <button type="button" class="pl-notify-reminder__cancel" aria-label="Cancel reminder" on:click=move |_| cancel(id.clone())>
                                                <Icon icon=IconName::X size=IconSize::Xs color="fg.muted" />
                                            </button>
                                        </li>
                                    }
                                }
                            </For>
                        </ul>
                    </Show>
                </div>
                <div class="pl-notify-pop__section pl-notify-pop__mute">
                    <span>"Mute notifications about this task"</span>
                    <Switch
                        palette=Palette::Teal
                        label="Mute notifications about this task"
                        checked=muted
                        on_change=Callback::new(move |v: bool| set_muted(task_id.get_untracked(), v, muted))
                    />
                </div>
            </PopoverBody>
        </Popover>
    }
}
