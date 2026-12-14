//! The saved views switcher of the project and My Tasks headers: open a view
//! (`…/<view type>?view=<id>`), save what the list/board shows as a new view
//! or into the open one, share, make it the default, rename, delete.

use leptos::{prelude::*, task::spawn_local};
use leptos_router::hooks::use_query_map;
use serde_json::{Value, json};

use super::{
    graphql as q,
    state::{SavedViewRes, scope_key, use_fields},
};
use crate::{
    api::{gql, handle_error},
    components::ui::{
        Button, ButtonSize, ButtonVariant, Dialog, DialogBody, DialogCloseButton, DialogFooter,
        DialogHeader, DialogTitle, Icon, IconName, IconSize, Menu, MenuGroupLabel, MenuItem,
        MenuSeparator, MenuTrigger, Palette, Placement, use_toasts,
    },
    realtime::request_id,
    state::global::GlobalState,
};

/// The views menu. `project_id`: a project's views; empty: My Tasks.
#[component]
pub fn SavedViewsSwitcher(#[prop(into)] project_id: Signal<String>) -> impl IntoView {
    let fx = use_fields();
    let g = expect_context::<GlobalState>();
    let navigate = crate::nav::stored_navigate();
    let go = move |path: String| navigate.with_value(|n| n(&path, Default::default()));
    let query = use_query_map();
    let toasts = use_toasts();
    let me = move || g.me_id().unwrap_or_default();
    let pid = move || Some(project_id.get()).filter(|p| !p.is_empty());
    let ws = move || g.workspace_id().unwrap_or_default();
    let views = move || fx.scope_views(pid().as_deref(), &ws());
    // The list/board publish the open view; other tabs read the URL.
    let active_id = move || {
        let key = scope_key(pid().as_deref(), &ws());
        fx.current
            .with(|c| {
                c.as_ref()
                    .filter(|c| c.scope == key)
                    .map(|c| c.active_view.clone())
            })
            .unwrap_or_else(|| query.with(|q| q.get("view")).filter(|v| !v.is_empty()))
    };
    let active = move || active_id().and_then(|id| views().into_iter().find(|v| v.id == id));
    let base = move || match pid() {
        Some(p) => format!("/projects/{p}"),
        None => "/my_tasks".into(),
    };
    let can_save = move || {
        let key = scope_key(pid().as_deref(), &ws());
        fx.current
            .with(|c| c.as_ref().is_some_and(|c| c.scope == key))
    };
    // The open view differs from what is shown.
    let dirty = move || {
        let Some(v) = active() else { return false };
        fx.current.with(|c| {
            c.as_ref().is_some_and(|c| {
                let saved = v.config();
                c.config.filters != saved.filters
                    || c.config.field_sort != saved.field_sort
                    || c.config.group_by != saved.group_by
                    || (!saved.sort.is_empty() && c.config.sort != saved.sort)
                    || (!saved.completed.is_empty() && c.config.completed != saved.completed)
                    || (!saved.columns.is_empty() && c.config.columns != saved.columns)
            })
        })
    };
    let open_view =
        { move |v: SavedViewRes| go(format!("{}/{}?view={}", base(), v.view_kind, v.id)) };
    let save_open = RwSignal::new(false);
    let rename = RwSignal::new(None::<SavedViewRes>);
    let mutate = move |doc: &'static str,
                       input: Value,
                       title: &'static str,
                       after: Box<dyn FnOnce(SavedViewRes)>| {
        let project = pid();
        let w = ws();
        spawn_local(async move {
            match gql::<Value>(doc, json!({ "input": input })).await {
                Ok(d) => {
                    let v = d
                        .as_object()
                        .and_then(|o| o.values().next().cloned())
                        .unwrap_or_default();
                    fx.reload_views(project, w);
                    if let Ok(v) = serde_json::from_value::<SavedViewRes>(v) {
                        after(v);
                    }
                }
                Err(e) => {
                    toasts.error(title, handle_error(e).to_string());
                }
            }
        });
    };
    let label = move || {
        active()
            .map(|v| v.name)
            .unwrap_or_else(|| "All tasks".into())
    };
    let nav_all = {
        move || {
            let kind = fx
                .current
                .with_untracked(|c| c.as_ref().map(|c| c.kind.clone()))
                .unwrap_or_else(|| "list".into());
            go(format!("{}/{kind}?view=", base()));
        }
    };
    view! {
        <div class="pl-views-switcher">
            <Menu placement=Placement::BottomStart content_class="pl-views-menu">
                <MenuTrigger slot>
                    <Button variant=ButtonVariant::Outline size=ButtonSize::Xs attr:aria-label="Saved views">
                        <Icon icon=IconName::Layout size=IconSize::Sm />
                        <span class="pl-truncate pl-views-switcher__name">{label}</span>
                        {move || dirty().then(|| view! { <span class="pl-views-switcher__dirty" title="Unsaved changes"></span> })}
                        <Icon icon=IconName::ChevronDown size=IconSize::Sm color="fg.muted" />
                    </Button>
                </MenuTrigger>
                <MenuItem class="pl-menu-item--radio" on_select=Callback::new(move |_| nav_all())>
                    <span class="pl-menu-item__text">"All tasks"</span>
                    <span class="pl-menu-item__indicator" style=move || if active_id().is_none() { "" } else { "visibility:hidden" }>
                        <Icon icon=IconName::Check size=IconSize::Sm inherit=true />
                    </span>
                </MenuItem>
                {move || {
                    let list = views();
                    (!list.is_empty()).then(|| view! {
                        <MenuSeparator />
                        <MenuGroupLabel>"Saved views"</MenuGroupLabel>
                        {list.into_iter().map(|v| {
                                                        let id = v.id.clone();
                            let v2 = v.clone();
                            view! {
                                <MenuItem class="pl-menu-item--radio" on_select=Callback::new(move |_| open_view(v2.clone()))>
                                    <span class="pl-menu-item__text">
                                        {v.name.clone()}
                                        <span class="pl-views-menu__meta">
                                            {match v.view_kind.as_str() { "board" => "Board", "calendar" => "Calendar", "timeline" => "Timeline", _ => "List" }}
                                            {if v.shared { " · Shared" } else { " · Personal" }}
                                        </span>
                                    </span>
                                    {v.is_default.then(|| view! { <Icon icon=IconName::StarFilled size=IconSize::Xs color="yellow.500" /> })}
                                    <span class="pl-menu-item__indicator" style=move || if active_id().as_deref() == Some(id.as_str()) { "" } else { "visibility:hidden" }>
                                        <Icon icon=IconName::Check size=IconSize::Sm inherit=true />
                                    </span>
                                </MenuItem>
                            }
                        }).collect_view()}
                    })
                }}
                <MenuSeparator />
                <MenuItem disabled=Signal::derive(move || !can_save()) on_select=Callback::new(move |_| save_open.set(true))>
                    <Icon icon=IconName::Plus color="fg.muted" />
                    "Save as new view…"
                </MenuItem>
                {move || active().map(|v| {
                    let mine = v.teammate_id == me();
                    let (v1, v2, v3, v4, v5) = (v.clone(), v.clone(), v.clone(), v.clone(), v.clone());
                                        view! {
                        <MenuItem disabled=Signal::derive(move || !dirty()) on_select=Callback::new(move |_| {
                            let Some(cur) = fx.current.get_untracked() else { return };
                            let config = serde_json::to_value(&cur.config).unwrap_or_default();
                            mutate(q::UPDATE_VIEW, json!({ "id": v1.id, "config": config, "viewKind": cur.kind, "requestId": request_id() }),
                                "Couldn't save the view", Box::new(move |_| { toasts.success("", "View saved."); }));
                        })>
                            <Icon icon=IconName::Save color="fg.muted" />
                            {format!("Save changes to “{}”", v.name)}
                        </MenuItem>
                        <MenuItem on_select=Callback::new(move |_| rename.set(Some(v2.clone())))>
                            <Icon icon=IconName::Pencil color="fg.muted" />
                            "Rename view…"
                        </MenuItem>
                        {(mine && v.project_id.is_some()).then(|| view! {
                            <MenuItem on_select=Callback::new(move |_| {
                                mutate(q::UPDATE_VIEW, json!({ "id": v3.id, "shared": !v3.shared, "requestId": request_id() }),
                                    "Couldn't share the view", Box::new(|_| {}));
                            })>
                                <Icon icon=IconName::UserPlus color="fg.muted" />
                                {if v.shared { "Make personal" } else { "Share with project" }}
                            </MenuItem>
                        })}
                        <MenuItem on_select=Callback::new(move |_| {
                            mutate(q::SET_VIEW_DEFAULT, json!({ "id": v4.id, "isDefault": !v4.is_default, "requestId": request_id() }),
                                "Couldn't set the default view", Box::new(move |v| {
                                    if v.is_default
                                        && let Some(p) = v.project_id.clone()
                                    {
                                        // The project opens on this view's type now ("Save layout as default").
                                        g.projects.update(&p, |x| x.default_view = Some(v.view_kind.clone()));
                                    }
                                }));
                        })>
                            <Icon icon=IconName::StarOutline color="fg.muted" />
                            {if v.is_default {
                                "Remove as default".to_owned()
                            } else if v.project_id.is_some() {
                                "Set as project default".to_owned()
                            } else {
                                "Set as My Tasks default".to_owned()
                            }}
                        </MenuItem>
                        <MenuSeparator />
                        <MenuItem class="pl-menu-item--alert" on_select=Callback::new(move |_| {
                                                        mutate(q::DELETE_VIEW, json!({ "id": v5.id, "requestId": request_id() }),
                                "Couldn't delete the view", Box::new(move |_| nav_all()));
                        })>
                            <Icon icon=IconName::Trash color="alert" />
                            "Delete view"
                        </MenuItem>
                    }
                })}
            </Menu>
            <SaveViewDialog open=save_open project_id=project_id />
            <RenameViewDialog view=rename project_id=project_id />
        </div>
    }
}

#[component]
fn SaveViewDialog(open: RwSignal<bool>, #[prop(into)] project_id: Signal<String>) -> impl IntoView {
    let fx = use_fields();
    let g = expect_context::<GlobalState>();
    let navigate = crate::nav::stored_navigate();
    let toasts = use_toasts();
    let name = RwSignal::new(String::new());
    let shared = RwSignal::new(false);
    Effect::new(move |_| {
        if open.get() {
            name.set(String::new());
            shared.set(false);
        }
    });
    let save = move |_| {
        let Some(cur) = fx.current.get_untracked() else {
            return;
        };
        let pid = Some(project_id.get_untracked()).filter(|p| !p.is_empty());
        let ws = g.workspace_id().unwrap_or_default();
        let input = json!({ "input": {
            "workspaceId": ws, "projectId": pid, "name": name.get_untracked(),
            "viewKind": cur.kind, "shared": pid.is_some() && shared.get_untracked(),
            "config": serde_json::to_value(&cur.config).unwrap_or_default(), "requestId": request_id(),
        } });
        open.set(false);
        spawn_local(async move {
            #[derive(serde::Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct D {
                create_saved_view: SavedViewRes,
            }
            match gql::<D>(q::CREATE_VIEW, input).await {
                Ok(d) => {
                    let v = d.create_saved_view;
                    fx.reload_views(pid.clone(), ws);
                    let base = match &pid {
                        Some(p) => format!("/projects/{p}"),
                        None => "/my_tasks".into(),
                    };
                    let path = format!("{base}/{}?view={}", v.view_kind, v.id);
                    navigate.try_with_value(|n| n(&path, Default::default()));
                }
                Err(e) => {
                    toasts.error("Couldn't save the view", handle_error(e).to_string());
                }
            }
        });
    };
    view! {
        <Dialog open=open size="sm">
            <DialogHeader><DialogTitle>"Save view"</DialogTitle></DialogHeader>
            <DialogCloseButton />
            <DialogBody>
                <div class="pl-field-form">
                    <label class="pl-field-form__label" for="view-name">"Name"</label>
                    <input id="view-name" class="pl-input pl-input--sm" placeholder="e.g. My open bugs"
                        prop:value=move || name.get() on:input=move |e| name.set(event_target_value(&e)) />
                    <p class="pl-field-form__hint">"Saves the view type, filters, sort, grouping and columns."</p>
                    <Show when=move || !project_id.get().is_empty()>
                        <label class="pl-field-form__check">
                            <input type="checkbox" prop:checked=move || shared.get() on:change=move |e| shared.set(event_target_checked(&e)) />
                            "Share with everyone in the project"
                        </label>
                    </Show>
                </div>
            </DialogBody>
            <DialogFooter>
                <Button variant=ButtonVariant::Outline style="margin-left:auto" on:click=move |_| open.set(false)>"Cancel"</Button>
                <Button palette=Palette::Teal style="margin-left:var(--spacing-2)" disabled=Signal::derive(move || name.with(|n| n.trim().is_empty())) on:click=save>"Save view"</Button>
            </DialogFooter>
        </Dialog>
    }
}

#[component]
fn RenameViewDialog(
    view: RwSignal<Option<SavedViewRes>>,
    #[prop(into)] project_id: Signal<String>,
) -> impl IntoView {
    let fx = use_fields();
    let g = expect_context::<GlobalState>();
    let toasts = use_toasts();
    let open = RwSignal::new(false);
    let name = RwSignal::new(String::new());
    Effect::new(move |_| {
        if let Some(v) = view.get() {
            name.set(v.name.clone());
            open.set(true);
        }
    });
    Effect::new(move |_| {
        if !open.get() {
            view.try_set(None);
        }
    });
    let save = move |_| {
        let Some(v) = view.get_untracked() else {
            return;
        };
        open.set(false);
        let input = json!({ "input": { "id": v.id, "name": name.get_untracked(), "requestId": request_id() } });
        let pid = Some(project_id.get_untracked()).filter(|p| !p.is_empty());
        let ws = g.workspace_id().unwrap_or_default();
        spawn_local(async move {
            match gql::<Value>(q::UPDATE_VIEW, input).await {
                Ok(_) => fx.reload_views(pid, ws),
                Err(e) => {
                    toasts.error("Couldn't rename the view", handle_error(e).to_string());
                }
            }
        });
    };
    view! {
        <Dialog open=open size="sm">
            <DialogHeader><DialogTitle>"Rename view"</DialogTitle></DialogHeader>
            <DialogCloseButton />
            <DialogBody>
                <input class="pl-input pl-input--sm" aria-label="View name" prop:value=move || name.get() on:input=move |e| name.set(event_target_value(&e)) />
            </DialogBody>
            <DialogFooter>
                <Button variant=ButtonVariant::Outline style="margin-left:auto" on:click=move |_| open.set(false)>"Cancel"</Button>
                <Button palette=Palette::Teal style="margin-left:var(--spacing-2)" on:click=save>"Save"</Button>
            </DialogFooter>
        </Dialog>
    }
}
