//! The task detail's work-management rows (Repeat, Time, rule activity) and
//! the repeat icon of list rows and board cards.

use chrono::{Datelike, NaiveDate};
use leptos::{prelude::*, task::spawn_local};
use planio_core::models::automation::{
    Frequency, MONTHS, MonthlyBy, RepeatRule, WEEKDAY_LONG, WEEKDAY_SHORT,
};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{
    fetch, graphql as q,
    icons::{Glyph, Glyph as GlyphIcon},
    mutate, use_automation,
};
use crate::{
    components::ui::{
        Button, ButtonSize, ButtonVariant, Palette, Placement, Popover, PopoverTrigger,
        dates::{date_prefs, format_created_at, tz_offset},
    },
    features::task_detail::{data::Cmd, form::Row, time as dtime},
    realtime::request_id,
    state::global::GlobalState,
};

/// `TaskRepeat` as the app reads it.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Repeat {
    pub id: String,
    pub task_id: String,
    pub mode: String,
    pub rule: Value,
    pub summary: String,
    pub time_zone: String,
    pub anchor_date: String,
    pub copy_subtasks: bool,
    pub until_date: Option<String>,
    pub max_count: Option<i32>,
    pub occurrences: i32,
    pub upcoming: Vec<String>,
}

/// The repeat icon on list rows and board cards (repeating tasks only).
#[component]
pub fn RepeatIcon(#[prop(into)] task_id: String) -> impl IntoView {
    let s = use_automation();
    let id = StoredValue::new(task_id);
    move || {
        s.repeating.with(|r| r.contains(&id.get_value())).then(|| {
            view! {
                <span class="pl-auto-repeat-icon" title="Repeats">
                    <GlyphIcon glyph=Glyph::Repeat size=12 />
                </span>
            }
        })
    }
}

/// Rows added to the task detail form under the due date: Repeat, Time and
/// what rules did to the task.
#[component]
pub fn TaskAutomationFields(#[prop(into)] task_id: Signal<String>) -> impl IntoView {
    view! {
        <RepeatRow task_id=task_id />
        <super::time::TaskTimeRow task_id=task_id />
        <RuleActivity task_id=task_id />
    }
}

/// Editable draft of a repeat rule.
#[derive(Clone, Copy)]
struct Draft {
    /// NONE, DAILY, WEEKDAYS, WEEKLY, MONTHLY, YEARLY, CUSTOM.
    preset: RwSignal<String>,
    frequency: RwSignal<Frequency>,
    interval: RwSignal<String>,
    weekdays: RwSignal<Vec<u8>>,
    /// DAY or NTH.
    monthly_by: RwSignal<String>,
    day: RwSignal<String>,
    nth: RwSignal<i32>,
    nth_weekday: RwSignal<u8>,
    month: RwSignal<u32>,
    /// NEVER, DATE, COUNT.
    ends: RwSignal<String>,
    until: RwSignal<String>,
    count: RwSignal<String>,
    mode: RwSignal<String>,
    copy_subtasks: RwSignal<bool>,
}

impl Draft {
    fn new() -> Self {
        Self {
            preset: RwSignal::new("NONE".into()),
            frequency: RwSignal::new(Frequency::Weekly),
            interval: RwSignal::new("1".into()),
            weekdays: RwSignal::new(Vec::new()),
            monthly_by: RwSignal::new("DAY".into()),
            day: RwSignal::new("1".into()),
            nth: RwSignal::new(1),
            nth_weekday: RwSignal::new(0),
            month: RwSignal::new(1),
            ends: RwSignal::new("NEVER".into()),
            until: RwSignal::new(String::new()),
            count: RwSignal::new("5".into()),
            mode: RwSignal::new("ON_COMPLETE".into()),
            copy_subtasks: RwSignal::new(true),
        }
    }

    /// Reset from the saved repeat (or defaults from the anchor date).
    fn load(&self, r: Option<&Repeat>, anchor: NaiveDate) {
        let wd = anchor.weekday().num_days_from_monday() as u8;
        self.weekdays.set(vec![wd]);
        self.day.set(anchor.day().to_string());
        self.nth.set(((anchor.day() - 1) / 7 + 1).min(4) as i32);
        self.nth_weekday.set(wd);
        self.month.set(anchor.month());
        self.interval.set("1".into());
        self.monthly_by.set("DAY".into());
        self.ends.set("NEVER".into());
        self.until.set(String::new());
        self.count.set("5".into());
        self.mode.set("ON_COMPLETE".into());
        self.copy_subtasks.set(true);
        let Some(r) = r else {
            self.preset.set("NONE".into());
            return;
        };
        let Ok(rule) = serde_json::from_value::<RepeatRule>(r.rule.clone()) else {
            self.preset.set("NONE".into());
            return;
        };
        self.frequency.set(rule.frequency);
        self.interval.set(rule.interval.max(1).to_string());
        if !rule.weekdays.is_empty() {
            self.weekdays.set(rule.weekdays.clone());
        }
        match rule.monthly {
            Some(MonthlyBy::DayOfMonth { day }) => {
                self.monthly_by.set("DAY".into());
                self.day.set(day.to_string());
            }
            Some(MonthlyBy::NthWeekday { nth, weekday }) => {
                self.monthly_by.set("NTH".into());
                self.nth.set(nth);
                self.nth_weekday.set(weekday);
            }
            None => {}
        }
        if let Some(m) = rule.month {
            self.month.set(m);
        }
        self.preset
            .set(rule.preset.clone().unwrap_or_else(|| "CUSTOM".into()));
        if let Some(u) = &r.until_date {
            self.ends.set("DATE".into());
            self.until.set(u.clone());
        } else if let Some(c) = r.max_count {
            self.ends.set("COUNT".into());
            self.count.set(c.to_string());
        }
        self.mode.set(r.mode.clone());
        self.copy_subtasks.set(r.copy_subtasks);
    }

    /// The rule (`None` for "Doesn't repeat").
    fn rule(&self) -> Option<RepeatRule> {
        let preset = self.preset.get();
        let mut r = match preset.as_str() {
            "NONE" => return None,
            "DAILY" => RepeatRule::of(Frequency::Daily),
            "WEEKDAYS" => {
                let mut r = RepeatRule::of(Frequency::Weekly);
                r.weekdays = vec![0, 1, 2, 3, 4];
                r
            }
            "WEEKLY" => RepeatRule::of(Frequency::Weekly),
            "MONTHLY" => RepeatRule::of(Frequency::Monthly),
            "YEARLY" => RepeatRule::of(Frequency::Yearly),
            _ => {
                let mut r = RepeatRule::of(self.frequency.get());
                r.interval = self
                    .interval
                    .get()
                    .trim()
                    .parse()
                    .unwrap_or(1)
                    .clamp(1, 365);
                r
            }
        };
        r.preset = Some(preset.clone());
        match r.frequency {
            Frequency::Weekly if preset != "WEEKDAYS" => {
                let mut d = self.weekdays.get();
                d.sort_unstable();
                r.weekdays = d;
            }
            Frequency::Monthly | Frequency::Yearly => {
                r.monthly = Some(if self.monthly_by.get() == "NTH" {
                    MonthlyBy::NthWeekday {
                        nth: self.nth.get(),
                        weekday: self.nth_weekday.get(),
                    }
                } else {
                    MonthlyBy::DayOfMonth {
                        day: self.day.get().trim().parse().unwrap_or(1).clamp(1, 31),
                    }
                });
                if r.frequency == Frequency::Yearly {
                    r.month = Some(self.month.get());
                }
            }
            _ => {}
        }
        Some(r)
    }
}

/// The task's due day in the browser's zone, else today.
fn anchor_of(cmd: Cmd, task_id: &str) -> NaiveDate {
    cmd.e
        .tasks
        .with(task_id, |t| {
            t.and_then(|t| {
                let s = if t.due_time.is_empty() {
                    &t.due_date
                } else {
                    &t.due_time
                };
                crate::state::entities::parse_time(s).map(|d| dtime::to_local(d).date())
            })
        })
        .unwrap_or_else(dtime::today)
}

#[component]
fn RepeatRow(task_id: Signal<String>) -> impl IntoView {
    let cmd = expect_context::<Cmd>();
    let g = expect_context::<GlobalState>();
    let s = use_automation();
    let repeat = RwSignal::new(None::<Repeat>);
    let open = RwSignal::new(false);
    let draft = Draft::new();
    let preview = RwSignal::new(Vec::<String>::new());
    let saving = RwSignal::new(false);

    // Load, and re-read when the task starts / stops repeating elsewhere.
    Effect::new(move |_| {
        let id = task_id.get();
        let _flag = s.repeating.with(|r| r.contains(&id));
        if id.is_empty() {
            return;
        }
        spawn_local(async move {
            if let Ok(r) =
                fetch::<Option<Repeat>>(q::TASK_REPEAT, "taskRepeat", json!({ "t": id })).await
                && task_id.get_untracked() == id
            {
                repeat.try_set(r);
            }
        });
    });
    // Opening the editor starts from the saved rule.
    Effect::new(move |_| {
        if open.get() {
            let id = task_id.get_untracked();
            draft.load(repeat.get_untracked().as_ref(), anchor_of(cmd, &id));
        }
    });
    // Preview of the next dates.
    Effect::new(move |_| {
        if !open.get() {
            return;
        }
        let Some(rule) = draft.rule() else {
            preview.set(Vec::new());
            return;
        };
        let from = anchor_of(cmd, &task_id.get_untracked());
        let until = (draft.ends.get() == "DATE")
            .then(|| draft.until.get())
            .filter(|u| !u.is_empty());
        let count = (draft.ends.get() == "COUNT")
            .then(|| draft.count.get().trim().parse::<i32>().ok())
            .flatten();
        let vars = json!({ "rule": rule, "from": from.format("%Y-%m-%d").to_string(), "untilDate": until, "maxCount": count });
        spawn_local(async move {
            if let Ok(v) = fetch::<Vec<String>>(q::REPEAT_PREVIEW, "repeatPreview", vars).await {
                preview.try_set(v);
            }
        });
    });

    let save = move || {
        let Some(ws) = g.workspace_id() else { return };
        let id = task_id.get_untracked();
        let prev = repeat.get_untracked();
        let was = s.repeating.with_untracked(|r| r.contains(&id));
        match draft.rule() {
            None => {
                // Optimistic: drop it now, put it back on failure.
                repeat.set(None);
                s.repeating.update(|r| {
                    r.remove(&id);
                });
                open.set(false);
                spawn_local(async move {
                    let ok = mutate::<bool>(
                        q::CLEAR_TASK_REPEAT,
                        "clearTaskRepeat",
                        json!({ "i": { "taskId": id, "workspaceId": ws, "requestId": request_id() } }),
                        "Couldn't stop the task repeating",
                    )
                    .await
                    .is_some();
                    if !ok {
                        repeat.try_set(prev);
                        if was {
                            s.repeating.update(|r| {
                                r.insert(id);
                            });
                        }
                    }
                });
            }
            Some(rule) => {
                let until = (draft.ends.get_untracked() == "DATE")
                    .then(|| draft.until.get_untracked())
                    .filter(|u| !u.is_empty());
                let count = (draft.ends.get_untracked() == "COUNT")
                    .then(|| draft.count.get_untracked().trim().parse::<i32>().ok())
                    .flatten();
                let anchor = anchor_of(cmd, &id);
                // Optimistic summary.
                repeat.set(Some(Repeat {
                    task_id: id.clone(),
                    summary: rule.summary(anchor),
                    rule: serde_json::to_value(&rule).unwrap_or_default(),
                    mode: draft.mode.get_untracked(),
                    ..prev.clone().unwrap_or_default()
                }));
                s.repeating.update(|r| {
                    r.insert(id.clone());
                });
                saving.set(true);
                let vars = json!({ "i": {
                    "taskId": id, "workspaceId": ws, "mode": draft.mode.get_untracked(), "rule": rule,
                    "untilDate": until, "maxCount": count, "copySubtasks": draft.copy_subtasks.get_untracked(),
                    "timeZone": super::browser_time_zone(), "requestId": request_id(),
                } });
                open.set(false);
                spawn_local(async move {
                    match mutate::<Repeat>(
                        q::SET_TASK_REPEAT,
                        "setTaskRepeat",
                        vars,
                        "Couldn't save the repeat",
                    )
                    .await
                    {
                        Some(r) => {
                            repeat.try_set(Some(r));
                        }
                        None => {
                            repeat.try_set(prev);
                            if !was {
                                s.repeating.update(|r| {
                                    r.remove(&id);
                                });
                            }
                        }
                    }
                    saving.try_set(false);
                });
            }
        }
    };

    let label = move || {
        repeat.with(|r| match r {
            Some(r) if !r.summary.is_empty() => {
                let mode = if r.mode == "SCHEDULE" {
                    " · on schedule"
                } else {
                    ""
                };
                Some(format!("{}{mode}", r.summary))
            }
            _ => None,
        })
    };
    let has_due = move || {
        cmd.e.tasks.with(&task_id.get(), |t| {
            t.is_some_and(|t| !t.due_date.is_empty())
        })
    };

    view! {
        <Row label="Repeat">
            <Popover placement=Placement::BottomStart open=open auto_width=true content_class="pl-auto-repeat-pop">
                <PopoverTrigger slot>
                    <span class="pl-button pl-button--ghost pl-button--sm pl-td-field-button" role="button" data-testid="RepeatButton">
                        <GlyphIcon glyph=Glyph::Repeat size=16 class="pl-auto-muted" />
                        {move || match label() {
                            Some(l) => view! { <span class="pl-auto-repeat-label">{l}</span> }.into_any(),
                            None => view! { <span class="pl-td-field-button__text--muted">"Doesn't repeat"</span> }.into_any(),
                        }}
                    </span>
                </PopoverTrigger>
                <div class="pl-auto-repeat" data-testid="RepeatEditor">
                    <div class="pl-auto-repeat__title">"Repeat"</div>
                    <select
                        class="pl-auto-select"
                        aria-label="Repeat"
                        prop:value=move || draft.preset.get()
                        on:change=move |ev| draft.preset.set(event_target_value(&ev))
                    >
                        <option value="NONE">"Doesn't repeat"</option>
                        <option value="DAILY">"Daily"</option>
                        <option value="WEEKDAYS">"Weekdays (Mon–Fri)"</option>
                        <option value="WEEKLY">"Weekly"</option>
                        <option value="MONTHLY">"Monthly"</option>
                        <option value="YEARLY">"Yearly"</option>
                        <option value="CUSTOM">"Custom…"</option>
                    </select>
                    <Show when=move || draft.preset.get() == "CUSTOM">
                        <div class="pl-auto-repeat__line">
                            <span>"Every"</span>
                            <input
                                class="pl-auto-input pl-auto-input--num"
                                type="number"
                                min="1"
                                max="365"
                                aria-label="Interval"
                                prop:value=move || draft.interval.get()
                                on:input=move |ev| draft.interval.set(event_target_value(&ev))
                            />
                            <select
                                class="pl-auto-select"
                                aria-label="Unit"
                                prop:value=move || format!("{:?}", draft.frequency.get())
                                on:change=move |ev| {
                                    draft.frequency.set(match event_target_value(&ev).as_str() {
                                        "Daily" => Frequency::Daily,
                                        "Monthly" => Frequency::Monthly,
                                        "Yearly" => Frequency::Yearly,
                                        _ => Frequency::Weekly,
                                    })
                                }
                            >
                                <option value="Daily">"days"</option>
                                <option value="Weekly">"weeks"</option>
                                <option value="Monthly">"months"</option>
                                <option value="Yearly">"years"</option>
                            </select>
                        </div>
                    </Show>
                    // Weekly: which days.
                    <Show when=move || {
                        let p = draft.preset.get();
                        p == "WEEKLY" || (p == "CUSTOM" && draft.frequency.get() == Frequency::Weekly)
                    }>
                        <div class="pl-auto-weekdays" role="group" aria-label="Days of the week">
                            {(0u8..7).map(|d| {
                                let on = move || draft.weekdays.with(|w| w.contains(&d));
                                view! {
                                    <button
                                        type="button"
                                        class="pl-auto-weekday"
                                        aria-pressed=move || on().to_string()
                                        title=WEEKDAY_LONG[d as usize]
                                        on:click=move |_| draft.weekdays.update(|w| {
                                            if w.contains(&d) {
                                                if w.len() > 1 { w.retain(|x| *x != d); }
                                            } else {
                                                w.push(d);
                                            }
                                        })
                                    >
                                        {&WEEKDAY_SHORT[d as usize][..2]}
                                    </button>
                                }
                            }).collect_view()}
                        </div>
                    </Show>
                    // Monthly / yearly: by date or nth weekday.
                    <Show when=move || {
                        let p = draft.preset.get();
                        p == "MONTHLY" || p == "YEARLY"
                            || (p == "CUSTOM" && matches!(draft.frequency.get(), Frequency::Monthly | Frequency::Yearly))
                    }>
                        <div class="pl-auto-repeat__stack">
                            <Show when=move || draft.preset.get() == "YEARLY" || draft.frequency.get() == Frequency::Yearly && draft.preset.get() == "CUSTOM">
                                <label class="pl-auto-repeat__line">
                                    <span>"In"</span>
                                    <select
                                        class="pl-auto-select"
                                        aria-label="Month"
                                        prop:value=move || draft.month.get().to_string()
                                        on:change=move |ev| draft.month.set(event_target_value(&ev).parse().unwrap_or(1))
                                    >
                                        {(1u32..=12).map(|m| view! { <option value=m.to_string()>{MONTHS[(m - 1) as usize]}</option> }).collect_view()}
                                    </select>
                                </label>
                            </Show>
                            <label class="pl-auto-repeat__line">
                                <input
                                    type="radio"
                                    name="pl-auto-monthly"
                                    prop:checked=move || draft.monthly_by.get() == "DAY"
                                    on:change=move |_| draft.monthly_by.set("DAY".into())
                                />
                                <span>"On day"</span>
                                <input
                                    class="pl-auto-input pl-auto-input--num"
                                    type="number"
                                    min="1"
                                    max="31"
                                    aria-label="Day of the month"
                                    prop:value=move || draft.day.get()
                                    on:input=move |ev| {
                                        draft.day.set(event_target_value(&ev));
                                        draft.monthly_by.set("DAY".into());
                                    }
                                />
                            </label>
                            <label class="pl-auto-repeat__line">
                                <input
                                    type="radio"
                                    name="pl-auto-monthly"
                                    prop:checked=move || draft.monthly_by.get() == "NTH"
                                    on:change=move |_| draft.monthly_by.set("NTH".into())
                                />
                                <span>"On the"</span>
                                <select
                                    class="pl-auto-select"
                                    aria-label="Which week"
                                    prop:value=move || draft.nth.get().to_string()
                                    on:change=move |ev| {
                                        draft.nth.set(event_target_value(&ev).parse().unwrap_or(1));
                                        draft.monthly_by.set("NTH".into());
                                    }
                                >
                                    <option value="1">"1st"</option>
                                    <option value="2">"2nd"</option>
                                    <option value="3">"3rd"</option>
                                    <option value="4">"4th"</option>
                                    <option value="-1">"last"</option>
                                </select>
                                <select
                                    class="pl-auto-select"
                                    aria-label="Weekday"
                                    prop:value=move || draft.nth_weekday.get().to_string()
                                    on:change=move |ev| {
                                        draft.nth_weekday.set(event_target_value(&ev).parse().unwrap_or(0));
                                        draft.monthly_by.set("NTH".into());
                                    }
                                >
                                    {(0u8..7).map(|d| view! { <option value=d.to_string()>{WEEKDAY_LONG[d as usize]}</option> }).collect_view()}
                                </select>
                            </label>
                        </div>
                    </Show>
                    <Show when=move || draft.preset.get() != "NONE">
                        <div class="pl-auto-repeat__section">"Ends"</div>
                        <div class="pl-auto-repeat__stack">
                            <label class="pl-auto-repeat__line">
                                <input type="radio" name="pl-auto-ends" prop:checked=move || draft.ends.get() == "NEVER" on:change=move |_| draft.ends.set("NEVER".into()) />
                                <span>"Never"</span>
                            </label>
                            <label class="pl-auto-repeat__line">
                                <input type="radio" name="pl-auto-ends" prop:checked=move || draft.ends.get() == "DATE" on:change=move |_| draft.ends.set("DATE".into()) />
                                <span>"On"</span>
                                <input
                                    class="pl-auto-input"
                                    type="date"
                                    aria-label="End date"
                                    prop:value=move || draft.until.get()
                                    on:input=move |ev| {
                                        draft.until.set(event_target_value(&ev));
                                        draft.ends.set("DATE".into());
                                    }
                                />
                            </label>
                            <label class="pl-auto-repeat__line">
                                <input type="radio" name="pl-auto-ends" prop:checked=move || draft.ends.get() == "COUNT" on:change=move |_| draft.ends.set("COUNT".into()) />
                                <span>"After"</span>
                                <input
                                    class="pl-auto-input pl-auto-input--num"
                                    type="number"
                                    min="1"
                                    max="1000"
                                    aria-label="Occurrences"
                                    prop:value=move || draft.count.get()
                                    on:input=move |ev| {
                                        draft.count.set(event_target_value(&ev));
                                        draft.ends.set("COUNT".into());
                                    }
                                />
                                <span>"occurrences"</span>
                            </label>
                        </div>
                        <div class="pl-auto-repeat__section">"Create the next one"</div>
                        <div class="pl-auto-repeat__stack">
                            <label class="pl-auto-repeat__line">
                                <input type="radio" name="pl-auto-mode" prop:checked=move || draft.mode.get() == "ON_COMPLETE" on:change=move |_| draft.mode.set("ON_COMPLETE".into()) />
                                <span>"When this one is completed"</span>
                            </label>
                            <label class="pl-auto-repeat__line">
                                <input type="radio" name="pl-auto-mode" prop:checked=move || draft.mode.get() == "SCHEDULE" on:change=move |_| draft.mode.set("SCHEDULE".into()) />
                                <span>"On schedule (on its due day)"</span>
                            </label>
                            <label class="pl-auto-repeat__line">
                                <input type="checkbox" prop:checked=move || draft.copy_subtasks.get() on:change=move |ev| draft.copy_subtasks.set(event_target_checked(&ev)) />
                                <span>"Copy subtasks"</span>
                            </label>
                        </div>
                        <div class="pl-auto-repeat__preview" data-testid="RepeatPreview">
                            {move || {
                                let p = date_prefs();
                                let days: Vec<String> = preview
                                    .get()
                                    .iter()
                                    .filter_map(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok())
                                    .map(|d| p.short_date(d))
                                    .collect();
                                if days.is_empty() {
                                    "No more dates".to_owned()
                                } else {
                                    format!("Next: {}", days.join(" · "))
                                }
                            }}
                        </div>
                        <Show when=move || !has_due()>
                            <div class="pl-auto-hint">"No due date yet: dates count from today."</div>
                        </Show>
                    </Show>
                    <div class="pl-auto-repeat__footer">
                        <span class="pl-auto-hint">
                            {move || repeat.with(|r| r.as_ref().map(|r| format!("Time zone: {}", r.time_zone)).unwrap_or_default())}
                        </span>
                        <Button variant=ButtonVariant::Ghost size=ButtonSize::Sm on:click=move |_| open.set(false)>"Cancel"</Button>
                        <Button palette=Palette::Teal size=ButtonSize::Sm loading=saving on:click=move |_| save()>"Save"</Button>
                    </div>
                </div>
            </Popover>
        </Row>
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Activity {
    id: String,
    rule_name: String,
    changes: Vec<String>,
    created_at: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Attribution {
    task_feed_id: String,
    rule_name: String,
}

/// "Rule: <name> · Moved to Done" lines (newest three), and the comment
/// attributions the feed shows.
#[component]
fn RuleActivity(task_id: Signal<String>) -> impl IntoView {
    let cmd = expect_context::<Cmd>();
    let s = use_automation();
    let items = RwSignal::new(Vec::<Activity>::new());
    let show_all = RwSignal::new(false);
    // Re-read when the task changes (rules change it) or gets comments.
    let version = Memo::new(move |_| {
        let id = task_id.get();
        let t = cmd.e.tasks.with(&id, |t| t.map(|t| t.updated_at.clone()));
        let feeds = cmd
            .e
            .task_feeds
            .all()
            .into_iter()
            .filter(|f| f.task_id == id)
            .count();
        let tags = cmd
            .e
            .task_tags
            .all()
            .into_iter()
            .filter(|f| f.task_id == id)
            .count();
        let sections = cmd
            .e
            .project_tasks
            .all()
            .into_iter()
            .filter(|p| p.task_id == id)
            .map(|p| p.project_task_section_id)
            .collect::<Vec<_>>();
        (id, t, feeds, tags, sections)
    });
    Effect::new(move |_| {
        let (id, ..) = version.get();
        if id.is_empty() {
            return;
        }
        spawn_local(async move {
            if let Ok(v) = crate::api::gql::<Value>(q::TASK_RULE_ACTIVITY, json!({ "t": id })).await
            {
                let acts: Vec<Activity> =
                    serde_json::from_value(v["taskRuleActivity"].clone()).unwrap_or_default();
                let attrs: Vec<Attribution> =
                    serde_json::from_value(v["ruleCommentAttributions"].clone())
                        .unwrap_or_default();
                if task_id.get_untracked() == id {
                    items.try_set(acts);
                }
                s.rule_comments.update(|m| {
                    for a in attrs {
                        m.insert(a.task_feed_id, a.rule_name);
                    }
                });
            }
        });
    });
    view! {
        <Show when=move || !items.with(Vec::is_empty)>
            <Row label="Rules" class="pl-td-row--top">
                <div class="pl-auto-activity" data-testid="RuleActivity">
                    {move || {
                        let all = items.get();
                        let n = if show_all.get() { all.len() } else { all.len().min(3) };
                        all.into_iter().take(n).map(|a| {
                            let when = format_created_at(&a.created_at, tz_offset());
                            view! {
                                <div class="pl-auto-activity__item">
                                    <GlyphIcon glyph=Glyph::Bolt size=12 class="pl-auto-bolt" />
                                    <span class="pl-auto-activity__rule">{format!("Rule: {}", a.rule_name)}</span>
                                    <span class="pl-auto-activity__changes">{a.changes.join(", ")}</span>
                                    <span class="pl-auto-activity__when">{when}</span>
                                </div>
                            }
                        }).collect_view()
                    }}
                    <Show when=move || items.with(|i| i.len() > 3) && !show_all.get()>
                        <button type="button" class="pl-auto-link" on:click=move |_| show_all.set(true)>"Show all"</button>
                    </Show>
                </div>
            </Row>
        </Show>
    }
}
