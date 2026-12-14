//! Portfolios: `/portfolios` (list) and `/portfolios/:portfolioId` (projects,
//! a due-date timeline and members). Live over `portfolioChanged`.

use chrono::{Datelike, NaiveDate};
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
    model::{Portfolio, PortfolioEvent},
};
use crate::{
    components::ui::{
        AvatarSize, Button, ButtonSize, ButtonVariant, Dialog, DialogBody, DialogCloseButton,
        DialogFooter, DialogHeader, Icon, IconButton, IconName, IconSize, Input, Palette, Spinner,
        Textarea,
        dates::{parse_local, today_local, tz_offset},
        token, use_toasts,
    },
    features::teammate::TeammateAvatar,
    realtime::{request_id, use_subscription},
    state::global::GlobalState,
};

pub const COLORS: [&str; 8] = [
    "teal.400",
    "blue.400",
    "purple.400",
    "pink.400",
    "red.400",
    "orange.400",
    "yellow.400",
    "green.400",
];

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Changed {
    portfolio_changed: PortfolioEvent,
}

/// Keep `list` in sync with other clients.
fn live_portfolios(list: RwSignal<Vec<Portfolio>>) {
    let g = expect_context::<GlobalState>();
    use_subscription::<Changed, _, _>(
        q::PORTFOLIO_CHANGED,
        move || {
            g.workspace_id()
                .map(|id| json!({ "workspaceId": id, "requestId": request_id() }))
        },
        move |d| {
            let ev = d.portfolio_changed;
            list.update(|all| match ev.portfolio {
                Some(p) if !ev.deleted => {
                    if let Some(x) = all.iter_mut().find(|x| x.id == p.id) {
                        *x = p;
                    } else {
                        all.push(p);
                        all.sort_by_key(|p| p.name.to_lowercase());
                    }
                }
                _ => all.retain(|x| x.id != ev.id),
            });
        },
    );
}

/// `/portfolios`.
#[component]
pub fn PortfoliosPage() -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let cs = expect_context::<CollabState>();
    let list = RwSignal::new(Vec::<Portfolio>::new());
    let loaded = RwSignal::new(false);
    Effect::new(move |_| {
        if let Some(ws) = g.workspace_id() {
            spawn_local(async move {
                match fetch::<Vec<Portfolio>>(
                    q::PORTFOLIOS,
                    "portfolios",
                    json!({ "workspaceId": ws }),
                )
                .await
                {
                    Ok(p) => list.set(p),
                    Err(e) => {
                        use_toasts().error("Couldn't load portfolios", e);
                    }
                }
                loaded.set(true);
            });
        }
    });
    live_portfolios(list);
    let creating = RwSignal::new(false);
    let can_create = Signal::derive(move || {
        let r = cs.role.get();
        !r.is_empty() && r != "GUEST"
    });
    view! {
        <leptos_meta::Title text="Portfolios | Planio" />
        <CollabPage
            title="Portfolios"
            icon=IconName::BarChart
            testid="Portfolios"
            actions=move || {
                view! {
                    <Show when=move || can_create.get()>
                        <Button palette=Palette::Teal size=ButtonSize::Xs on:click=move |_| creating.set(true)>
                            <Icon icon=IconName::Plus size=IconSize::Xs />
                            "New portfolio"
                        </Button>
                    </Show>
                }
            }
        >
            <div class="pl-collab-body">
                <p class="pl-collab-intro">
                    "Portfolios group projects so you can follow their status, progress and due dates in one place."
                </p>
                {move || {
                    if !loaded.get() {
                        view! { <div class="pl-collab-loading"><Spinner /></div> }.into_any()
                    } else if list.with(Vec::is_empty) {
                        view! { <Empty icon=IconName::BarChart text="No portfolios yet. Create one to track several projects together." /> }.into_any()
                    } else {
                        view! {
                            <div class="pl-collab-grid" role="table" aria-label="Portfolios">
                                <div class="pl-collab-grid__head" role="row">
                                    <span>"Name"</span>
                                    <span>"Status"</span>
                                    <span>"Progress"</span>
                                    <span>"Owner"</span>
                                    <span>"Due date"</span>
                                    <span>"Projects"</span>
                                </div>
                                <For each=move || list.get() key=|p| (p.id.clone(), p.updated_at.clone(), p.status.clone(), p.progress.to_bits()) let:p>
                                    <PortfolioRow p=p />
                                </For>
                            </div>
                        }
                            .into_any()
                    }
                }}
            </div>
        </CollabPage>
        <PortfolioDialog open=creating editing=None list=list />
    }
}

#[component]
fn PortfolioRow(p: Portfolio) -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let owner = p.owner_id.clone().unwrap_or_default();
    let owner_name = {
        let o = owner.clone();
        move || {
            if o.is_empty() {
                "No owner".to_owned()
            } else {
                person_name(g, &o)
            }
        }
    };
    let status = p.status.clone();
    let progress = p.progress;
    view! {
        <a class="pl-collab-grid__row" role="row" href=format!("/portfolios/{}", p.id) data-testid="PortfolioRow">
            <span class="pl-collab-name">
                <span class="pl-collab-swatch" style=format!("background:{}", token(&p.color))></span>
                <span class="pl-truncate">{p.name.clone()}</span>
            </span>
            <span><StatusBadge status=status /></span>
            <span><ProgressBar value=progress /></span>
            <span class="pl-collab-person">
                <TeammateAvatar teammate_id=owner size=AvatarSize::Xs show_profile=false />
                <span class="pl-truncate">{owner_name}</span>
            </span>
            <span class="pl-text pl-text--sm">{short_date(&p.due_date, "—")}</span>
            <span class="pl-text pl-text--sm">{p.projects.len()}</span>
        </a>
    }
}

/// Create (`editing` None) or edit a portfolio.
#[component]
fn PortfolioDialog(
    open: RwSignal<bool>,
    editing: Option<RwSignal<Option<Portfolio>>>,
    list: RwSignal<Vec<Portfolio>>,
) -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let name = RwSignal::new(String::new());
    let description = RwSignal::new(String::new());
    let color = RwSignal::new(COLORS[0].to_owned());
    let owner = RwSignal::new(String::new());
    let due = RwSignal::new(String::new());
    let projects = RwSignal::new(Vec::<String>::new());
    let busy = RwSignal::new(false);
    Effect::new(move |_| {
        if open.get() {
            let current = editing.and_then(|e| e.get_untracked());
            match current {
                Some(p) => {
                    name.set(p.name);
                    description.set(p.description);
                    color.set(p.color);
                    owner.set(p.owner_id.unwrap_or_default());
                    due.set(date_input_value(&p.due_date));
                }
                None => {
                    name.set(String::new());
                    description.set(String::new());
                    color.set(COLORS[0].to_owned());
                    owner.set(untrack(|| g.me_id()).unwrap_or_default());
                    due.set(String::new());
                    projects.set(Vec::new());
                }
            }
        }
    });
    let navigate = crate::nav::stored_navigate();
    let save = move || {
        let Some(ws) = g.workspace_id() else { return };
        let n = name.get_untracked();
        if n.trim().is_empty() {
            return;
        }
        busy.set(true);
        let due_api = date_input_to_api(&due.get_untracked());
        let owner_id = owner.get_untracked();
        let current = editing.and_then(|e| e.get_untracked());
        spawn_local(async move {
            let r = match &current {
                None => {
                    mutate::<Portfolio>(
                        q::CREATE_PORTFOLIO,
                        "createPortfolio",
                        json!({ "input": {
                            "workspaceId": ws, "name": n, "description": description.get_untracked(),
                            "color": color.get_untracked(),
                            "ownerId": if owner_id.is_empty() { None } else { Some(owner_id) },
                            "dueDate": due_api, "projectIds": projects.get_untracked(), "requestId": request_id()
                        } }),
                        "Couldn't create the portfolio",
                    )
                    .await
                }
                Some(p) => {
                    mutate::<Portfolio>(
                        q::UPDATE_PORTFOLIO,
                        "updatePortfolio",
                        json!({ "input": {
                            "id": p.id, "name": n, "description": description.get_untracked(),
                            "color": color.get_untracked(),
                            "ownerId": if owner_id.is_empty() { Value::Null } else { json!(owner_id) },
                            "dueDate": due_api, "requestId": request_id()
                        } }),
                        "Couldn't update the portfolio",
                    )
                    .await
                }
            };
            busy.set(false);
            if let Some(p) = r {
                open.set(false);
                if let Some(e) = editing {
                    e.set(Some(p.clone()));
                }
                let created = current.is_none();
                list.update(|all| {
                    if let Some(x) = all.iter_mut().find(|x| x.id == p.id) {
                        *x = p.clone();
                    } else {
                        all.push(p.clone());
                    }
                });
                if created {
                    navigate.with_value(|nav| {
                        nav(&format!("/portfolios/{}", p.id), Default::default())
                    });
                }
            }
        });
    };
    let is_edit = editing.is_some();
    view! {
        <Dialog open=open size="md">
            <DialogHeader>{if is_edit { "Edit portfolio" } else { "New portfolio" }}</DialogHeader>
            <DialogCloseButton />
            <DialogBody>
                <form class="pl-collab-form" on:submit=move |ev| { ev.prevent_default(); save(); }>
                    <label class="pl-collab-label" for="pf-name">"Name"</label>
                    <Input id="pf-name" value=name placeholder="e.g. Q4 launches" />
                    <label class="pl-collab-label" for="pf-desc">"Description"</label>
                    <Textarea value=description rows=2 placeholder="What these projects have in common" />
                    <div class="pl-collab-form__cols">
                        <div class="pl-flex-col">
                            <label class="pl-collab-label" for="pf-owner">"Owner"</label>
                            <OwnerSelect id="pf-owner" value=owner />
                        </div>
                        <div class="pl-flex-col">
                            <label class="pl-collab-label" for="pf-due">"Due date"</label>
                            <input
                                id="pf-due"
                                type="date"
                                class="pl-input pl-input--sm"
                                prop:value=move || due.get()
                                on:input=move |ev| due.set(event_target_value(&ev))
                            />
                        </div>
                    </div>
                    <span class="pl-collab-label">"Color"</span>
                    <div class="pl-collab-colors" role="radiogroup" aria-label="Color">
                        {COLORS
                            .into_iter()
                            .map(|c| {
                                view! {
                                    <button
                                        type="button"
                                        role="radio"
                                        class="pl-collab-color"
                                        aria-label=c
                                        aria-checked=move || (color.get() == c).to_string()
                                        style=format!("background:{}", token(c))
                                        on:click=move |_| color.set(c.to_owned())
                                    ></button>
                                }
                            })
                            .collect_view()}
                    </div>
                    {(!is_edit)
                        .then(|| {
                            view! {
                                <span class="pl-collab-label">"Projects"</span>
                                <div class="pl-collab-checklist">
                                    <For each=move || g.projects.all() key=|p| p.id.clone() let:p>
                                        {
                                            let id = StoredValue::new(p.id.clone());
                                            view! {
                                                <label class="pl-collab-check">
                                                    <input
                                                        type="checkbox"
                                                        prop:checked=move || projects.with(|v| v.contains(&id.get_value()))
                                                        on:change=move |_| {
                                                            let pid = id.get_value();
                                                            projects.update(|v| {
                                                                if v.contains(&pid) { v.retain(|x| *x != pid) } else { v.push(pid) }
                                                            });
                                                        }
                                                    />
                                                    {p.name.clone()}
                                                </label>
                                            }
                                        }
                                    </For>
                                </div>
                            }
                        })}
                </form>
            </DialogBody>
            <DialogFooter>
                <Button variant=ButtonVariant::Ghost on:click=move |_| open.set(false)>"Cancel"</Button>
                <Button
                    palette=Palette::Teal
                    loading=busy
                    disabled=Signal::derive(move || name.get().trim().is_empty())
                    on:click=move |_| save()
                >
                    {if is_edit { "Save" } else { "Create portfolio" }}
                </Button>
            </DialogFooter>
        </Dialog>
    }
}

/// A `<select>` of the workspace's members (plus "No owner").
#[component]
pub fn OwnerSelect(#[prop(into)] id: String, value: RwSignal<String>) -> impl IntoView {
    let g = expect_context::<GlobalState>();
    view! {
        <select id=id class="pl-collab-select" on:change=move |ev| value.set(event_target_value(&ev))>
            <option value="" selected=move || value.get().is_empty()>"No owner"</option>
            {move || {
                let mut people: Vec<(String, String)> = g.teammates.all().into_iter().map(|t| (t.id, t.name)).collect();
                if let Some(me) = g.me.get()
                    && !people.iter().any(|(id, _)| *id == me.id)
                {
                    people.insert(0, (me.id, me.name));
                }
                people
                    .into_iter()
                    .map(|(id, name)| {
                        let sel = id.clone();
                        view! { <option value=id selected=move || value.get() == sel>{name}</option> }
                    })
                    .collect_view()
            }}
        </select>
    }
}

/// `/portfolios/:portfolioId`.
#[component]
pub fn PortfolioPage() -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let cs = expect_context::<CollabState>();
    let params = use_params_map();
    let id = Memo::new(move |_| params.with(|p| p.get("portfolioId")).unwrap_or_default());
    let portfolio = RwSignal::new(None::<Portfolio>);
    let missing = RwSignal::new(false);
    let list = RwSignal::new(Vec::<Portfolio>::new());
    Effect::new(move |_| {
        let pid = id.get();
        spawn_local(async move {
            match fetch::<Portfolio>(q::PORTFOLIO, "portfolio", json!({ "id": pid })).await {
                Ok(p) => {
                    list.set(vec![p.clone()]);
                    portfolio.set(Some(p));
                }
                Err(_) => missing.set(true),
            }
        });
    });
    live_portfolios(list);
    // The live list carries this portfolio's updates.
    Effect::new(move |_| {
        let pid = id.get();
        let found = list.with(|l| l.iter().find(|p| p.id == pid).cloned());
        match found {
            Some(p) => portfolio.set(Some(p)),
            None if portfolio.get_untracked().is_some() => {
                portfolio.set(None);
                missing.set(true);
            }
            None => {}
        }
    });
    let editing = RwSignal::new(false);
    let can_edit = Signal::derive(move || {
        let me = g.me_id().unwrap_or_default();
        let role = cs.role.get();
        portfolio.with(|p| {
            p.as_ref().is_some_and(|p| {
                role == "OWNER"
                    || role == "ADMIN"
                    || (role == "MEMBER"
                        && (p.owner_id.as_deref() == Some(me.as_str()) || p.created_by == me))
            })
        })
    });
    let title = Signal::derive(move || {
        portfolio
            .with(|p| p.as_ref().map(|p| p.name.clone()))
            .unwrap_or_else(|| "Portfolio".into())
    });
    let navigate = crate::nav::stored_navigate();
    let delete = move || {
        let Some(p) = portfolio.get_untracked() else {
            return;
        };
        spawn_local(async move {
            let r = mutate::<Value>(
                q::DELETE_PORTFOLIO,
                "deletePortfolio",
                json!({ "input": { "id": p.id, "requestId": request_id() } }),
                "Couldn't delete the portfolio",
            )
            .await;
            if r.is_some() {
                navigate.with_value(|n| n("/portfolios", Default::default()));
            }
        });
    };
    let edit_signal = RwSignal::new(None::<Portfolio>);
    Effect::new(move |_| edit_signal.set(portfolio.get()));
    view! {
        <leptos_meta::Title text=move || format!("{} - Portfolios | Planio", title.get()) />
        <CollabPage
            title=title
            icon=IconName::BarChart
            testid="Portfolio"
            actions=move || {
                view! {
                    <a class="pl-text-link pl-text pl-text--sm" href="/portfolios">"All portfolios"</a>
                    <Show when=move || can_edit.get()>
                        <Button size=ButtonSize::Sm variant=ButtonVariant::Outline on:click=move |_| editing.set(true)>
                            <Icon icon=IconName::Pencil size=IconSize::Xs />
                            "Edit"
                        </Button>
                        <Button size=ButtonSize::Sm variant=ButtonVariant::Ghost palette=Palette::Red on:click=move |_| delete()>
                            "Delete"
                        </Button>
                    </Show>
                }
            }
        >
            {move || {
                if missing.get() {
                    view! {
                        <Empty icon=IconName::BarChart text="This portfolio doesn't exist, or you can't see it.">
                            <a class="pl-text-link" href="/portfolios">"Back to portfolios"</a>
                        </Empty>
                    }
                        .into_any()
                } else if portfolio.with(Option::is_none) {
                    view! { <div class="pl-collab-loading"><Spinner /></div> }.into_any()
                } else {
                    view! { <PortfolioBody portfolio=portfolio list=list can_edit=can_edit /> }.into_any()
                }
            }}
        </CollabPage>
        <PortfolioDialog open=editing editing=Some(edit_signal) list=list />
    }
}

/// Apply a membership / project change optimistically, then replace with the server's result.
fn portfolio_change(
    portfolio: RwSignal<Option<Portfolio>>,
    list: RwSignal<Vec<Portfolio>>,
    doc: &'static str,
    field: &'static str,
    input: Value,
    apply: impl FnOnce(&mut Portfolio),
    error: &'static str,
) {
    let before = portfolio.get_untracked();
    portfolio.update(|p| {
        if let Some(p) = p {
            apply(p);
        }
    });
    spawn_local(async move {
        match mutate::<Portfolio>(doc, field, json!({ "input": input }), error).await {
            Some(p) => {
                list.update(|all| {
                    if let Some(x) = all.iter_mut().find(|x| x.id == p.id) {
                        *x = p.clone();
                    }
                });
                portfolio.set(Some(p));
            }
            None => portfolio.set(before),
        }
    });
}

#[component]
fn PortfolioBody(
    portfolio: RwSignal<Option<Portfolio>>,
    list: RwSignal<Vec<Portfolio>>,
    #[prop(into)] can_edit: Signal<bool>,
) -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let p = move || portfolio.get().unwrap_or_default();
    let pid = move || portfolio.with(|p| p.as_ref().map(|p| p.id.clone()).unwrap_or_default());
    let add_project = move |project_id: String| {
        if project_id.is_empty() {
            return;
        }
        let name = g
            .projects
            .with(&project_id, |x| x.map(|x| x.name.clone()))
            .unwrap_or_default();
        let input =
            json!({ "portfolioId": pid(), "projectId": project_id, "requestId": request_id() });
        portfolio_change(
            portfolio,
            list,
            q::ADD_PORTFOLIO_PROJECT,
            "addPortfolioProject",
            input,
            move |p| {
                p.projects.push(super::model::ProjectSummary {
                    project_id,
                    name,
                    status: "NOT_STARTED".into(),
                    ..Default::default()
                })
            },
            "Couldn't add the project",
        );
    };
    let remove_project = move |project_id: String| {
        let input =
            json!({ "portfolioId": pid(), "projectId": project_id, "requestId": request_id() });
        portfolio_change(
            portfolio,
            list,
            q::REMOVE_PORTFOLIO_PROJECT,
            "removePortfolioProject",
            input,
            move |p| p.projects.retain(|x| x.project_id != project_id),
            "Couldn't remove the project",
        );
    };
    let add_member = move |teammate_id: String| {
        if teammate_id.is_empty() {
            return;
        }
        let input =
            json!({ "portfolioId": pid(), "teammateId": teammate_id, "requestId": request_id() });
        portfolio_change(
            portfolio,
            list,
            q::ADD_PORTFOLIO_MEMBER,
            "addPortfolioMember",
            input,
            move |p| p.member_ids.push(teammate_id),
            "Couldn't add the member",
        );
    };
    let remove_member = move |teammate_id: String| {
        let input =
            json!({ "portfolioId": pid(), "teammateId": teammate_id, "requestId": request_id() });
        portfolio_change(
            portfolio,
            list,
            q::REMOVE_PORTFOLIO_MEMBER,
            "removePortfolioMember",
            input,
            move |p| p.member_ids.retain(|x| *x != teammate_id),
            "Couldn't remove the member",
        );
    };
    view! {
        <div class="pl-collab-body">
            <div class="pl-collab-summary">
                <div class="pl-collab-summary__item">
                    <span class="pl-collab-label">"Status"</span>
                    <StatusBadge status=Signal::derive(move || p().status) />
                </div>
                <div class="pl-collab-summary__item" style="min-width:12rem">
                    <span class="pl-collab-label">"Progress"</span>
                    <ProgressBar value=Signal::derive(move || p().progress) />
                </div>
                <div class="pl-collab-summary__item">
                    <span class="pl-collab-label">"Owner"</span>
                    <span class="pl-collab-person">
                        <TeammateAvatar teammate_id=Signal::derive(move || p().owner_id.unwrap_or_default()) size=AvatarSize::Xs show_profile=false />
                        {move || p().owner_id.map(|o| person_name(g, &o)).unwrap_or_else(|| "No owner".into())}
                    </span>
                </div>
                <div class="pl-collab-summary__item">
                    <span class="pl-collab-label">"Due date"</span>
                    <span class="pl-text pl-text--sm">{move || short_date(&p().due_date, "No due date")}</span>
                </div>
            </div>
            <Show when=move || !p().description.is_empty()>
                <p class="pl-collab-description">{move || p().description}</p>
            </Show>

            <h3 class="pl-collab-section__title">"Projects"</h3>
            <div class="pl-collab-grid pl-collab-grid--projects" role="table" aria-label="Projects">
                <div class="pl-collab-grid__head" role="row">
                    <span>"Project"</span>
                    <span>"Status"</span>
                    <span>"Progress"</span>
                    <span>"Tasks"</span>
                    <span>"Owner"</span>
                    <span>"Due date"</span>
                    <span></span>
                </div>
                <For each=move || p().projects key=|x| (x.project_id.clone(), x.status.clone(), x.progress.to_bits(), x.total_tasks) let:x>
                    {
                        let pid = StoredValue::new(x.project_id.clone());
                        let owner = x.owner_id.clone();
                        let owner_name = untrack(|| person_name(g, &owner));
                        view! {
                            <div class="pl-collab-grid__row" role="row" data-testid="PortfolioProject">
                                <a class="pl-collab-name" href=format!("/projects/{}/overview", x.project_id)>
                                    <span class="pl-collab-swatch" style=move || format!("background:{}", token(&g.project_color(&pid.get_value())))></span>
                                    <span class="pl-truncate">{x.name.clone()}</span>
                                </a>
                                <span><StatusBadge status=x.status.clone() /></span>
                                <span><ProgressBar value=x.progress /></span>
                                <span class="pl-text pl-text--sm">
                                    {format!("{} / {}", x.completed_tasks, x.total_tasks)}
                                    {(x.overdue_tasks > 0).then(|| view! { <span class="pl-collab-overdue">{format!(" · {} overdue", x.overdue_tasks)}</span> })}
                                </span>
                                <span class="pl-collab-person">
                                    <TeammateAvatar teammate_id=owner size=AvatarSize::Xs show_profile=false />
                                    <span class="pl-truncate">{owner_name}</span>
                                </span>
                                <span class="pl-text pl-text--sm">{short_date(&x.due_date, "—")}</span>
                                <span>
                                    <Show when=move || can_edit.get()>
                                        <IconButton label="Remove from portfolio" variant=ButtonVariant::Ghost size=ButtonSize::Xs on:click=move |_| remove_project(pid.get_value())>
                                            <Icon icon=IconName::X size=IconSize::Xs color="fg.muted" />
                                        </IconButton>
                                    </Show>
                                </span>
                            </div>
                        }
                    }
                </For>
            </div>
            <Show when=move || p().projects.is_empty()>
                <p class="pl-text pl-text--sm pl-collab-muted">"No projects yet."</p>
            </Show>
            <Show when=move || can_edit.get()>
                <select
                    class="pl-collab-select"
                    aria-label="Add a project"
                    style="margin-top:var(--spacing-2)"
                    on:change=move |ev| {
                        add_project(event_target_value(&ev));
                        reset_select(&ev);
                    }
                >
                    <option value="">"+ Add a project…"</option>
                    {move || {
                        let inside: Vec<String> = p().projects.into_iter().map(|x| x.project_id).collect();
                        g.projects
                            .all()
                            .into_iter()
                            .filter(|x| !inside.contains(&x.id))
                            .map(|x| view! { <option value=x.id.clone()>{x.name.clone()}</option> })
                            .collect_view()
                    }}
                </select>
            </Show>

            <h3 class="pl-collab-section__title">"Timeline"</h3>
            <Timeline portfolio=portfolio />

            <h3 class="pl-collab-section__title">"Members"</h3>
            <div class="pl-collab-members">
                <For each=move || p().member_ids key=|m| m.clone() let:m>
                    {
                        let mid = StoredValue::new(m.clone());
                        view! {
                            <span class="pl-collab-chip">
                                <TeammateAvatar teammate_id=m.clone() size=AvatarSize::Xs show_profile=false />
                                {untrack(|| person_name(g, &m))}
                                <Show when=move || can_edit.get()>
                                    <button type="button" class="pl-collab-chip__x" aria-label="Remove member" on:click=move |_| remove_member(mid.get_value())>
                                        <Icon icon=IconName::X size=IconSize::Xs />
                                    </button>
                                </Show>
                            </span>
                        }
                    }
                </For>
                <Show when=move || can_edit.get()>
                    <select
                        class="pl-collab-select"
                        aria-label="Add a member"
                        on:change=move |ev| {
                            add_member(event_target_value(&ev));
                            reset_select(&ev);
                        }
                    >
                        <option value="">"+ Add a member…"</option>
                        {move || {
                            let inside = p().member_ids;
                            let mut people: Vec<(String, String)> = g.teammates.all().into_iter().map(|t| (t.id, t.name)).collect();
                            if let Some(me) = g.me.get()
                                && !people.iter().any(|(id, _)| *id == me.id)
                            {
                                people.insert(0, (me.id, me.name));
                            }
                            people
                                .into_iter()
                                .filter(|(id, _)| !inside.contains(id))
                                .map(|(id, name)| view! { <option value=id>{name}</option> })
                                .collect_view()
                        }}
                    </select>
                </Show>
            </div>
        </div>
    }
}

/// Month ticks between two dates (first of each month).
fn months_between(from: NaiveDate, to: NaiveDate) -> Vec<NaiveDate> {
    let mut d = NaiveDate::from_ymd_opt(from.year(), from.month(), 1).unwrap_or(from);
    let mut out = Vec::new();
    while d <= to && out.len() < 48 {
        out.push(d);
        d = if d.month() == 12 {
            NaiveDate::from_ymd_opt(d.year() + 1, 1, 1).unwrap_or(d)
        } else {
            NaiveDate::from_ymd_opt(d.year(), d.month() + 1, 1).unwrap_or(d)
        };
    }
    out
}

/// A simple timeline of the projects' due dates (and the portfolio's), with today.
#[component]
fn Timeline(portfolio: RwSignal<Option<Portfolio>>) -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let tz = tz_offset();
    let local = move |s: &Option<String>| {
        s.as_deref()
            .and_then(|d| parse_local(d, tz))
            .map(|d| d.date_naive())
    };
    let model = Memo::new(move |_| {
        let p = portfolio.get().unwrap_or_default();
        let today = today_local(tz);
        let mut dated: Vec<(String, String, NaiveDate, String)> = Vec::new();
        let mut undated: Vec<String> = Vec::new();
        for x in &p.projects {
            match local(&x.due_date) {
                Some(d) => dated.push((x.project_id.clone(), x.name.clone(), d, x.status.clone())),
                None => undated.push(x.name.clone()),
            }
        }
        dated.sort_by_key(|x| x.2);
        let pf_due = local(&p.due_date);
        let mut lo = today;
        let mut hi = today;
        for d in dated.iter().map(|x| x.2).chain(pf_due) {
            lo = lo.min(d);
            hi = hi.max(d);
        }
        let start = NaiveDate::from_ymd_opt(lo.year(), lo.month(), 1).unwrap_or(lo);
        let end = months_between(hi, hi)
            .first()
            .map(|m| *m + chrono::Months::new(1))
            .unwrap_or(hi);
        let span = (end - start).num_days().max(1) as f64;
        let pos =
            move |d: NaiveDate| ((d - start).num_days() as f64 / span * 100.0).clamp(0.0, 100.0);
        let ticks: Vec<(f64, String)> = months_between(start, end - chrono::Duration::days(1))
            .into_iter()
            .map(|m| (pos(m), m.format("%b %Y").to_string()))
            .collect();
        let rows: Vec<(String, String, f64, String, String)> = dated
            .into_iter()
            .map(|(id, name, d, status)| (id, name, pos(d), d.format("%b %-d").to_string(), status))
            .collect();
        (
            ticks,
            rows,
            pos(today),
            pf_due.map(|d| (pos(d), d.format("%b %-d").to_string())),
            undated,
        )
    });
    view! {
        <div class="pl-collab-timeline" data-testid="PortfolioTimeline">
            <div class="pl-collab-timeline__axis">
                {move || {
                    model
                        .get()
                        .0
                        .into_iter()
                        .map(|(x, label)| view! { <span class="pl-collab-timeline__tick" style=format!("left:{x}%")>{label}</span> })
                        .collect_view()
                }}
            </div>
            <div class="pl-collab-timeline__rows">
                <span class="pl-collab-timeline__today" style=move || format!("left:{}%", model.get().2) title="Today"></span>
                {move || {
                    model
                        .get()
                        .3
                        .map(|(x, label)| {
                            view! {
                                <span class="pl-collab-timeline__due" style=format!("left:{x}%") title=format!("Portfolio due {label}")></span>
                            }
                        })
                }}
                {move || {
                    model
                        .get()
                        .1
                        .into_iter()
                        .map(|(id, name, x, label, status)| {
                            let color = token(&g.project_color(&id));
                            view! {
                                <div class="pl-collab-timeline__row">
                                    <span class="pl-collab-timeline__bar" style=format!("width:{x}%;background:{color}")></span>
                                    <span class="pl-collab-timeline__marker" data-status=status style=format!("left:{x}%")></span>
                                    <span class="pl-collab-timeline__label" style=format!("left:min({x}%, calc(100% - 12rem))")>
                                        {format!("{name} · {label}")}
                                    </span>
                                </div>
                            }
                        })
                        .collect_view()
                }}
            </div>
            {move || {
                let undated = model.get().4;
                (!undated.is_empty())
                    .then(|| view! { <p class="pl-text pl-text--xs pl-collab-muted">{format!("No due date: {}", undated.join(", "))}</p> })
            }}
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn month_ticks() {
        let a = NaiveDate::from_ymd_opt(2026, 11, 20).unwrap();
        let b = NaiveDate::from_ymd_opt(2027, 2, 3).unwrap();
        let m = months_between(a, b);
        assert_eq!(m.len(), 4);
        assert_eq!(m[0], NaiveDate::from_ymd_opt(2026, 11, 1).unwrap());
        assert_eq!(m[3], NaiveDate::from_ymd_opt(2027, 2, 1).unwrap());
    }
}
