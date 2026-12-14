//! Goals: `/goals` (tree by time period) and `/goals/:goalId` (progress,
//! sub-goals, linked projects and tasks, updates and comments). Live over
//! `goalChanged`.

use leptos::{prelude::*, task::spawn_local};
use leptos_router::hooks::use_params_map;
use serde::Deserialize;
use serde_json::{Value, json};

use super::{
    CollabState,
    common::{
        CollabPage, Empty, ProgressBar, StatusBadge, date_input_to_api, date_input_value, fetch,
        mutate, person_name, reset_select, short_date,
    },
    graphql as q,
    model::{Goal, GoalEvent, GoalUpdate, status_label},
    portfolios::OwnerSelect,
};
use crate::{
    components::ui::{
        AvatarSize, Button, ButtonSize, ButtonVariant, Dialog, DialogBody, DialogCloseButton,
        DialogFooter, DialogHeader, Icon, IconButton, IconName, IconSize, Input, Palette, Spinner,
        Textarea,
        dates::{format_created_at, tz_offset},
        token, use_toasts,
    },
    features::teammate::TeammateAvatar,
    realtime::{request_id, use_subscription},
    state::global::GlobalState,
};

const STATUSES: [&str; 7] = [
    "ON_TRACK",
    "AT_RISK",
    "OFF_TRACK",
    "ACHIEVED",
    "PARTIAL",
    "MISSED",
    "DROPPED",
];
const SOURCES: [(&str, &str); 4] = [
    ("MANUAL", "Set manually"),
    ("PROJECTS", "From linked projects"),
    ("TASKS", "From linked tasks"),
    ("SUB_GOALS", "From sub-goals"),
];

/// Time periods offered in the goal form (current and next quarters / years).
fn period_suggestions() -> Vec<String> {
    use chrono::Datelike;
    let today = crate::components::ui::dates::today_local(tz_offset());
    let (y, q) = (today.year(), (today.month0() / 3) as i32 + 1);
    let mut out = Vec::new();
    for i in 0..4 {
        let n = q - 1 + i;
        out.push(format!("Q{} {}", n % 4 + 1, y + n / 4));
    }
    out.push(format!("FY {y}"));
    out.push(format!("FY {}", y + 1));
    out
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Changed {
    goal_changed: GoalEvent,
}

fn live_goals(list: RwSignal<Vec<Goal>>, on_updates: Option<Callback<String>>) {
    let g = expect_context::<GlobalState>();
    use_subscription::<Changed, _, _>(
        q::GOAL_CHANGED,
        move || {
            g.workspace_id()
                .map(|id| json!({ "workspaceId": id, "requestId": request_id() }))
        },
        move |d| {
            let ev = d.goal_changed;
            if ev.updates_changed
                && let Some(cb) = on_updates
            {
                cb.run(ev.id.clone());
            }
            apply_goal(list, ev.goal, &ev.id, ev.deleted);
        },
    );
}

/// Upsert (or remove) a goal in `list`, keeping the parents' `subGoalIds` in step.
fn apply_goal(list: RwSignal<Vec<Goal>>, goal: Option<Goal>, id: &str, deleted: bool) {
    list.update(|all| match goal {
        Some(goal) if !deleted => {
            if let Some(x) = all.iter_mut().find(|x| x.id == goal.id) {
                *x = goal;
            } else {
                all.push(goal);
                all.sort_by_key(|g| g.name.to_lowercase());
            }
        }
        _ => {
            // The goal and its sub-goals.
            let mut gone = vec![id.to_owned()];
            let mut i = 0;
            while i < gone.len() {
                let cur = gone[i].clone();
                gone.extend(
                    all.iter()
                        .filter(|g| g.parent_goal_id.as_deref() == Some(&cur))
                        .map(|g| g.id.clone()),
                );
                i += 1;
            }
            all.retain(|g| !gone.contains(&g.id));
            for g in all.iter_mut() {
                g.sub_goal_ids.retain(|s| !gone.contains(s));
            }
        }
    });
}

fn load_goals(list: RwSignal<Vec<Goal>>, loaded: RwSignal<bool>) {
    let g = expect_context::<GlobalState>();
    Effect::new(move |_| {
        if let Some(ws) = g.workspace_id() {
            spawn_local(async move {
                match fetch::<Vec<Goal>>(q::GOALS, "goals", json!({ "workspaceId": ws })).await {
                    Ok(l) => list.set(l),
                    Err(e) => {
                        use_toasts().error("Couldn't load goals", e);
                    }
                }
                loaded.set(true);
            });
        }
    });
}

/// `/goals`.
#[component]
pub fn GoalsPage() -> impl IntoView {
    let cs = expect_context::<CollabState>();
    let list = RwSignal::new(Vec::<Goal>::new());
    let loaded = RwSignal::new(false);
    load_goals(list, loaded);
    live_goals(list, None);
    let period = RwSignal::new(String::new());
    let creating = RwSignal::new(false);
    let can_create = Signal::derive(move || {
        let r = cs.role.get();
        !r.is_empty() && r != "GUEST"
    });
    let periods = move || {
        let mut p: Vec<String> = list.with(|l| {
            l.iter()
                .map(|g| g.time_period.clone())
                .filter(|p| !p.is_empty())
                .collect()
        });
        p.sort();
        p.dedup();
        p
    };
    // Roots: top-level goals, or goals whose parent is filtered out.
    let rows = move || {
        let all = list.get();
        let per = period.get();
        let shown: Vec<Goal> = all
            .iter()
            .filter(|g| per.is_empty() || g.time_period == per)
            .cloned()
            .collect();
        let ids: Vec<String> = shown.iter().map(|g| g.id.clone()).collect();
        let mut out = Vec::new();
        fn push(g: &Goal, depth: usize, shown: &[Goal], out: &mut Vec<(Goal, usize)>) {
            out.push((g.clone(), depth));
            if depth > 8 {
                return;
            }
            for c in shown
                .iter()
                .filter(|c| c.parent_goal_id.as_deref() == Some(g.id.as_str()))
            {
                push(c, depth + 1, shown, out);
            }
        }
        for g in shown
            .iter()
            .filter(|g| g.parent_goal_id.as_ref().is_none_or(|p| !ids.contains(p)))
        {
            push(g, 0, &shown, &mut out);
        }
        out
    };
    view! {
        <leptos_meta::Title text="Goals | Planio" />
        <CollabPage
            title="Goals"
            icon=IconName::Rocket
            testid="Goals"
            actions=move || {
                view! {
                    <select class="pl-collab-select" aria-label="Time period" on:change=move |ev| period.set(event_target_value(&ev))>
                        <option value="">"All time periods"</option>
                        {move || periods().into_iter().map(|p| view! { <option value=p.clone()>{p.clone()}</option> }).collect_view()}
                    </select>
                    <Show when=move || can_create.get()>
                        <Button palette=Palette::Teal size=ButtonSize::Xs on:click=move |_| creating.set(true)>
                            <Icon icon=IconName::Plus size=IconSize::Xs />
                            "New goal"
                        </Button>
                    </Show>
                }
            }
        >
            <div class="pl-collab-body">
                <p class="pl-collab-intro">"Goals connect the team's work to outcomes. Progress can be set by hand or computed from linked projects, tasks or sub-goals."</p>
                {move || {
                    if !loaded.get() {
                        view! { <div class="pl-collab-loading"><Spinner /></div> }.into_any()
                    } else if list.with(Vec::is_empty) {
                        view! { <Empty icon=IconName::Rocket text="No goals yet. Set one for this quarter." /> }.into_any()
                    } else {
                        view! {
                            <div class="pl-collab-grid pl-collab-grid--goals" role="table" aria-label="Goals">
                                <div class="pl-collab-grid__head" role="row">
                                    <span>"Goal"</span>
                                    <span>"Period"</span>
                                    <span>"Status"</span>
                                    <span>"Progress"</span>
                                    <span>"Owner"</span>
                                    <span>"Due date"</span>
                                </div>
                                <For each=rows key=|(g, d)| (g.id.clone(), g.updated_at.clone(), g.progress.to_bits(), *d) let:row>
                                    <GoalRow goal=row.0 depth=row.1 />
                                </For>
                            </div>
                        }
                            .into_any()
                    }
                }}
            </div>
        </CollabPage>
        <GoalDialog open=creating editing=None list=list parent=None />
    }
}

#[component]
fn GoalRow(goal: Goal, depth: usize) -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let owner = goal.owner_id.clone().unwrap_or_default();
    let owner_name = if owner.is_empty() {
        "No owner".to_owned()
    } else {
        untrack(|| person_name(g, &owner))
    };
    view! {
        <a class="pl-collab-grid__row" role="row" href=format!("/goals/{}", goal.id) data-testid="GoalRow">
            <span class="pl-collab-name" style=format!("padding-left:calc({depth} * var(--spacing-5))")>
                <Icon icon=if depth == 0 { IconName::Rocket } else { IconName::SubdirectoryRight } size=IconSize::Sm color="fg.muted" />
                <span class="pl-truncate">{goal.name.clone()}</span>
            </span>
            <span class="pl-text pl-text--sm">{if goal.time_period.is_empty() { "—".to_owned() } else { goal.time_period.clone() }}</span>
            <span><StatusBadge status=goal.status.clone() /></span>
            <span><ProgressBar value=goal.progress /></span>
            <span class="pl-collab-person">
                <TeammateAvatar teammate_id=owner size=AvatarSize::Xs show_profile=false />
                <span class="pl-truncate">{owner_name}</span>
            </span>
            <span class="pl-text pl-text--sm">{short_date(&goal.due_date, "—")}</span>
        </a>
    }
}

/// Create (with an optional parent) or edit a goal.
#[component]
fn GoalDialog(
    open: RwSignal<bool>,
    editing: Option<Signal<Option<Goal>>>,
    list: RwSignal<Vec<Goal>>,
    parent: Option<Signal<Option<String>>>,
) -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let navigate = crate::nav::stored_navigate();
    let name = RwSignal::new(String::new());
    let description = RwSignal::new(String::new());
    let parent_id = RwSignal::new(String::new());
    let owner = RwSignal::new(String::new());
    let period = RwSignal::new(String::new());
    let due = RwSignal::new(String::new());
    let status = RwSignal::new("ON_TRACK".to_owned());
    let source = RwSignal::new("MANUAL".to_owned());
    let manual = RwSignal::new(String::from("0"));
    let busy = RwSignal::new(false);
    Effect::new(move |_| {
        if !open.get() {
            return;
        }
        match editing.and_then(|e| e.get_untracked()) {
            Some(x) => {
                name.set(x.name);
                description.set(x.description);
                parent_id.set(x.parent_goal_id.unwrap_or_default());
                owner.set(x.owner_id.unwrap_or_default());
                period.set(x.time_period);
                due.set(date_input_value(&x.due_date));
                status.set(x.status);
                source.set(x.progress_source);
                manual.set(format!("{}", x.manual_progress.round() as i64));
            }
            None => {
                name.set(String::new());
                description.set(String::new());
                parent_id.set(parent.and_then(|p| p.get_untracked()).unwrap_or_default());
                owner.set(untrack(|| g.me_id()).unwrap_or_default());
                period.set(period_suggestions().remove(0));
                due.set(String::new());
                status.set("ON_TRACK".into());
                source.set("MANUAL".into());
                manual.set("0".into());
            }
        }
    });
    let editing_id = move || editing.and_then(|e| e.get_untracked()).map(|x| x.id);
    let save = move || {
        let Some(ws) = g.workspace_id() else { return };
        if name.get_untracked().trim().is_empty() {
            return;
        }
        let manual_v: f64 = manual.get_untracked().trim().parse().unwrap_or(0.0);
        let p = parent_id.get_untracked();
        let o = owner.get_untracked();
        let mut input = json!({
            "name": name.get_untracked(),
            "description": description.get_untracked(),
            "parentGoalId": if p.is_empty() { Value::Null } else { json!(p) },
            "ownerId": if o.is_empty() { Value::Null } else { json!(o) },
            "timePeriod": period.get_untracked(),
            "dueDate": date_input_to_api(&due.get_untracked()),
            "status": status.get_untracked(),
            "progressSource": source.get_untracked(),
            "manualProgress": manual_v.clamp(0.0, 100.0),
            "requestId": request_id(),
        });
        let id = editing_id();
        match &id {
            Some(id) => input["id"] = json!(id),
            None => input["workspaceId"] = json!(ws),
        }
        busy.set(true);
        spawn_local(async move {
            let r = match id {
                Some(_) => {
                    mutate::<Goal>(
                        q::UPDATE_GOAL,
                        "updateGoal",
                        json!({ "input": input }),
                        "Couldn't update the goal",
                    )
                    .await
                }
                None => {
                    mutate::<Goal>(
                        q::CREATE_GOAL,
                        "createGoal",
                        json!({ "input": input }),
                        "Couldn't create the goal",
                    )
                    .await
                }
            };
            busy.set(false);
            if let Some(goal) = r {
                let created = editing.is_none();
                let gid = goal.id.clone();
                let parent = goal.parent_goal_id.clone();
                apply_goal(list, Some(goal), &gid, false);
                if let Some(p) = parent {
                    list.update(|all| {
                        if let Some(x) = all.iter_mut().find(|x| x.id == p)
                            && !x.sub_goal_ids.contains(&gid)
                        {
                            x.sub_goal_ids.push(gid.clone());
                        }
                    });
                }
                open.set(false);
                if created {
                    navigate.with_value(|n| n(&format!("/goals/{gid}"), Default::default()));
                }
            }
        });
    };
    let is_edit = editing.is_some();
    view! {
        <Dialog open=open size="md">
            <DialogHeader>{if is_edit { "Edit goal" } else { "New goal" }}</DialogHeader>
            <DialogCloseButton />
            <DialogBody>
                <form class="pl-collab-form" on:submit=move |ev| { ev.prevent_default(); save(); }>
                    <label class="pl-collab-label" for="goal-name">"Goal"</label>
                    <Input id="goal-name" value=name placeholder="e.g. Grow weekly active teams by 20%" />
                    <label class="pl-collab-label" for="goal-desc">"Description"</label>
                    <Textarea value=description rows=2 placeholder="Why it matters and how you'll measure it" />
                    <div class="pl-collab-form__cols">
                        <div class="pl-flex-col">
                            <label class="pl-collab-label" for="goal-period">"Time period"</label>
                            <input
                                id="goal-period"
                                class="pl-input pl-input--sm"
                                list="goal-periods"
                                prop:value=move || period.get()
                                on:input=move |ev| period.set(event_target_value(&ev))
                            />
                            <datalist id="goal-periods">
                                {period_suggestions().into_iter().map(|p| view! { <option value=p></option> }).collect_view()}
                            </datalist>
                        </div>
                        <div class="pl-flex-col">
                            <label class="pl-collab-label" for="goal-due">"Due date"</label>
                            <input id="goal-due" type="date" class="pl-input pl-input--sm" prop:value=move || due.get() on:input=move |ev| due.set(event_target_value(&ev)) />
                        </div>
                    </div>
                    <div class="pl-collab-form__cols">
                        <div class="pl-flex-col">
                            <label class="pl-collab-label" for="goal-owner">"Owner"</label>
                            <OwnerSelect id="goal-owner" value=owner />
                        </div>
                        <div class="pl-flex-col">
                            <label class="pl-collab-label" for="goal-parent">"Parent goal"</label>
                            <select id="goal-parent" class="pl-collab-select" on:change=move |ev| parent_id.set(event_target_value(&ev))>
                                <option value="" selected=move || parent_id.get().is_empty()>"None (top-level)"</option>
                                {move || {
                                    let me = editing_id().unwrap_or_default();
                                    list.get()
                                        .into_iter()
                                        .filter(|x| x.id != me)
                                        .map(|x| {
                                            let id = x.id.clone();
                                            view! { <option value=x.id.clone() selected=move || parent_id.get() == id>{x.name.clone()}</option> }
                                        })
                                        .collect_view()
                                }}
                            </select>
                        </div>
                    </div>
                    <div class="pl-collab-form__cols">
                        <div class="pl-flex-col">
                            <label class="pl-collab-label" for="goal-status">"Status"</label>
                            <select id="goal-status" class="pl-collab-select" on:change=move |ev| status.set(event_target_value(&ev))>
                                {STATUSES.into_iter().map(|s| view! { <option value=s selected=move || status.get() == s>{status_label(s)}</option> }).collect_view()}
                            </select>
                        </div>
                        <div class="pl-flex-col">
                            <label class="pl-collab-label" for="goal-source">"Progress"</label>
                            <select id="goal-source" class="pl-collab-select" on:change=move |ev| source.set(event_target_value(&ev))>
                                {SOURCES.into_iter().map(|(v, l)| view! { <option value=v selected=move || source.get() == v>{l}</option> }).collect_view()}
                            </select>
                        </div>
                    </div>
                    <Show when=move || source.get() == "MANUAL">
                        <label class="pl-collab-label" for="goal-manual">"Progress (%)"</label>
                        <input id="goal-manual" type="number" min="0" max="100" class="pl-input pl-input--sm" prop:value=move || manual.get() on:input=move |ev| manual.set(event_target_value(&ev)) />
                    </Show>
                </form>
            </DialogBody>
            <DialogFooter>
                <Button variant=ButtonVariant::Ghost on:click=move |_| open.set(false)>"Cancel"</Button>
                <Button palette=Palette::Teal loading=busy disabled=Signal::derive(move || name.get().trim().is_empty()) on:click=move |_| save()>
                    {if is_edit { "Save" } else { "Create goal" }}
                </Button>
            </DialogFooter>
        </Dialog>
    }
}

/// `/goals/:goalId`.
#[component]
pub fn GoalPage() -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let cs = expect_context::<CollabState>();
    let params = use_params_map();
    let id = Memo::new(move |_| params.with(|p| p.get("goalId")).unwrap_or_default());
    let list = RwSignal::new(Vec::<Goal>::new());
    let loaded = RwSignal::new(false);
    let updates = RwSignal::new(Vec::<GoalUpdate>::new());
    let load_updates = move |gid: String| {
        spawn_local(async move {
            if let Ok(u) =
                fetch::<Vec<GoalUpdate>>(q::GOAL_UPDATES, "goalUpdates", json!({ "goalId": gid }))
                    .await
            {
                updates.set(u);
            }
        });
    };
    load_goals(list, loaded);
    Effect::new(move |_| load_updates(id.get()));
    live_goals(
        list,
        Some(Callback::new(move |gid: String| {
            if gid == id.get_untracked() {
                load_updates(gid);
            }
        })),
    );
    let goal = Signal::derive(move || {
        let gid = id.get();
        list.with(|l| l.iter().find(|x| x.id == gid).cloned())
    });
    let can_edit = Signal::derive(move || {
        let me = g.me_id().unwrap_or_default();
        let role = cs.role.get();
        goal.with(|x| {
            x.as_ref().is_some_and(|x| {
                role == "OWNER"
                    || role == "ADMIN"
                    || (role == "MEMBER"
                        && (x.owner_id.as_deref() == Some(me.as_str()) || x.created_by == me))
            })
        })
    });
    let editing = RwSignal::new(false);
    let adding_sub = RwSignal::new(false);
    let navigate = crate::nav::stored_navigate();
    let delete = move || {
        let Some(x) = goal.get_untracked() else {
            return;
        };
        spawn_local(async move {
            let r = mutate::<Value>(
                q::DELETE_GOAL,
                "deleteGoal",
                json!({ "input": { "id": x.id, "requestId": request_id() } }),
                "Couldn't delete the goal",
            )
            .await;
            if r.is_some() {
                navigate.with_value(|n| n("/goals", Default::default()));
            }
        });
    };
    let title = Signal::derive(move || {
        goal.with(|x| x.as_ref().map(|x| x.name.clone()))
            .unwrap_or_else(|| "Goal".into())
    });
    view! {
        <leptos_meta::Title text=move || format!("{} - Goals | Planio", title.get()) />
        <CollabPage
            title=title
            icon=IconName::Rocket
            testid="Goal"
            actions=move || {
                view! {
                    <a class="pl-text-link pl-text pl-text--sm" href="/goals">"All goals"</a>
                    <Show when=move || can_edit.get()>
                        <Button size=ButtonSize::Sm variant=ButtonVariant::Outline on:click=move |_| editing.set(true)>
                            <Icon icon=IconName::Pencil size=IconSize::Xs />
                            "Edit"
                        </Button>
                        <Button size=ButtonSize::Sm variant=ButtonVariant::Ghost palette=Palette::Red on:click=move |_| delete()>"Delete"</Button>
                    </Show>
                }
            }
        >
            {move || {
                if !loaded.get() {
                    view! { <div class="pl-collab-loading"><Spinner /></div> }.into_any()
                } else if goal.with(Option::is_none) {
                    view! {
                        <Empty icon=IconName::Rocket text="This goal doesn't exist, or you can't see it.">
                            <a class="pl-text-link" href="/goals">"Back to goals"</a>
                        </Empty>
                    }
                        .into_any()
                } else {
                    view! { <GoalBody goal=goal list=list updates=updates can_edit=can_edit adding_sub=adding_sub /> }.into_any()
                }
            }}
        </CollabPage>
        <GoalDialog open=editing editing=Some(goal) list=list parent=None />
        <GoalDialog open=adding_sub editing=None list=list parent=Some(Signal::derive(move || Some(id.get()))) />
    }
}

/// Run a goal mutation returning the goal; apply it to `list`.
fn goal_mutation(
    list: RwSignal<Vec<Goal>>,
    doc: &'static str,
    field: &'static str,
    input: Value,
    error: &'static str,
) {
    spawn_local(async move {
        if let Some(goal) = mutate::<Goal>(doc, field, json!({ "input": input }), error).await {
            let id = goal.id.clone();
            apply_goal(list, Some(goal), &id, false);
        }
    });
}

#[component]
fn GoalBody(
    goal: Signal<Option<Goal>>,
    list: RwSignal<Vec<Goal>>,
    updates: RwSignal<Vec<GoalUpdate>>,
    #[prop(into)] can_edit: Signal<bool>,
    adding_sub: RwSignal<bool>,
) -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let x = move || goal.get().unwrap_or_default();
    let gid = move || goal.with(|x| x.as_ref().map(|x| x.id.clone()).unwrap_or_default());
    // Optimistic field edit with rollback.
    let set_field = move |field: &'static str,
                          value: Value,
                          apply: Box<dyn FnOnce(&mut Goal) + Send + Sync>| {
        let id = gid();
        let before = list.get_untracked();
        list.update(|all| {
            if let Some(x) = all.iter_mut().find(|x| x.id == id) {
                apply(x);
            }
        });
        let mut input = json!({ "id": id, "requestId": request_id() });
        input[field] = value;
        spawn_local(async move {
            match mutate::<Goal>(
                q::UPDATE_GOAL,
                "updateGoal",
                json!({ "input": input }),
                "Couldn't update the goal",
            )
            .await
            {
                Some(goal) => {
                    let id = goal.id.clone();
                    apply_goal(list, Some(goal), &id, false);
                }
                None => list.set(before),
            }
        });
    };
    let link = move |kind: &'static str, target: String, add: bool| {
        if target.is_empty() {
            return;
        }
        let input = json!({ "goalId": gid(), kind: target, "requestId": request_id() });
        if add {
            goal_mutation(
                list,
                q::LINK_GOAL,
                "linkGoal",
                input,
                "Couldn't link it to the goal",
            );
        } else {
            // Optimistic unlink.
            let id = gid();
            list.update(|all| {
                if let Some(x) = all.iter_mut().find(|x| x.id == id) {
                    x.projects.retain(|p| p.project_id != target);
                    x.tasks.retain(|t| t.task_id != target);
                }
            });
            goal_mutation(
                list,
                q::UNLINK_GOAL,
                "unlinkGoal",
                input,
                "Couldn't unlink it",
            );
        }
    };
    let sub_goals = move || {
        let ids = x().sub_goal_ids;
        list.with(|l| {
            l.iter()
                .filter(|g| ids.contains(&g.id))
                .cloned()
                .collect::<Vec<_>>()
        })
    };
    let parent = move || {
        let p = x().parent_goal_id?;
        list.with(|l| {
            l.iter()
                .find(|g| g.id == p)
                .map(|g| (g.id.clone(), g.name.clone()))
        })
    };
    view! {
        <div class="pl-collab-body">
            {move || parent().map(|(pid, name)| view! {
                <a class="pl-text-link pl-text pl-text--sm" href=format!("/goals/{pid}")>{format!("↑ Part of {name}")}</a>
            })}
            <div class="pl-collab-summary">
                <div class="pl-collab-summary__item">
                    <span class="pl-collab-label">"Status"</span>
                    {move || {
                        if can_edit.get() {
                            view! {
                                <select class="pl-collab-select" aria-label="Status" on:change=move |ev| {
                                    let v = event_target_value(&ev);
                                    let v2 = v.clone();
                                    set_field("status", json!(v), Box::new(move |g| g.status = v2));
                                }>
                                    {STATUSES.into_iter().map(|s| view! { <option value=s selected=move || x().status == s>{status_label(s)}</option> }).collect_view()}
                                </select>
                            }
                                .into_any()
                        } else {
                            view! { <StatusBadge status=Signal::derive(move || x().status) /> }.into_any()
                        }
                    }}
                </div>
                <div class="pl-collab-summary__item" style="min-width:14rem">
                    <span class="pl-collab-label">
                        {move || format!("Progress · {}", SOURCES.iter().find(|s| s.0 == x().progress_source).map(|s| s.1).unwrap_or(""))}
                    </span>
                    <ProgressBar value=Signal::derive(move || x().progress) />
                    <Show when=move || can_edit.get() && x().progress_source == "MANUAL">
                        <input
                            type="range"
                            min="0"
                            max="100"
                            step="5"
                            aria-label="Progress"
                            class="pl-collab-range"
                            prop:value=move || x().manual_progress.to_string()
                            on:change=move |ev| {
                                let v: f64 = event_target_value(&ev).parse().unwrap_or(0.0);
                                set_field("manualProgress", json!(v), Box::new(move |g| { g.manual_progress = v; g.progress = v; }));
                            }
                        />
                    </Show>
                </div>
                <div class="pl-collab-summary__item">
                    <span class="pl-collab-label">"Owner"</span>
                    <span class="pl-collab-person">
                        <TeammateAvatar teammate_id=Signal::derive(move || x().owner_id.unwrap_or_default()) size=AvatarSize::Xs show_profile=false />
                        {move || x().owner_id.map(|o| person_name(g, &o)).unwrap_or_else(|| "No owner".into())}
                    </span>
                </div>
                <div class="pl-collab-summary__item">
                    <span class="pl-collab-label">"Time period"</span>
                    <span class="pl-text pl-text--sm">{move || { let p = x().time_period; if p.is_empty() { "—".into() } else { p } }}</span>
                </div>
                <div class="pl-collab-summary__item">
                    <span class="pl-collab-label">"Due date"</span>
                    <span class="pl-text pl-text--sm">{move || short_date(&x().due_date, "No due date")}</span>
                </div>
            </div>
            <Show when=move || !x().description.is_empty()>
                <p class="pl-collab-description">{move || x().description}</p>
            </Show>

            <div class="pl-collab-section__head">
                <h3 class="pl-collab-section__title">"Sub-goals"</h3>
                <Show when=move || can_edit.get()>
                    <Button size=ButtonSize::Xs variant=ButtonVariant::Outline on:click=move |_| adding_sub.set(true)>
                        <Icon icon=IconName::Plus size=IconSize::Xs />
                        "Add sub-goal"
                    </Button>
                </Show>
            </div>
            <div class="pl-collab-list">
                <For each=sub_goals key=|s| (s.id.clone(), s.progress.to_bits(), s.status.clone()) let:s>
                    <a class="pl-collab-list__row" href=format!("/goals/{}", s.id)>
                        <Icon icon=IconName::SubdirectoryRight size=IconSize::Sm color="fg.muted" />
                        <span class="pl-flex-1 pl-truncate">{s.name.clone()}</span>
                        <StatusBadge status=s.status.clone() />
                        <ProgressBar value=s.progress compact=true />
                    </a>
                </For>
                <Show when=move || x().sub_goal_ids.is_empty()>
                    <p class="pl-text pl-text--sm pl-collab-muted">"No sub-goals."</p>
                </Show>
            </div>

            <h3 class="pl-collab-section__title">"Linked projects"</h3>
            <div class="pl-collab-list">
                <For each=move || x().projects key=|p| (p.project_id.clone(), p.progress.to_bits()) let:p>
                    {
                        let pid = StoredValue::new(p.project_id.clone());
                        view! {
                            <div class="pl-collab-list__row">
                                <span class="pl-collab-swatch" style=move || format!("background:{}", token(&g.project_color(&pid.get_value())))></span>
                                <a class="pl-flex-1 pl-truncate pl-link" href=format!("/projects/{}/overview", p.project_id)>{p.name.clone()}</a>
                                <StatusBadge status=p.status.clone() />
                                <ProgressBar value=p.progress compact=true />
                                <Show when=move || can_edit.get()>
                                    <IconButton label="Unlink project" variant=ButtonVariant::Ghost size=ButtonSize::Xs on:click=move |_| link("projectId", pid.get_value(), false)>
                                        <Icon icon=IconName::X size=IconSize::Xs color="fg.muted" />
                                    </IconButton>
                                </Show>
                            </div>
                        }
                    }
                </For>
                <Show when=move || can_edit.get()>
                    <select class="pl-collab-select" aria-label="Link a project" on:change=move |ev| {
                        link("projectId", event_target_value(&ev), true);
                        reset_select(&ev);
                    }>
                        <option value="">"+ Link a project…"</option>
                        {move || {
                            let inside: Vec<String> = x().projects.into_iter().map(|p| p.project_id).collect();
                            g.projects.all().into_iter().filter(|p| !inside.contains(&p.id)).map(|p| view! { <option value=p.id.clone()>{p.name.clone()}</option> }).collect_view()
                        }}
                    </select>
                </Show>
            </div>

            <h3 class="pl-collab-section__title">"Linked tasks"</h3>
            <div class="pl-collab-list">
                <For each=move || x().tasks key=|t| (t.task_id.clone(), t.completed) let:t>
                    {
                        let tid = StoredValue::new(t.task_id.clone());
                        view! {
                            <div class="pl-collab-list__row">
                                <Icon
                                    icon=if t.completed { IconName::CheckCircleFilled } else { IconName::CheckCircle }
                                    size=IconSize::Sm
                                    color=if t.completed { "teal.400" } else { "gray.500" }
                                />
                                <a class="pl-flex-1 pl-truncate pl-link" href=format!("/search/task/{}", t.task_id) data-completed=t.completed.then_some("")>{t.name.clone()}</a>
                                <span class="pl-text pl-text--xs pl-collab-muted">{short_date(&t.due_date, "")}</span>
                                <Show when=move || can_edit.get()>
                                    <IconButton label="Unlink task" variant=ButtonVariant::Ghost size=ButtonSize::Xs on:click=move |_| link("taskId", tid.get_value(), false)>
                                        <Icon icon=IconName::X size=IconSize::Xs color="fg.muted" />
                                    </IconButton>
                                </Show>
                            </div>
                        }
                    }
                </For>
                <Show when=move || can_edit.get()>
                    <TaskLinker on_pick=Callback::new(move |tid: String| link("taskId", tid, true)) />
                </Show>
            </div>

            <h3 class="pl-collab-section__title">"Updates and comments"</h3>
            <GoalUpdates goal=goal updates=updates can_edit=can_edit />
        </div>
    }
}

/// A search box that finds tasks of the workspace to link.
#[component]
fn TaskLinker(#[prop(into)] on_pick: Callback<String>) -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let text = RwSignal::new(String::new());
    let results = RwSignal::new(Vec::<(String, String)>::new());
    let seq = StoredValue::new(0u64);
    Effect::new(move |_| {
        let t = text.get();
        let Some(ws) = g.workspace_id() else { return };
        if t.trim().len() < 2 {
            results.set(Vec::new());
            return;
        }
        seq.update_value(|s| *s += 1);
        let mine = seq.get_value();
        spawn_local(async move {
            #[derive(Deserialize)]
            struct T {
                id: String,
                name: String,
            }
            if let Ok(r) = fetch::<Vec<T>>(
                q::SEARCH_TASKS,
                "searchTasks",
                json!({ "workspaceId": ws, "filter": { "text": t }, "limit": 8 }),
            )
            .await
                && seq.get_value() == mine
            {
                results.set(r.into_iter().map(|t| (t.id, t.name)).collect());
            }
        });
    });
    view! {
        <div class="pl-collab-picker">
            <input
                class="pl-input pl-input--sm"
                placeholder="+ Link a task: type to search…"
                aria-label="Link a task"
                prop:value=move || text.get()
                on:input=move |ev| text.set(event_target_value(&ev))
            />
            <Show when=move || !results.with(Vec::is_empty)>
                <div class="pl-collab-picker__menu" role="listbox">
                    <For each=move || results.get() key=|r| r.0.clone() let:r>
                        {
                            let id = r.0.clone();
                            view! {
                                <button type="button" class="pl-collab-picker__item" role="option" on:click=move |_| {
                                    on_pick.run(id.clone());
                                    text.set(String::new());
                                    results.set(Vec::new());
                                }>
                                    <Icon icon=IconName::CheckCircle size=IconSize::Sm color="gray.500" />
                                    <span class="pl-truncate">{r.1.clone()}</span>
                                </button>
                            }
                        }
                    </For>
                </div>
            </Show>
        </div>
    }
}

#[component]
fn GoalUpdates(
    goal: Signal<Option<Goal>>,
    updates: RwSignal<Vec<GoalUpdate>>,
    #[prop(into)] can_edit: Signal<bool>,
) -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let cs = expect_context::<CollabState>();
    let body = RwSignal::new(String::new());
    let status = RwSignal::new(String::new());
    let busy = RwSignal::new(false);
    let post = move || {
        let Some(x) = goal.get_untracked() else {
            return;
        };
        let text = body.get_untracked();
        let st = status.get_untracked();
        if text.trim().is_empty() && st.is_empty() {
            return;
        }
        // Optimistic: show it right away.
        let temp = GoalUpdate {
            id: format!("tmp-{}", request_id()),
            goal_id: x.id.clone(),
            teammate_id: g.me_id().unwrap_or_default(),
            status: (!st.is_empty()).then(|| st.clone()),
            body: text.trim().to_owned(),
            created_at: chrono::Utc::now().to_rfc3339(),
        };
        let temp_id = temp.id.clone();
        updates.update(|u| u.push(temp));
        body.set(String::new());
        status.set(String::new());
        busy.set(true);
        spawn_local(async move {
            let r = mutate::<GoalUpdate>(
                q::CREATE_GOAL_UPDATE,
                "createGoalUpdate",
                json!({ "input": { "goalId": x.id, "status": if st.is_empty() { Value::Null } else { json!(st) }, "body": text, "requestId": request_id() } }),
                "Couldn't post the update",
            )
            .await;
            busy.set(false);
            match r {
                Some(u) => updates.update(|all| {
                    if let Some(t) = all.iter_mut().find(|t| t.id == temp_id) {
                        *t = u;
                    }
                }),
                None => {
                    updates.update(|all| all.retain(|t| t.id != temp_id));
                    body.set(text);
                }
            }
        });
    };
    let remove = move |id: String| {
        let before = updates.get_untracked();
        updates.update(|u| u.retain(|x| x.id != id));
        spawn_local(async move {
            if mutate::<Value>(
                q::DELETE_GOAL_UPDATE,
                "deleteGoalUpdate",
                json!({ "input": { "id": id, "requestId": request_id() } }),
                "Couldn't delete the update",
            )
            .await
            .is_none()
            {
                updates.set(before);
            }
        });
    };
    view! {
        <div class="pl-collab-feed" data-testid="GoalUpdates">
            <For each=move || updates.get() key=|u| u.id.clone() let:u>
                {
                    let uid = StoredValue::new(u.id.clone());
                    let mine = Some(u.teammate_id.clone()) == untrack(|| g.me_id());
                    let admin = super::model::is_admin(&cs.role.get_untracked());
                    view! {
                        <div class="pl-collab-feed__item">
                            <TeammateAvatar teammate_id=u.teammate_id.clone() size=AvatarSize::Sm show_profile=false />
                            <div class="pl-flex-col pl-flex-1" style="min-width:0">
                                <span class="pl-text pl-text--sm">
                                    <strong>{untrack(|| person_name(g, &u.teammate_id))}</strong>
                                    <span class="pl-collab-muted">{format!(" · {}", format_created_at(&u.created_at, tz_offset()))}</span>
                                </span>
                                {u.status.clone().map(|s| view! { <span><StatusBadge status=s /></span> })}
                                <p class="pl-collab-feed__body">{u.body.clone()}</p>
                            </div>
                            {(mine || admin).then(|| view! {
                                <IconButton label="Delete" variant=ButtonVariant::Ghost size=ButtonSize::Xs on:click=move |_| remove(uid.get_value())>
                                    <Icon icon=IconName::TrashAlt size=IconSize::Xs color="fg.muted" />
                                </IconButton>
                            })}
                        </div>
                    }
                }
            </For>
            <div class="pl-collab-composer">
                <Textarea value=body rows=2 placeholder="Write an update or a comment…" />
                <div class="pl-collab-row">
                    <Show when=move || can_edit.get()>
                        <select class="pl-collab-select" aria-label="Update kind" on:change=move |ev| status.set(event_target_value(&ev))>
                            <option value="" selected=move || status.get().is_empty()>"Comment"</option>
                            {STATUSES.into_iter().map(|s| view! { <option value=s selected=move || status.get() == s>{format!("Status: {}", status_label(s))}</option> }).collect_view()}
                        </select>
                    </Show>
                    <div class="pl-flex-1"></div>
                    <Button palette=Palette::Teal size=ButtonSize::Sm loading=busy disabled=Signal::derive(move || body.get().trim().is_empty() && status.get().is_empty()) on:click=move |_| post()>
                        "Post"
                    </Button>
                </div>
            </div>
        </div>
    }
}
