//! The task drawer's activity: "Comments" (the feed) or "All activity" (the
//! task's change history from `taskHistory`, merged with comment summaries).
//! The history re-reads itself on `taskHistoryChanged`.

use leptos::prelude::*;
use serde::Deserialize;
use serde_json::{Value, json};

use super::graphql;
use crate::{
    api::gql,
    components::ui::{Avatar, AvatarSize, Icon, IconName, IconSize, dates::date_prefs},
    features::task_detail::{
        Ctx,
        time::{format_feed_created_at, to_local},
    },
    realtime::use_subscription,
    state::{
        entities::{EntityState, parse_time},
        global::GlobalState,
    },
};

/// One `taskHistory` entry.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct HistoryEntry {
    pub id: String,
    pub actor_id: Option<String>,
    pub field: String,
    pub old_value: Option<Value>,
    pub new_value: Option<Value>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct HistoryData {
    task_history: Vec<HistoryEntry>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ChangedData {
    #[allow(dead_code)]
    task_history_changed: String,
}

fn name_of(v: &Option<Value>) -> String {
    v.as_ref()
        .and_then(|v| v.get("name"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

fn str_of(v: &Option<Value>) -> String {
    v.as_ref()
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

fn date_label(s: &str) -> String {
    let Some(t) = parse_time(s).map(to_local) else {
        return String::new();
    };
    date_prefs().long_date(t.date())
}

/// Text of a ProseMirror document, mentions as `@Name`, paragraphs as lines.
fn plain_text(doc: &Value) -> String {
    fn walk(n: &Value, out: &mut String) {
        match n.get("type").and_then(Value::as_str) {
            Some("text") => out.push_str(n.get("text").and_then(Value::as_str).unwrap_or_default()),
            Some("mention") => {
                out.push('@');
                out.push_str(
                    n.get("attrs")
                        .and_then(|a| a.get("label"))
                        .and_then(Value::as_str)
                        .unwrap_or_default(),
                );
            }
            Some("hardBreak") => out.push('\n'),
            _ => {}
        }
        if let Some(c) = n.get("content").and_then(Value::as_array) {
            for child in c {
                walk(child, out);
            }
            if n.get("type").and_then(Value::as_str) == Some("paragraph") {
                out.push('\n');
            }
        }
    }
    let mut out = String::new();
    walk(doc, &mut out);
    out.trim().to_owned()
}

fn quoted(s: &str) -> String {
    format!("“{s}”")
}

/// What a history entry says (after the actor's name).
pub fn describe(h: &HistoryEntry) -> String {
    let (old, new) = (&h.old_value, &h.new_value);
    match h.field.as_str() {
        "created" => "created this task".into(),
        "name" if str_of(old).is_empty() => format!("named this task {}", quoted(&str_of(new))),
        "name" => format!("renamed this task to {}", quoted(&str_of(new))),
        "description" if str_of(new).is_empty() => "cleared the description".into(),
        "description" => "changed the description".into(),
        "assignee" if new.is_none() => format!("unassigned {}", name_of(old)),
        "assignee" => format!("assigned this task to {}", name_of(new)),
        "dueDate" => match new {
            None => "removed the due date".into(),
            Some(v) => {
                let t = v
                    .get("dueTime")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .or_else(|| v.get("dueDate").and_then(Value::as_str))
                    .unwrap_or_default();
                let mut out = format!("changed the due date to {}", date_label(t));
                if let Some(time) = v.get("dueTime").and_then(Value::as_str)
                    && let Some(local) = parse_time(time).map(to_local)
                {
                    out.push_str(&format!(" at {}", date_prefs().time(local.time())));
                }
                out
            }
        },
        "startDate" if str_of(new).is_empty() => "removed the start date".into(),
        "startDate" => format!("changed the start date to {}", date_label(&str_of(new))),
        "completed" => {
            if new.as_ref().and_then(Value::as_bool) == Some(true) {
                "marked this task complete".into()
            } else {
                "marked this task incomplete".into()
            }
        }
        "priority" if new.is_none() => "removed the priority".into(),
        "priority" => format!("set the priority to {}", name_of(new)),
        "parent" if new.is_none() => format!("removed this task from {}", name_of(old)),
        "parent" => format!("made this a subtask of {}", name_of(new)),
        "kind" => format!(
            "changed this task to a {}",
            str_of(new).to_lowercase().replace('_', " ")
        ),
        "project" => match (old, new) {
            (None, Some(_)) => format!("added this task to {}", name_of(new)),
            (Some(_), None) => format!("removed this task from {}", name_of(old)),
            _ => format!("moved this task from {} to {}", name_of(old), name_of(new)),
        },
        "section" => {
            let section = new
                .as_ref()
                .and_then(|v| v.get("sectionName"))
                .and_then(Value::as_str)
                .unwrap_or_default();
            format!("moved this task to {} in {}", quoted(section), name_of(new))
        }
        "tag" if new.is_none() => format!("removed the tag {}", name_of(old)),
        "tag" => format!("added the tag {}", name_of(new)),
        "deleted" => "deleted this task".into(),
        "restored" => "restored this task".into(),
        other => format!("changed {other}"),
    }
}

/// One row of the "All activity" timeline.
#[derive(Clone, PartialEq)]
struct Row {
    key: String,
    at: String,
    actor: String,
    text: String,
    detail: Option<String>,
    comment: bool,
}

/// The feed with its Comments / All activity switch (replaces the plain feed).
#[component]
pub fn TaskActivity() -> impl IntoView {
    let ctx = expect_context::<Ctx>();
    let all = RwSignal::new(false);
    view! {
        <div class="pl-td-activity">
            <div class="pl-td-activity__switch" role="tablist" aria-label="Task activity">
                <button type="button" role="tab" class="pl-td-activity__tab" aria-selected=move || (!all.get()).to_string() on:click=move |_| all.set(false)>
                    "Comments"
                </button>
                <button type="button" role="tab" class="pl-td-activity__tab" aria-selected=move || all.get().to_string() on:click=move |_| all.set(true)>
                    "All activity"
                </button>
            </div>
            <Show when=move || all.get() fallback=|| view! { <crate::features::task_detail::feed::FeedList /> }>
                <History task_id=ctx.task_id />
            </Show>
        </div>
    }
}

/// The task's history merged with its comments, oldest first.
#[component]
pub fn History(#[prop(into)] task_id: Signal<String>) -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let e = expect_context::<EntityState>();
    let entries = RwSignal::new(Vec::<HistoryEntry>::new());
    let loaded = RwSignal::new(false);
    let version = RwSignal::new(0u32);
    Effect::new(move |_| {
        let id = task_id.get();
        version.track();
        if id.is_empty() {
            return;
        }
        leptos::task::spawn_local(async move {
            match gql::<HistoryData>(graphql::TASK_HISTORY, json!({ "taskId": id })).await {
                Ok(d) => entries.set(d.task_history),
                Err(err) => leptos::logging::warn!("taskHistory: {err}"),
            }
            loaded.set(true);
        });
    });
    use_subscription::<ChangedData, _, _>(
        graphql::TASK_HISTORY_CHANGED,
        move || {
            let id = task_id.get();
            (!id.is_empty()).then(|| json!({ "taskId": id }))
        },
        move |_| version.update(|v| *v += 1),
    );
    let rows = Memo::new(move |_| {
        let id = task_id.get();
        let person = |pid: &str| {
            g.person(pid)
                .map(|p| p.name)
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| "Someone".into())
        };
        let mut rows: Vec<Row> = entries
            .get()
            .into_iter()
            .map(|h| Row {
                key: h.id.clone(),
                at: h.created_at.clone(),
                actor: h.actor_id.clone().unwrap_or_default(),
                text: format!(
                    "{} {}",
                    h.actor_id
                        .as_deref()
                        .map(person)
                        .unwrap_or_else(|| "Planio".into()),
                    describe(&h)
                ),
                detail: (h.field == "description")
                    .then(|| str_of(&h.new_value))
                    .filter(|s| !s.is_empty()),
                comment: false,
            })
            .collect();
        for f in e.task_feeds.all() {
            if f.task_id != id || f.is_first {
                continue;
            }
            let text = plain_text(&f.description);
            if text.trim().is_empty() {
                continue;
            }
            rows.push(Row {
                key: f.id.clone(),
                at: f.created_at.clone(),
                actor: f.teammate_id.clone(),
                text: format!("{} commented", person(&f.teammate_id)),
                detail: Some(text),
                comment: true,
            });
        }
        rows.sort_by(|a, b| a.at.cmp(&b.at));
        rows
    });
    view! {
        <div class="pl-td-history" data-testid="TaskHistory">
            <Show when=move || loaded.get() && rows.with(Vec::is_empty)>
                <p class="pl-td-history__empty">"No changes recorded yet."</p>
            </Show>
            <For each=move || rows.get() key=|r| (r.key.clone(), r.text.clone(), r.detail.clone()) let:r>
                {
                    let name = Signal::derive({
                        let actor = r.actor.clone();
                        move || g.person(&actor).map(|p| p.name).unwrap_or_default()
                    });
                    let src = Signal::derive({
                        let actor = r.actor.clone();
                        move || g.person(&actor).map(|p| p.image).unwrap_or_default()
                    });
                    view! {
                        <div class="pl-td-history__row" data-comment=r.comment.then_some("")>
                            {if r.actor.is_empty() {
                                view! {
                                    <span class="pl-td-history__system">
                                        <Icon icon=IconName::Time size=IconSize::Xs color="fg.muted" />
                                    </span>
                                }
                                    .into_any()
                            } else {
                                view! { <Avatar name=name src=src size=AvatarSize::Xs /> }.into_any()
                            }}
                            <div class="pl-td-history__body">
                                <span class="pl-td-history__text">{r.text.clone()}</span>
                                <span class="pl-td-history__time">{format_feed_created_at(&r.at)}</span>
                                {r.detail.clone().map(|d| view! { <p class="pl-td-history__detail">{d}</p> })}
                            </div>
                        </div>
                    }
                }
            </For>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h(field: &str, old: Option<Value>, new: Option<Value>) -> HistoryEntry {
        HistoryEntry {
            field: field.into(),
            old_value: old,
            new_value: new,
            ..Default::default()
        }
    }

    #[test]
    fn descriptions() {
        assert_eq!(
            describe(&h(
                "assignee",
                None,
                Some(json!({"id": "a", "name": "Sam"}))
            )),
            "assigned this task to Sam"
        );
        assert_eq!(
            describe(&h("tag", Some(json!({"id": "t", "name": "Bug"})), None)),
            "removed the tag Bug"
        );
        assert_eq!(
            describe(&h("completed", Some(json!(false)), Some(json!(true)))),
            "marked this task complete"
        );
        assert_eq!(
            describe(&h(
                "section",
                None,
                Some(json!({"name": "App", "sectionName": "Doing"}))
            )),
            "moved this task to “Doing” in App"
        );
        assert_eq!(
            describe(&h("dueDate", Some(json!({})), None)),
            "removed the due date"
        );
    }
}
