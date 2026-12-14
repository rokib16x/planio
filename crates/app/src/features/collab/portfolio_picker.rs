//! "Add to Portfolio" (the project menu): the workspace's portfolios with the
//! ones that already contain the project marked, add / remove per portfolio
//! (`addPortfolioProject` / `removePortfolioProject`) and "New portfolio…"
//! (`createPortfolio` with the project in it). Who may change a portfolio
//! follows `collab::roles`: admins, its owner or its creator (members and
//! up); guests can't create portfolios. The server enforces the same rules.

use leptos::{prelude::*, task::spawn_local};
use serde_json::json;

use super::{
    CollabState,
    common::{fetch, mutate},
    graphql as q,
    model::Portfolio,
};
use crate::{
    components::ui::{
        Button, ButtonSize, ButtonVariant, Dialog, DialogBody, DialogCloseButton, DialogFooter,
        DialogHeader, Icon, IconName, IconSize, Input, Palette, Spinner, token, use_toasts,
    },
    realtime::request_id,
    state::global::GlobalState,
};

/// Whether the viewer (`me`, workspace `role`) may change `p`.
pub fn can_edit_portfolio(p: &Portfolio, me: &str, role: &str) -> bool {
    role == "OWNER"
        || role == "ADMIN"
        || (role == "MEMBER" && (p.owner_id.as_deref() == Some(me) || p.created_by == me))
}

/// The dialog; `project` holds the project id while it is open.
#[component]
pub fn AddToPortfolioDialog(project: RwSignal<Option<String>>) -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let cs = expect_context::<CollabState>();
    let toasts = use_toasts();
    let open = RwSignal::new(false);
    let list = RwSignal::new(Vec::<Portfolio>::new());
    let loading = RwSignal::new(false);
    let busy = RwSignal::new(None::<String>);
    let creating = RwSignal::new(false);
    let new_name = RwSignal::new(String::new());
    let saving = RwSignal::new(false);
    let name_ref = NodeRef::<leptos::html::Input>::new();
    Effect::new(move |_| {
        if creating.get()
            && let Some(el) = name_ref.get()
        {
            let _ = el.focus();
        }
    });
    Effect::new(move |_| {
        let p = project.get();
        if open.get_untracked() != p.is_some() {
            open.set(p.is_some());
        }
        if p.is_some() {
            creating.set(false);
            new_name.set(String::new());
            let Some(ws) = untrack(|| g.workspace_id()) else {
                return;
            };
            loading.set(true);
            spawn_local(async move {
                match fetch::<Vec<Portfolio>>(
                    q::PORTFOLIOS,
                    "portfolios",
                    json!({ "workspaceId": ws }),
                )
                .await
                {
                    Ok(l) => list.set(l),
                    Err(e) => {
                        toasts.error("Couldn't load the portfolios", e);
                    }
                }
                loading.set(false);
            });
        }
    });
    Effect::new(move |_| {
        if !open.get() && project.with_untracked(Option::is_some) {
            project.set(None);
        }
    });
    let pid = move || project.get_untracked().unwrap_or_default();
    let project_name = move || {
        project
            .get()
            .and_then(|id| g.projects.with(&id, |p| p.map(|p| p.name.clone())))
            .unwrap_or_default()
    };
    let me = move || g.me_id().unwrap_or_default();
    let toggle = move |portfolio_id: String, add: bool| {
        if busy.get_untracked().is_some() {
            return;
        }
        busy.set(Some(portfolio_id.clone()));
        let input = json!({ "input": {
            "portfolioId": portfolio_id, "projectId": pid(), "requestId": request_id()
        } });
        spawn_local(async move {
            let r = if add {
                mutate::<Portfolio>(
                    q::ADD_PORTFOLIO_PROJECT,
                    "addPortfolioProject",
                    input,
                    "Couldn't add the project",
                )
                .await
            } else {
                mutate::<Portfolio>(
                    q::REMOVE_PORTFOLIO_PROJECT,
                    "removePortfolioProject",
                    input,
                    "Couldn't remove the project",
                )
                .await
            };
            if let Some(p) = r {
                let name = p.name.clone();
                list.update(|l| {
                    if let Some(x) = l.iter_mut().find(|x| x.id == p.id) {
                        *x = p;
                    }
                });
                toasts.success(
                    "",
                    if add {
                        format!("Added to {name}.")
                    } else {
                        format!("Removed from {name}.")
                    },
                );
            }
            busy.set(None);
        });
    };
    let create = move || {
        let name = new_name.get_untracked().trim().to_owned();
        let Some(ws) = g.workspace_id() else { return };
        if name.is_empty() || saving.get_untracked() {
            return;
        }
        saving.set(true);
        let input = json!({ "input": {
            "workspaceId": ws, "name": name, "projectIds": [pid()], "requestId": request_id()
        } });
        spawn_local(async move {
            if let Some(p) = mutate::<Portfolio>(
                q::CREATE_PORTFOLIO,
                "createPortfolio",
                input,
                "Couldn't create the portfolio",
            )
            .await
            {
                toasts.success("", format!("Added to the new portfolio {}.", p.name));
                list.update(|l| {
                    l.push(p);
                    l.sort_by_key(|p| p.name.to_lowercase());
                });
                creating.set(false);
                new_name.set(String::new());
            }
            saving.set(false);
        });
    };
    let can_create = Signal::derive(move || {
        let r = cs.role.get();
        !r.is_empty() && r != "GUEST"
    });
    view! {
        <Dialog open=open size="md">
            <DialogHeader>"Add to portfolio"</DialogHeader>
            <DialogCloseButton />
            <DialogBody>
                <div class="pl-portfolio-picker" data-testid="AddToPortfolio">
                    <p class="pl-text pl-text--sm pl-collab-muted">
                        "Portfolios show the status and progress of "
                        <strong>{project_name}</strong>
                        " next to their other projects. A project can be in several portfolios."
                    </p>
                    {move || {
                        if loading.get() {
                            return view! { <div class="pl-portfolio-picker__empty"><Spinner /></div> }.into_any();
                        }
                        let items = list.get();
                        if items.is_empty() {
                            return view! { <p class="pl-portfolio-picker__empty pl-text pl-text--sm pl-collab-muted">"No portfolios yet."</p> }.into_any();
                        }
                        let project_id = pid();
                        let (me, role) = (me(), cs.role.get());
                        view! {
                            <ul class="pl-portfolio-picker__list" aria-label="Portfolios">
                                {items
                                    .into_iter()
                                    .map(|p| {
                                        let inside = p.projects.iter().any(|x| x.project_id == project_id);
                                        let editable = can_edit_portfolio(&p, &me, &role);
                                        let id = p.id.clone();
                                        let id2 = p.id.clone();
                                        let count = p.projects.len();
                                        let row_busy = Signal::derive(move || busy.get().as_deref() == Some(id2.as_str()));
                                        view! {
                                            <li class="pl-portfolio-picker__item" data-in=inside.then_some("") data-testid="PortfolioPickerItem">
                                                <span class="pl-portfolio-picker__dot" style=format!("background:{}", token(&p.color))></span>
                                                <span class="pl-flex-col pl-flex-1" style="min-width:0">
                                                    <span class="pl-text pl-text--sm pl-text--medium pl-truncate">{p.name.clone()}</span>
                                                    <span class="pl-text pl-text--xs pl-collab-muted">
                                                        {format!("{count} project{}", if count == 1 { "" } else { "s" })}
                                                        {inside.then_some(" · includes this project")}
                                                        {(!editable).then_some(" · only its owner, creator or an admin can change it")}
                                                    </span>
                                                </span>
                                                {if inside {
                                                    view! {
                                                        <span class="pl-portfolio-picker__check" aria-hidden="true">
                                                            <Icon icon=IconName::Check size=IconSize::Sm />
                                                        </span>
                                                        <Button
                                                            size=ButtonSize::Xs
                                                            variant=ButtonVariant::Outline
                                                            disabled=!editable
                                                            loading=row_busy
                                                            attr:aria-label=format!("Remove from {}", p.name)
                                                            on:click=move |_| toggle(id.clone(), false)
                                                        >
                                                            "Remove"
                                                        </Button>
                                                    }
                                                        .into_any()
                                                } else {
                                                    view! {
                                                        <Button
                                                            size=ButtonSize::Xs
                                                            palette=Palette::Teal
                                                            disabled=!editable
                                                            loading=row_busy
                                                            attr:aria-label=format!("Add to {}", p.name)
                                                            on:click=move |_| toggle(id.clone(), true)
                                                        >
                                                            "Add"
                                                        </Button>
                                                    }
                                                        .into_any()
                                                }}
                                            </li>
                                        }
                                    })
                                    .collect_view()}
                            </ul>
                        }
                            .into_any()
                    }}
                    <Show
                        when=move || creating.get()
                        fallback=move || view! {
                            <Show
                                when=move || can_create.get()
                                fallback=|| view! { <p class="pl-text pl-text--xs pl-collab-muted">"Guests can't create portfolios."</p> }
                            >
                                <Button variant=ButtonVariant::Ghost size=ButtonSize::Sm on:click=move |_| creating.set(true)>
                                    <Icon icon=IconName::Plus size=IconSize::Sm />
                                    "New portfolio…"
                                </Button>
                            </Show>
                        }
                    >
                        <form class="pl-portfolio-picker__new" on:submit=move |ev| { ev.prevent_default(); create(); }>
                            <Input value=new_name placeholder="Portfolio name" attr:aria-label="New portfolio name" node_ref=name_ref />
                            <Button size=ButtonSize::Sm palette=Palette::Teal loading=saving disabled=Signal::derive(move || new_name.with(|n| n.trim().is_empty())) r#type="submit">
                                "Create and add"
                            </Button>
                            <Button size=ButtonSize::Sm variant=ButtonVariant::Ghost on:click=move |_| creating.set(false)>"Cancel"</Button>
                        </form>
                    </Show>
                </div>
            </DialogBody>
            <DialogFooter>
                <Button size=ButtonSize::Sm variant=ButtonVariant::Outline on:click=move |_| open.set(false)>"Done"</Button>
            </DialogFooter>
        </Dialog>
    }
}
