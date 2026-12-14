//! Project rules: "Customize → Rules" in the project header opens a panel
//! with the project's rules (enable / disable, run counts), ready-made
//! templates, a builder ("When … and if … then …") and each rule's run log.
//! Live over `automationRulesChanged` and `automationRuleRan`.

use leptos::{prelude::*, task::spawn_local};
use planio_core::models::automation::{Action, Condition, Trigger};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{
    fetch, graphql as q,
    icons::{Glyph, Glyph as GlyphIcon},
    mutate, use_automation,
};
use crate::{
    api::Connection,
    components::ui::{
        Button, ButtonSize, ButtonVariant, Dialog, DialogBody, DialogCloseButton, DialogHeader,
        Menu, MenuItem, MenuTrigger, Palette, Placement, Switch,
        dates::{format_created_at, tz_offset},
        use_toasts,
    },
    realtime::{request_id, use_subscription},
    state::global::GlobalState,
};

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Rule {
    pub id: String,
    pub project_id: String,
    pub name: String,
    pub enabled: bool,
    pub trigger: Value,
    pub conditions: Value,
    pub actions: Value,
    pub created_by: String,
    pub run_count: i64,
    pub error_count: i64,
    pub last_run_at: Option<String>,
    pub position: f64,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Run {
    pub id: String,
    pub rule_id: String,
    pub status: String,
    pub event: String,
    pub message: String,
    pub changes: Vec<String>,
    pub task_id: Option<String>,
    pub depth: i64,
    pub created_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Template {
    pub key: String,
    pub name: String,
    pub description: String,
    pub needs_sections: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Named {
    id: String,
    name: String,
    #[serde(default)]
    priority_type: String,
}

/// What the builder offers (sections, tags, priorities of the project /
/// workspace; people and projects come from the global store).
#[derive(Debug, Clone, Default, PartialEq)]
struct Options {
    sections: Vec<(String, String)>,
    tags: Vec<(String, String)>,
    priorities: Vec<(String, String)>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OptionsData {
    project_task_sections: Connection<Named>,
    tags: Connection<Named>,
    task_priorities: Connection<Named>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RulesData {
    automation_rules: Vec<Rule>,
    automation_rule_templates: Vec<Template>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RulesChanged {
    automation_rules_changed: RulesChange,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RulesChange {
    rule_id: String,
    rule: Option<Rule>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RuleRanData {
    automation_rule_ran: RuleRan,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RuleRan {
    run: Run,
}

/// The project header's "Customize" menu: Rules, Time report, Workload.
#[component]
pub fn ProjectCustomizeButton(#[prop(into)] project_id: Signal<String>) -> impl IntoView {
    let rules_open = RwSignal::new(false);
    let report_open = RwSignal::new(false);
    // `?rules=1` (the command palette's "Add rule…") opens the panel.
    let query = leptos_router::hooks::use_query_map();
    Effect::new(move |_| {
        if query.with(|q| q.get("rules")).as_deref() == Some("1") {
            rules_open.set(true);
        }
    });
    let navigate = crate::nav::stored_navigate();
    view! {
        <Menu placement=Placement::BottomEnd>
            <MenuTrigger slot>
                <Button variant=ButtonVariant::Outline size=ButtonSize::Xs class="pl-auto-customize" attr:data-testid="CustomizeButton">
                    <GlyphIcon glyph=Glyph::Bolt size=12 />
                    "Automate"
                </Button>
            </MenuTrigger>
            <MenuItem on_select=move || rules_open.set(true)>
                <span class="pl-auto-menu-item"><GlyphIcon glyph=Glyph::Bolt size=14 />"Rules"</span>
            </MenuItem>
            <MenuItem on_select=move || report_open.set(true)>
                <span class="pl-auto-menu-item"><GlyphIcon glyph=Glyph::Clock size=14 />"Time report"</span>
            </MenuItem>
            <MenuItem on_select=move || {
                let id = project_id.get_untracked();
                navigate.with_value(|n| n(&format!("/workload?project={id}"), Default::default()));
            }>
                <span class="pl-auto-menu-item"><GlyphIcon glyph=Glyph::Workload size=14 />"Workload"</span>
            </MenuItem>
        </Menu>
        <RulesDialog project_id=project_id open=rules_open />
        <super::report::TimeReportDialog project_id=project_id open=report_open />
    }
}

/// "Rule: <name>" next to a comment's author when a rule posted it.
#[component]
pub fn RuleCommentBadge(#[prop(into)] feed_id: String) -> impl IntoView {
    let s = use_automation();
    let id = StoredValue::new(feed_id);
    move || {
        s.rule_comments
            .with(|m| m.get(&id.get_value()).cloned())
            .map(|name| {
                view! {
                    <span class="pl-auto-rule-badge" title="Posted by a rule">
                        <GlyphIcon glyph=Glyph::Bolt size=10 />
                        {format!("Rule: {name}")}
                    </span>
                }
            })
    }
}

fn trigger_label(kind: &str) -> &'static str {
    Trigger::all()
        .into_iter()
        .find(|t| t.kind() == kind)
        .map(|t| t.label())
        .unwrap_or("Unknown trigger")
}

fn default_trigger(kind: &str) -> Trigger {
    Trigger::all()
        .into_iter()
        .find(|t| t.kind() == kind)
        .unwrap_or(Trigger::Completed)
}

const CONDITION_KINDS: [(&str, &str); 6] = [
    ("SECTION_IS", "Section is"),
    ("ASSIGNEE_IS", "Assignee is"),
    ("HAS_TAG", "Has tag"),
    ("PRIORITY_IS", "Priority is"),
    ("DUE_DATE_SET", "Due date is set"),
    ("DUE_DATE_UNSET", "Due date is not set"),
];

fn default_condition(kind: &str, o: &Options) -> Condition {
    let first = |v: &Vec<(String, String)>| v.first().map(|x| x.0.clone()).unwrap_or_default();
    match kind {
        "SECTION_IS" => Condition::SectionIs {
            section_id: first(&o.sections),
        },
        "ASSIGNEE_IS" => Condition::AssigneeIs { teammate_id: None },
        "HAS_TAG" => Condition::HasTag {
            tag_id: first(&o.tags),
        },
        "PRIORITY_IS" => Condition::PriorityIs {
            priority_id: o.priorities.first().map(|x| x.0.clone()),
        },
        "DUE_DATE_UNSET" => Condition::DueDateUnset,
        _ => Condition::DueDateSet,
    }
}

fn condition_kind(c: &Condition) -> &'static str {
    match c {
        Condition::SectionIs { .. } => "SECTION_IS",
        Condition::AssigneeIs { .. } => "ASSIGNEE_IS",
        Condition::HasTag { .. } => "HAS_TAG",
        Condition::PriorityIs { .. } => "PRIORITY_IS",
        Condition::DueDateSet => "DUE_DATE_SET",
        Condition::DueDateUnset => "DUE_DATE_UNSET",
        Condition::CustomField { .. } => "CUSTOM_FIELD",
    }
}

const ACTION_KINDS: [(&str, &str); 13] = [
    ("MOVE_TO_SECTION", "Move to section"),
    ("MARK_COMPLETE", "Mark complete"),
    ("MARK_INCOMPLETE", "Mark incomplete"),
    ("ASSIGN", "Assign to"),
    ("UNASSIGN", "Unassign"),
    ("SET_DUE_DATE", "Set due date"),
    ("SET_PRIORITY", "Set priority"),
    ("ADD_TAG", "Add tag"),
    ("REMOVE_TAG", "Remove tag"),
    ("ADD_COLLABORATOR", "Add collaborator"),
    ("ADD_COMMENT", "Add comment"),
    ("CREATE_SUBTASKS", "Create subtasks"),
    ("ADD_TO_PROJECT", "Add to another project"),
];

fn action_kind(a: &Action) -> &'static str {
    match a {
        Action::MoveToSection { .. } => "MOVE_TO_SECTION",
        Action::MarkComplete => "MARK_COMPLETE",
        Action::MarkIncomplete => "MARK_INCOMPLETE",
        Action::Assign { .. } => "ASSIGN",
        Action::Unassign => "UNASSIGN",
        Action::SetDueDate { .. } => "SET_DUE_DATE",
        Action::SetPriority { .. } => "SET_PRIORITY",
        Action::AddTag { .. } => "ADD_TAG",
        Action::RemoveTag { .. } => "REMOVE_TAG",
        Action::AddCollaborator { .. } => "ADD_COLLABORATOR",
        Action::AddComment { .. } => "ADD_COMMENT",
        Action::CreateSubtasks { .. } => "CREATE_SUBTASKS",
        Action::AddToProject { .. } => "ADD_TO_PROJECT",
    }
}

fn default_action(kind: &str, o: &Options, me: &str, other_project: &str) -> Action {
    let first = |v: &Vec<(String, String)>| v.first().map(|x| x.0.clone()).unwrap_or_default();
    match kind {
        "MOVE_TO_SECTION" => Action::MoveToSection {
            section_id: first(&o.sections),
        },
        "MARK_INCOMPLETE" => Action::MarkIncomplete,
        "ASSIGN" => Action::Assign {
            teammate_id: me.to_owned(),
        },
        "UNASSIGN" => Action::Unassign,
        "SET_DUE_DATE" => Action::SetDueDate { days: Some(7) },
        "SET_PRIORITY" => Action::SetPriority {
            priority_id: o.priorities.last().map(|x| x.0.clone()),
        },
        "ADD_TAG" => Action::AddTag {
            tag_id: first(&o.tags),
        },
        "REMOVE_TAG" => Action::RemoveTag {
            tag_id: first(&o.tags),
        },
        "ADD_COLLABORATOR" => Action::AddCollaborator {
            teammate_id: me.to_owned(),
        },
        "ADD_COMMENT" => Action::AddComment {
            text: String::new(),
        },
        "CREATE_SUBTASKS" => Action::CreateSubtasks { names: Vec::new() },
        "ADD_TO_PROJECT" => Action::AddToProject {
            project_id: other_project.to_owned(),
            section_id: None,
        },
        _ => Action::MarkComplete,
    }
}

fn name_in(v: &[(String, String)], id: &str) -> String {
    v.iter()
        .find(|x| x.0 == id)
        .map(|x| x.1.clone())
        .unwrap_or_else(|| "?".into())
}

/// "When task completed (in Done) → Move to Done, Add tag Urgent".
fn describe(rule: &Rule, o: &Options, g: GlobalState) -> String {
    let person = |id: &str| {
        g.teammates
            .get(id)
            .map(|t| t.name)
            .unwrap_or_else(|| "?".into())
    };
    let trigger: Option<Trigger> = serde_json::from_value(rule.trigger.clone()).ok();
    let when = match &trigger {
        Some(Trigger::TaskAdded {
            section_id: Some(s),
        }) => format!("Task added to {}", name_in(&o.sections, s)),
        Some(Trigger::MovedToSection {
            section_id: Some(s),
        }) => format!("Task moved to {}", name_in(&o.sections, s)),
        Some(Trigger::AssigneeChanged {
            teammate_id: Some(t),
        }) => format!("Assigned to {}", person(t)),
        Some(Trigger::DueSoon { hours }) => format!("Due within {hours}h"),
        Some(Trigger::TagAdded { tag_id: Some(t) }) => format!("Tag {} added", name_in(&o.tags, t)),
        Some(Trigger::PriorityChanged {
            priority_id: Some(p),
        }) => format!("Priority set to {}", name_in(&o.priorities, p)),
        Some(t) => t.label().to_owned(),
        None => "?".into(),
    };
    let actions: Vec<Action> = serde_json::from_value(rule.actions.clone()).unwrap_or_default();
    let then: Vec<String> = actions
        .iter()
        .map(|a| match a {
            Action::MoveToSection { section_id } => {
                format!("move to {}", name_in(&o.sections, section_id))
            }
            Action::Assign { teammate_id } => format!("assign to {}", person(teammate_id)),
            Action::AddCollaborator { teammate_id } => format!("add {}", person(teammate_id)),
            Action::SetDueDate { days: Some(d) } => format!("due in {d} days"),
            Action::SetDueDate { days: None } => "clear due date".into(),
            Action::SetPriority {
                priority_id: Some(p),
            } => format!("priority {}", name_in(&o.priorities, p)),
            Action::AddTag { tag_id } => format!("tag {}", name_in(&o.tags, tag_id)),
            Action::RemoveTag { tag_id } => format!("untag {}", name_in(&o.tags, tag_id)),
            Action::AddToProject { project_id, .. } => format!(
                "add to {}",
                g.projects
                    .get(project_id)
                    .map(|p| p.name)
                    .unwrap_or_else(|| "?".into())
            ),
            other => other.label().to_lowercase(),
        })
        .collect();
    format!("When {} → {}", when.to_lowercase(), then.join(", "))
}

#[component]
fn RulesDialog(project_id: Signal<String>, open: RwSignal<bool>) -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let rules = RwSignal::new(Vec::<Rule>::new());
    let templates = RwSignal::new(Vec::<Template>::new());
    let options = RwSignal::new(Options::default());
    let selected = RwSignal::new(None::<String>);
    let editing = RwSignal::new(false);
    let runs = RwSignal::new(Vec::<Run>::new());

    let load = move || {
        let p = project_id.get_untracked();
        let Some(w) = g.workspace_id() else { return };
        spawn_local(async move {
            if let Ok(d) =
                crate::api::gql::<RulesData>(q::RULE_FIELDS_QUERY, json!({ "p": p })).await
            {
                rules.try_set(d.automation_rules);
                templates.try_set(d.automation_rule_templates);
            }
            if let Ok(d) =
                crate::api::gql::<OptionsData>(q::RULE_OPTIONS, json!({ "p": p, "w": w })).await
            {
                let mut sections = d.project_task_sections.into_nodes();
                sections.sort_by(|a, b| a.name.cmp(&b.name).then(a.id.cmp(&b.id)));
                let mut pr = d.task_priorities.into_nodes();
                let rank = |t: &str| match t {
                    "LOW" => 0,
                    "MEDIUM" => 1,
                    _ => 2,
                };
                pr.sort_by_key(|p| rank(&p.priority_type));
                options.try_set(Options {
                    sections: sections
                        .into_iter()
                        .map(|s| {
                            (
                                s.id,
                                if s.name.is_empty() {
                                    "Untitled section".into()
                                } else {
                                    s.name
                                },
                            )
                        })
                        .collect(),
                    tags: d
                        .tags
                        .into_nodes()
                        .into_iter()
                        .map(|t| (t.id, t.name))
                        .collect(),
                    priorities: pr.into_iter().map(|p| (p.id, p.name)).collect(),
                });
            }
        });
    };
    Effect::new(move |_| {
        if open.get() {
            project_id.track();
            load();
        }
    });
    // Run log of the selected rule.
    Effect::new(move |_| {
        let Some(id) = selected.get() else {
            runs.set(Vec::new());
            return;
        };
        spawn_local(async move {
            if let Ok(r) =
                fetch::<Vec<Run>>(q::RULE_RUNS, "automationRuleRuns", json!({ "r": id })).await
            {
                runs.try_set(r);
            }
        });
    });
    // Live.
    let vars = move || {
        open.get()
            .then(|| json!({ "projectId": project_id.get(), "requestId": request_id() }))
    };
    use_subscription::<RulesChanged, _, _>(q::RULES_CHANGED, vars, move |d| {
        let c = d.automation_rules_changed;
        rules.update(|v| match c.rule {
            Some(r) => match v.iter_mut().find(|x| x.id == r.id) {
                Some(x) => *x = r,
                None => v.push(r),
            },
            None => v.retain(|x| x.id != c.rule_id),
        });
    });
    use_subscription::<RuleRanData, _, _>(q::RULE_RAN, vars, move |d| {
        let run = d.automation_rule_ran.run;
        rules.update(|v| {
            if let Some(r) = v.iter_mut().find(|r| r.id == run.rule_id) {
                match run.status.as_str() {
                    "SUCCESS" => r.run_count += 1,
                    "ERROR" => r.error_count += 1,
                    _ => {}
                }
                r.last_run_at = Some(run.created_at.clone());
            }
        });
        if selected.get_untracked().as_deref() == Some(run.rule_id.as_str()) {
            runs.update(|v| {
                v.insert(0, run);
                v.truncate(20);
            });
        }
    });

    let toggle = move |id: String, on: bool| {
        // Optimistic.
        rules.update(|v| {
            if let Some(r) = v.iter_mut().find(|r| r.id == id) {
                r.enabled = on;
            }
        });
        spawn_local(async move {
            if mutate::<Rule>(
                q::SET_RULE_ENABLED,
                "setAutomationRuleEnabled",
                json!({ "i": { "id": id, "enabled": on, "requestId": request_id() } }),
                "Couldn't change the rule",
            )
            .await
            .is_none()
            {
                rules.update(|v| {
                    if let Some(r) = v.iter_mut().find(|r| r.id == id) {
                        r.enabled = !on;
                    }
                });
            }
        });
    };
    let add_template = move |key: String| {
        let p = project_id.get_untracked();
        spawn_local(async move {
            if let Some(r) = mutate::<Rule>(
                q::RULE_FROM_TEMPLATE,
                "createAutomationRuleFromTemplate",
                json!({ "i": { "projectId": p, "templateKey": key, "requestId": request_id() } }),
                "Couldn't add the rule",
            )
            .await
            {
                rules.update(|v| {
                    if !v.iter().any(|x| x.id == r.id) {
                        v.push(r.clone());
                    }
                });
                selected.set(Some(r.id));
                editing.set(false);
                load();
            }
        });
    };
    let delete = move |id: String| {
        let prev = rules.get_untracked();
        rules.update(|v| v.retain(|r| r.id != id));
        selected.set(None);
        editing.set(false);
        spawn_local(async move {
            if mutate::<Value>(
                q::DELETE_RULE,
                "deleteAutomationRule",
                json!({ "i": { "id": id, "requestId": request_id() } }),
                "Couldn't delete the rule",
            )
            .await
            .is_none()
            {
                rules.set(prev);
            } else {
                use_toasts().success("Rule deleted", "");
            }
        });
    };
    view! {
        <Dialog open=open size="xl" class="pl-auto-rules-dialog">
            <DialogHeader>
                <span class="pl-auto-dialog-title"><GlyphIcon glyph=Glyph::Bolt size=16 />"Rules"</span>
                <DialogCloseButton />
            </DialogHeader>
            <DialogBody>
                <div class="pl-auto-rules" data-testid="RulesPanel">
                    <div class="pl-auto-rules__list">
                        <Button
                            size=ButtonSize::Sm
                            palette=Palette::Teal
                            full_width=true
                            on:click=move |_| {
                                selected.set(None);
                                editing.set(true);
                            }
                        >
                            "+ Add rule"
                        </Button>
                        <Show when=move || rules.with(Vec::is_empty)>
                            <p class="pl-auto-hint">"No rules yet. Start from a template or build one."</p>
                        </Show>
                        <For each=move || rules.get() key=|r| (r.id.clone(), r.enabled, r.name.clone(), r.run_count, r.error_count) let:r>
                            {
                                let id = StoredValue::new(r.id.clone());
                                let rule = StoredValue::new(r.clone());
                                let is_selected = move || selected.get().as_deref() == Some(id.get_value().as_str());
                                view! {
                                    <div
                                        class="pl-auto-rule-item"
                                        data-selected=move || is_selected().then_some("")
                                        data-disabled=(!r.enabled).then_some("")
                                        on:click=move |_| {
                                            selected.set(Some(id.get_value()));
                                            editing.set(false);
                                        }
                                    >
                                        <div class="pl-auto-rule-item__top">
                                            <span class="pl-auto-rule-item__name">{r.name.clone()}</span>
                                            <span on:click=|e| e.stop_propagation()>
                                                <Switch
                                                    checked=Signal::derive(move || rules.with(|v| v.iter().any(|x| x.id == id.get_value() && x.enabled)))
                                                    on_change=Callback::new(move |on| toggle(id.get_value(), on))
                                                    label="Enabled"
                                                />
                                            </span>
                                        </div>
                                        <div class="pl-auto-rule-item__desc">{move || describe(&rule.get_value(), &options.get(), g)}</div>
                                        <div class="pl-auto-rule-item__meta">
                                            {format!("{} runs", r.run_count)}
                                            {(r.error_count > 0).then(|| view! { <span class="pl-auto-error">{format!(" · {} errors", r.error_count)}</span> })}
                                        </div>
                                    </div>
                                }
                            }
                        </For>
                        <div class="pl-auto-rules__templates">
                            <div class="pl-auto-repeat__section">"Templates"</div>
                            <For each=move || templates.get() key=|t| t.key.clone() let:t>
                                {
                                    let key = t.key.clone();
                                    view! {
                                        <div class="pl-auto-template">
                                            <div>
                                                <div class="pl-auto-template__name">{t.name.clone()}</div>
                                                <div class="pl-auto-hint">{t.description.clone()}</div>
                                            </div>
                                            <Button size=ButtonSize::Xs variant=ButtonVariant::Outline on:click=move |_| add_template(key.clone())>"Add"</Button>
                                        </div>
                                    }
                                }
                            </For>
                        </div>
                    </div>
                    <div class="pl-auto-rules__detail">
                        {move || {
                            let sel = selected.get();
                            let rule = sel.as_ref().and_then(|id| rules.with(|v| v.iter().find(|r| &r.id == id).cloned()));
                            if editing.get() {
                                view! {
                                    <RuleBuilder
                                        project_id=project_id
                                        rule=rule.clone()
                                        options=options
                                        on_saved=Callback::new(move |r: Rule| {
                                            rules.update(|v| match v.iter_mut().find(|x| x.id == r.id) {
                                                Some(x) => *x = r.clone(),
                                                None => v.push(r.clone()),
                                            });
                                            selected.set(Some(r.id));
                                            editing.set(false);
                                        })
                                        on_cancel=Callback::new(move |_| editing.set(false))
                                    />
                                }.into_any()
                            } else if let Some(r) = rule {
                                let rid = r.id.clone();
                                let rid2 = r.id.clone();
                                let run_list = move || {
                                    let rid2 = rid2.clone();
                                    runs.get().into_iter().filter(move |x| x.rule_id == rid2).collect::<Vec<Run>>()
                                };
                                view! {
                                    <div class="pl-auto-rule-view">
                                        <div class="pl-auto-rule-view__head">
                                            <h3 class="pl-auto-rule-view__name">{r.name.clone()}</h3>
                                            <Button size=ButtonSize::Xs variant=ButtonVariant::Outline on:click=move |_| editing.set(true)>"Edit"</Button>
                                            <Button size=ButtonSize::Xs variant=ButtonVariant::Ghost palette=Palette::Red on:click=move |_| delete(rid.clone())>"Delete"</Button>
                                        </div>
                                        <p class="pl-auto-rule-item__desc">{describe(&r, &options.get_untracked(), g)}</p>
                                        <div class="pl-auto-repeat__section">"Run log"</div>
                                        <div class="pl-auto-runs" data-testid="RunLog">
                                            <Show when=move || runs.with(Vec::is_empty)>
                                                <p class="pl-auto-hint">"This rule hasn't run yet."</p>
                                            </Show>
                                            <For each=run_list key=|x| x.id.clone() let:run>
                                                <div class="pl-auto-run" data-status=run.status.clone()>
                                                    <span class="pl-auto-run__status">{match run.status.as_str() { "SUCCESS" => "Ran", "ERROR" => "Failed", _ => "Skipped" }}</span>
                                                    <span class="pl-auto-run__event">{trigger_label(&run.event)}</span>
                                                    <span class="pl-auto-run__what">
                                                        {if run.changes.is_empty() { run.message.clone() } else { run.changes.join(", ") }}
                                                    </span>
                                                    <span class="pl-auto-run__when">{format_created_at(&run.created_at, tz_offset())}</span>
                                                </div>
                                            </For>
                                        </div>
                                    </div>
                                }.into_any()
                            } else {
                                view! {
                                    <div class="pl-auto-empty">
                                        <GlyphIcon glyph=Glyph::Bolt size=28 />
                                        <p>"Rules do routine work for you: when something happens to a task in this project, they change it."</p>
                                        <p class="pl-auto-hint">"Pick a rule to see its run log, or add one."</p>
                                    </div>
                                }.into_any()
                            }
                        }}
                    </div>
                </div>
            </DialogBody>
        </Dialog>
    }
}

/// A select of `(id, name)` options; `none` adds an empty first option.
#[component]
fn IdSelect(
    #[prop(into)] options: Signal<Vec<(String, String)>>,
    #[prop(into)] value: Signal<String>,
    on_change: Callback<String>,
    #[prop(into, optional)] none: Option<String>,
    #[prop(into)] label: String,
) -> impl IntoView {
    let none = StoredValue::new(none);
    view! {
        <select class="pl-auto-select" aria-label=label prop:value=move || value.get() on:change=move |ev| on_change.run(event_target_value(&ev))>
            {move || none.get_value().map(|n| view! { <option value="">{n}</option> })}
            {move || options.get().into_iter().map(|(id, name)| view! { <option value=id.clone()>{name}</option> }).collect_view()}
        </select>
    }
}

#[component]
fn RuleBuilder(
    project_id: Signal<String>,
    rule: Option<Rule>,
    options: RwSignal<Options>,
    on_saved: Callback<Rule>,
    on_cancel: Callback<()>,
) -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let editing_id = rule.as_ref().map(|r| r.id.clone());
    let name = RwSignal::new(rule.as_ref().map(|r| r.name.clone()).unwrap_or_default());
    let enabled = rule.as_ref().map(|r| r.enabled).unwrap_or(true);
    let trigger = RwSignal::new(
        rule.as_ref()
            .and_then(|r| serde_json::from_value::<Trigger>(r.trigger.clone()).ok())
            .unwrap_or(Trigger::Completed),
    );
    let conditions = RwSignal::new(
        rule.as_ref()
            .and_then(|r| serde_json::from_value::<Vec<Condition>>(r.conditions.clone()).ok())
            .unwrap_or_default(),
    );
    let actions = RwSignal::new(
        rule.as_ref()
            .and_then(|r| serde_json::from_value::<Vec<Action>>(r.actions.clone()).ok())
            .unwrap_or_else(|| vec![Action::MarkComplete]),
    );
    let saving = RwSignal::new(false);
    let people = Signal::derive(move || {
        let mut v: Vec<(String, String)> = g
            .teammates
            .all()
            .into_iter()
            .map(|t| (t.id, t.name))
            .collect();
        v.sort_by_key(|a| a.1.to_lowercase());
        v
    });
    let projects = Signal::derive(move || {
        let me = project_id.get();
        let mut v: Vec<(String, String)> = g
            .projects
            .all()
            .into_iter()
            .filter(|p| p.id != me && p.archived_at.is_none())
            .map(|p| (p.id, p.name))
            .collect();
        v.sort_by_key(|a| a.1.to_lowercase());
        v
    });
    let sections = Signal::derive(move || options.with(|o| o.sections.clone()));
    let tags = Signal::derive(move || options.with(|o| o.tags.clone()));
    let priorities = Signal::derive(move || options.with(|o| o.priorities.clone()));
    let me = move || g.me_id().unwrap_or_default();

    let save = move || {
        let n = name.get_untracked();
        let n = if n.trim().is_empty() {
            let t = trigger.get_untracked();
            format!("When {}", t.label().to_lowercase())
        } else {
            n
        };
        let input = json!({
            "name": n, "enabled": enabled,
            "trigger": trigger.get_untracked(),
            "conditions": conditions.get_untracked(),
            "actions": actions.get_untracked(),
            "requestId": request_id(),
        });
        saving.set(true);
        let editing_id = editing_id.clone();
        let p = project_id.get_untracked();
        spawn_local(async move {
            let res = match editing_id {
                Some(id) => {
                    let mut i = input;
                    i["id"] = json!(id);
                    mutate::<Rule>(
                        q::UPDATE_RULE,
                        "updateAutomationRule",
                        json!({ "i": i }),
                        "Couldn't save the rule",
                    )
                    .await
                }
                None => {
                    let mut i = input;
                    i["projectId"] = json!(p);
                    mutate::<Rule>(
                        q::CREATE_RULE,
                        "createAutomationRule",
                        json!({ "i": i }),
                        "Couldn't create the rule",
                    )
                    .await
                }
            };
            saving.try_set(false);
            if let Some(r) = res {
                on_saved.run(r);
            }
        });
    };

    view! {
        <div class="pl-auto-builder" data-testid="RuleBuilder">
            <input
                class="pl-auto-input pl-auto-builder__name"
                placeholder="Rule name (e.g. When completed, move to Done)"
                aria-label="Rule name"
                prop:value=move || name.get()
                on:input=move |ev| name.set(event_target_value(&ev))
            />
            <div class="pl-auto-builder__block">
                <div class="pl-auto-builder__label">"When"</div>
                <div class="pl-auto-builder__line">
                    <select
                        class="pl-auto-select"
                        aria-label="Trigger"
                        prop:value=move || trigger.with(|t| t.kind().to_owned())
                        on:change=move |ev| trigger.set(default_trigger(&event_target_value(&ev)))
                    >
                        {Trigger::all().into_iter().map(|t| view! { <option value=t.kind()>{t.label()}</option> }).collect_view()}
                    </select>
                    {move || match trigger.get() {
                        Trigger::TaskAdded { section_id } => view! {
                            <IdSelect label="Section" options=sections none="any section" value=section_id.unwrap_or_default()
                                on_change=Callback::new(move |v: String| trigger.set(Trigger::TaskAdded { section_id: (!v.is_empty()).then_some(v) })) />
                        }.into_any(),
                        Trigger::MovedToSection { section_id } => view! {
                            <IdSelect label="Section" options=sections none="any section" value=section_id.unwrap_or_default()
                                on_change=Callback::new(move |v: String| trigger.set(Trigger::MovedToSection { section_id: (!v.is_empty()).then_some(v) })) />
                        }.into_any(),
                        Trigger::AssigneeChanged { teammate_id } => view! {
                            <IdSelect label="Assignee" options=people none="to anyone" value=teammate_id.unwrap_or_default()
                                on_change=Callback::new(move |v: String| trigger.set(Trigger::AssigneeChanged { teammate_id: (!v.is_empty()).then_some(v) })) />
                        }.into_any(),
                        Trigger::TagAdded { tag_id } => view! {
                            <IdSelect label="Tag" options=tags none="any tag" value=tag_id.unwrap_or_default()
                                on_change=Callback::new(move |v: String| trigger.set(Trigger::TagAdded { tag_id: (!v.is_empty()).then_some(v) })) />
                        }.into_any(),
                        Trigger::PriorityChanged { priority_id } => view! {
                            <IdSelect label="Priority" options=priorities none="any priority" value=priority_id.unwrap_or_default()
                                on_change=Callback::new(move |v: String| trigger.set(Trigger::PriorityChanged { priority_id: (!v.is_empty()).then_some(v) })) />
                        }.into_any(),
                        Trigger::DueSoon { hours } => view! {
                            <span class="pl-auto-builder__inline">
                                "within"
                                <input class="pl-auto-input pl-auto-input--num" type="number" min="1" max="720" aria-label="Hours"
                                    prop:value=hours.to_string()
                                    on:change=move |ev| trigger.set(Trigger::DueSoon { hours: event_target_value(&ev).parse().unwrap_or(24).clamp(1, 720) }) />
                                "hours"
                            </span>
                        }.into_any(),
                        _ => ().into_any(),
                    }}
                </div>
            </div>
            <div class="pl-auto-builder__block">
                <div class="pl-auto-builder__label">"And if"</div>
                {move || conditions.get().into_iter().enumerate().map(|(i, c)| {
                    let set = move |c: Condition| conditions.update(|v| if let Some(x) = v.get_mut(i) { *x = c; });
                    view! {
                        <div class="pl-auto-builder__line">
                            <select class="pl-auto-select" aria-label="Condition" prop:value=condition_kind(&c)
                                on:change=move |ev| set(default_condition(&event_target_value(&ev), &options.get_untracked()))>
                                {CONDITION_KINDS.iter().map(|(k, l)| view! { <option value=*k>{*l}</option> }).collect_view()}
                            </select>
                            {match c {
                                Condition::SectionIs { section_id } => view! {
                                    <IdSelect label="Section" options=sections value=section_id on_change=Callback::new(move |v: String| set(Condition::SectionIs { section_id: v })) />
                                }.into_any(),
                                Condition::AssigneeIs { teammate_id } => view! {
                                    <IdSelect label="Assignee" options=people none="nobody (unassigned)" value=teammate_id.unwrap_or_default()
                                        on_change=Callback::new(move |v: String| set(Condition::AssigneeIs { teammate_id: (!v.is_empty()).then_some(v) })) />
                                }.into_any(),
                                Condition::HasTag { tag_id } => view! {
                                    <IdSelect label="Tag" options=tags value=tag_id on_change=Callback::new(move |v: String| set(Condition::HasTag { tag_id: v })) />
                                }.into_any(),
                                Condition::PriorityIs { priority_id } => view! {
                                    <IdSelect label="Priority" options=priorities none="no priority" value=priority_id.unwrap_or_default()
                                        on_change=Callback::new(move |v: String| set(Condition::PriorityIs { priority_id: (!v.is_empty()).then_some(v) })) />
                                }.into_any(),
                                _ => ().into_any(),
                            }}
                            <button type="button" class="pl-auto-remove" aria-label="Remove condition" on:click=move |_| conditions.update(|v| { if i < v.len() { v.remove(i); } })>"×"</button>
                        </div>
                    }
                }).collect_view()}
                <button type="button" class="pl-auto-link" on:click=move |_| conditions.update(|v| v.push(default_condition("SECTION_IS", &options.get_untracked())))>
                    "+ Add condition"
                </button>
            </div>
            <div class="pl-auto-builder__block">
                <div class="pl-auto-builder__label">"Then"</div>
                {move || actions.get().into_iter().enumerate().map(|(i, a)| {
                    let set = move |a: Action| actions.update(|v| if let Some(x) = v.get_mut(i) { *x = a; });
                    view! {
                        <div class="pl-auto-builder__line">
                            <select class="pl-auto-select" aria-label="Action" prop:value=action_kind(&a)
                                on:change=move |ev| {
                                    let other = projects.get_untracked().first().map(|p| p.0.clone()).unwrap_or_default();
                                    set(default_action(&event_target_value(&ev), &options.get_untracked(), &me(), &other))
                                }>
                                {ACTION_KINDS.iter().map(|(k, l)| view! { <option value=*k>{*l}</option> }).collect_view()}
                            </select>
                            {match a {
                                Action::MoveToSection { section_id } => view! {
                                    <IdSelect label="Section" options=sections value=section_id on_change=Callback::new(move |v: String| set(Action::MoveToSection { section_id: v })) />
                                }.into_any(),
                                Action::Assign { teammate_id } => view! {
                                    <IdSelect label="Assignee" options=people value=teammate_id on_change=Callback::new(move |v: String| set(Action::Assign { teammate_id: v })) />
                                }.into_any(),
                                Action::AddCollaborator { teammate_id } => view! {
                                    <IdSelect label="Collaborator" options=people value=teammate_id on_change=Callback::new(move |v: String| set(Action::AddCollaborator { teammate_id: v })) />
                                }.into_any(),
                                Action::SetDueDate { days } => view! {
                                    <span class="pl-auto-builder__inline">
                                        <input class="pl-auto-input pl-auto-input--num" type="number" min="0" max="3650" aria-label="Days"
                                            prop:value=days.map(|d| d.to_string()).unwrap_or_default()
                                            placeholder="clear"
                                            on:change=move |ev| set(Action::SetDueDate { days: event_target_value(&ev).trim().parse().ok() }) />
                                        "days after the rule runs"
                                    </span>
                                }.into_any(),
                                Action::SetPriority { priority_id } => view! {
                                    <IdSelect label="Priority" options=priorities none="no priority" value=priority_id.unwrap_or_default()
                                        on_change=Callback::new(move |v: String| set(Action::SetPriority { priority_id: (!v.is_empty()).then_some(v) })) />
                                }.into_any(),
                                Action::AddTag { tag_id } => view! {
                                    <IdSelect label="Tag" options=tags value=tag_id on_change=Callback::new(move |v: String| set(Action::AddTag { tag_id: v })) />
                                }.into_any(),
                                Action::RemoveTag { tag_id } => view! {
                                    <IdSelect label="Tag" options=tags value=tag_id on_change=Callback::new(move |v: String| set(Action::RemoveTag { tag_id: v })) />
                                }.into_any(),
                                Action::AddComment { text } => view! {
                                    <input class="pl-auto-input pl-flex-1" placeholder="Comment" aria-label="Comment" prop:value=text
                                        on:change=move |ev| set(Action::AddComment { text: event_target_value(&ev) }) />
                                }.into_any(),
                                Action::CreateSubtasks { names } => view! {
                                    <input class="pl-auto-input pl-flex-1" placeholder="Subtask names, separated by commas" aria-label="Subtasks" prop:value=names.join(", ")
                                        on:change=move |ev| set(Action::CreateSubtasks {
                                            names: event_target_value(&ev).split(',').map(|s| s.trim().to_owned()).filter(|s| !s.is_empty()).collect()
                                        }) />
                                }.into_any(),
                                Action::AddToProject { project_id: pid, .. } => view! {
                                    <IdSelect label="Project" options=projects value=pid on_change=Callback::new(move |v: String| set(Action::AddToProject { project_id: v, section_id: None })) />
                                }.into_any(),
                                _ => ().into_any(),
                            }}
                            <button type="button" class="pl-auto-remove" aria-label="Remove action" on:click=move |_| actions.update(|v| { if v.len() > 1 && i < v.len() { v.remove(i); } })>"×"</button>
                        </div>
                    }
                }).collect_view()}
                <button type="button" class="pl-auto-link" on:click=move |_| actions.update(|v| v.push(Action::MarkComplete))>
                    "+ Add action"
                </button>
            </div>
            <p class="pl-auto-hint">"Rules run with your access. Changes show up as “Rule: <name>” on the task."</p>
            <div class="pl-auto-builder__footer">
                <Button variant=ButtonVariant::Ghost size=ButtonSize::Sm on:click=move |_| on_cancel.run(())>"Cancel"</Button>
                <Button palette=Palette::Teal size=ButtonSize::Sm loading=saving on:click=move |_| save()>"Save rule"</Button>
            </div>
        </div>
    }
}
