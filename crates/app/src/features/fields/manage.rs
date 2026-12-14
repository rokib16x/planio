//! Managing fields: the "Custom fields" part of the Customize drawer and the
//! create/edit dialog (type, number format, options with colors, order and
//! archive).

use leptos::prelude::*;
use planio_core::models::fields::{FieldType, OPTION_COLORS};
use serde_json::json;

use super::{
    graphql as q,
    state::{FieldDef, use_fields},
};
use crate::{
    components::ui::{
        Button, ButtonSize, ButtonVariant, Dialog, DialogBody, DialogCloseButton, DialogFooter,
        DialogHeader, DialogTitle, Icon, IconButton, IconName, IconSize, Menu, MenuGroupLabel,
        MenuItem, MenuSeparator, MenuTrigger, Palette, Placement, Switch, Tooltip, TooltipSize,
    },
    realtime::request_id,
    state::global::GlobalState,
};

/// What the field dialog edits.
#[derive(Debug, Clone, PartialEq)]
pub enum FieldDialogTarget {
    /// A new field for a scope (`p:<project>` or `my:<workspace>`).
    New {
        scope: String,
    },
    Edit {
        field_id: String,
        scope: String,
    },
}

#[derive(Clone, Copy)]
pub struct FieldDialogs(pub RwSignal<Option<FieldDialogTarget>>);

pub fn use_field_dialogs() -> FieldDialogs {
    use_context::<FieldDialogs>().unwrap_or_else(|| {
        let d = FieldDialogs(RwSignal::new(None));
        provide_context(d);
        d
    })
}

/// The custom field rows of the Customize drawer: add (new or from the
/// library), edit, remove, and on boards "show on cards".
#[component]
pub fn CustomizeFields(
    #[prop(into)] scope: Signal<String>,
    #[prop(optional)] board: bool,
) -> impl IntoView {
    let fx = use_fields();
    let dialogs = use_field_dialogs();
    let rows = move || {
        let key = scope.get();
        fx.scope_fields(&key)
            .into_iter()
            .filter_map(|s| fx.def(&s.field_id).filter(|d| !d.archived).map(|d| (s, d)))
            .collect::<Vec<_>>()
    };
    let project = move || scope.get().strip_prefix("p:").map(str::to_owned);
    // Library fields not in the project yet.
    let addable = move || {
        let have: Vec<String> = fx
            .scope_fields(&scope.get())
            .into_iter()
            .map(|s| s.field_id)
            .collect();
        fx.library
            .get()
            .into_iter()
            .filter(|id| !have.contains(id))
            .filter_map(|id| fx.def(&id))
            .filter(|d| !d.archived)
            .collect::<Vec<_>>()
    };
    view! {
        <div class="pl-customize-fields">
            <div class="pl-customize-fields__head">
                <h4 class="pl-heading pl-heading--xs">{if board { "Fields on cards" } else { "Custom fields" }}</h4>
                {move || project().map(|pid| {
                    let pid = StoredValue::new(pid);
                    view! {
                        <Menu placement=Placement::BottomEnd>
                            <MenuTrigger slot>
                                <Button variant=ButtonVariant::Ghost size=ButtonSize::Xs attr:aria-label="Add field">
                                    <Icon icon=IconName::Plus />
                                    "Add field"
                                </Button>
                            </MenuTrigger>
                            <MenuItem on_select=Callback::new(move |_| dialogs.0.set(Some(FieldDialogTarget::New { scope: scope.get_untracked() })))>
                                <Icon icon=IconName::Plus color="fg.muted" />
                                "New field…"
                            </MenuItem>
                            {move || {
                                let list = addable();
                                (!list.is_empty()).then(|| view! {
                                    <MenuSeparator />
                                    <MenuGroupLabel>"From the library"</MenuGroupLabel>
                                    {list.into_iter().map(|d| {
                                        let id = d.id.clone();
                                        view! {
                                            <MenuItem on_select=Callback::new(move |_| fx.add_to_project(&pid.get_value(), &id))>
                                                <span class="pl-menu-item__text">{d.name.clone()}</span>
                                                <span class="pl-field-type-label">{d.ty().label()}</span>
                                            </MenuItem>
                                        }
                                    }).collect_view()}
                                })
                            }}
                        </Menu>
                    }
                })}
                {move || project().is_none().then(|| view! {
                    <Button
                        variant=ButtonVariant::Ghost
                        size=ButtonSize::Xs
                        attr:aria-label="New library field"
                        on:click=move |_| dialogs.0.set(Some(FieldDialogTarget::New { scope: scope.get_untracked() }))
                    >
                        <Icon icon=IconName::Plus />
                        "New field"
                    </Button>
                })}
            </div>
            {move || {
                let list = rows();
                if list.is_empty() {
                    return view! { <p class="pl-customize-fields__empty">"No custom fields yet."</p> }.into_any();
                }
                list.into_iter()
                    .map(|(s, d)| {
                        let fid = StoredValue::new(d.id.clone());
                        let name = d.name.clone();
                        view! {
                            <div class="pl-customize-field">
                                <span class="pl-customize-field__name pl-truncate">{d.name.clone()}</span>
                                <span class="pl-field-type-label">{d.ty().label()}</span>
                                {board.then(|| view! {
                                    <Switch
                                        palette=Palette::Teal
                                        label=format!("Show {name} on cards")
                                        checked=s.board_visible
                                        on_change=Callback::new(move |on: bool| fx.update_column(&scope.get_untracked(), &fid.get_value(), super::state::ColumnPatch { board_visible: Some(on), ..Default::default() }))
                                    />
                                })}
                                <Tooltip content="Edit field" size=TooltipSize::Sm open_delay=400>
                                    <IconButton
                                        label="Edit field"
                                        variant=ButtonVariant::Ghost
                                        size=ButtonSize::Xs
                                        on:click=move |_| dialogs.0.set(Some(FieldDialogTarget::Edit { field_id: fid.get_value(), scope: scope.get_untracked() }))
                                    >
                                        <Icon icon=IconName::Pencil color="fg.muted" size=IconSize::Sm />
                                    </IconButton>
                                </Tooltip>
                                {move || project().map(|pid| view! {
                                    <Tooltip content="Remove from project" size=TooltipSize::Sm open_delay=400>
                                        <IconButton
                                            label="Remove field from project"
                                            variant=ButtonVariant::Ghost
                                            size=ButtonSize::Xs
                                            on:click=move |_| fx.remove_from_project(&pid, &fid.get_value())
                                        >
                                            <Icon icon=IconName::X color="fg.muted" size=IconSize::Sm />
                                        </IconButton>
                                    </Tooltip>
                                })}
                            </div>
                        }
                    })
                    .collect_view()
                    .into_any()
            }}
        </div>
    }
}

#[derive(Clone, Debug, PartialEq)]
struct DraftOption {
    id: Option<String>,
    name: String,
    color: String,
    archived: bool,
}

/// Create or edit a field.
#[component]
pub fn FieldDialog() -> impl IntoView {
    let fx = use_fields();
    let g = expect_context::<GlobalState>();
    let dialogs = use_field_dialogs();
    let open = RwSignal::new(false);
    let name = RwSignal::new(String::new());
    let description = RwSignal::new(String::new());
    let kind = RwSignal::new(FieldType::Text);
    let format = RwSignal::new("PLAIN".to_owned());
    let unit = RwSignal::new(String::new());
    let decimals = RwSignal::new(0i32);
    let options = RwSignal::new(Vec::<DraftOption>::new());
    let new_option = RwSignal::new(String::new());
    // Project fields belong to the project unless shared through the library.
    let in_library = RwSignal::new(false);
    let editing = move || match dialogs.0.get() {
        Some(FieldDialogTarget::Edit { field_id, .. }) => fx.def(&field_id),
        _ => None,
    };
    Effect::new(move |_| {
        let t = dialogs.0.get();
        open.set(t.is_some());
        match t {
            Some(FieldDialogTarget::Edit { field_id, .. }) => {
                if let Some(d) = untrack(|| fx.def(&field_id)) {
                    name.set(d.name.clone());
                    description.set(d.description.clone());
                    kind.set(d.ty());
                    format.set(if d.number_format.is_empty() {
                        "PLAIN".into()
                    } else {
                        d.number_format.clone()
                    });
                    unit.set(d.unit.clone());
                    decimals.set(d.decimals);
                    options.set(
                        d.options
                            .iter()
                            .map(|o| DraftOption {
                                id: Some(o.id.clone()),
                                name: o.name.clone(),
                                color: o.color.clone(),
                                archived: o.archived,
                            })
                            .collect(),
                    );
                }
            }
            Some(FieldDialogTarget::New { scope }) => {
                name.set(String::new());
                description.set(String::new());
                kind.set(FieldType::Text);
                format.set("PLAIN".into());
                unit.set(String::new());
                decimals.set(0);
                options.set(Vec::new());
                in_library.set(scope.starts_with("my:"));
            }
            None => {}
        }
    });
    Effect::new(move |_| {
        if !open.get() && dialogs.0.with_untracked(Option::is_some) {
            dialogs.0.set(None);
        }
    });
    let is_new = move || matches!(dialogs.0.get(), Some(FieldDialogTarget::New { .. }));
    let scope = move || match dialogs.0.get() {
        Some(FieldDialogTarget::New { scope } | FieldDialogTarget::Edit { scope, .. }) => scope,
        None => String::new(),
    };
    let add_option = move || {
        let n = new_option.get_untracked().trim().to_owned();
        if n.is_empty() {
            return;
        }
        options.update(|o| {
            let color = OPTION_COLORS[o.len() % OPTION_COLORS.len()].to_owned();
            o.push(DraftOption {
                id: None,
                name: n,
                color,
                archived: false,
            })
        });
        new_option.set(String::new());
    };
    let save = move |_| {
        let ws = g.workspace_id().unwrap_or_default();
        let sc = scope();
        let project = sc.strip_prefix("p:").map(str::to_owned);
        let ty = kind.get_untracked();
        let numeric = ty.is_numeric();
        match untrack(editing) {
            None => {
                let opts: Vec<_> = options
                    .get_untracked()
                    .into_iter()
                    .map(|o| json!({ "name": o.name, "color": o.color }))
                    .collect();
                let (own_project, add_to) = match (&project, in_library.get_untracked()) {
                    (Some(p), false) => (Some(p.clone()), None),
                    (Some(p), true) => (None, Some(p.clone())),
                    (None, _) => (None, None),
                };
                let input = json!({
                    "workspaceId": ws, "projectId": own_project, "addToProjectId": add_to,
                    "name": name.get_untracked(), "description": description.get_untracked(),
                    "type": ty.as_str(),
                    "numberFormat": numeric.then(|| format.get_untracked()),
                    "unit": numeric.then(|| unit.get_untracked()),
                    "decimals": numeric.then(|| decimals.get_untracked()),
                    "options": opts, "requestId": request_id(),
                });
                let sc2 = sc.clone();
                fx.field_mutation(
                    q::CREATE_FIELD,
                    "createCustomField",
                    input,
                    "Couldn't create the field",
                    move |f| {
                        fx.refresh_scope(&sc2);
                        if f.project_id.is_none() {
                            fx.library.update(|l| l.push(f.id.clone()));
                            // In My Tasks a new library field shows as a column right away.
                            if sc2.starts_with("my:") {
                                fx.update_column(
                                    &sc2,
                                    &f.id,
                                    super::state::ColumnPatch {
                                        visible: Some(true),
                                        ..Default::default()
                                    },
                                );
                            }
                        }
                    },
                );
            }
            Some(def) => save_edits(
                fx,
                &def,
                &sc,
                SaveEdits {
                    name: name.get_untracked(),
                    description: description.get_untracked(),
                    format: format.get_untracked(),
                    unit: unit.get_untracked(),
                    decimals: decimals.get_untracked(),
                    options: options.get_untracked(),
                },
            ),
        }
        open.set(false);
    };
    let archive = move |_| {
        if let Some(def) = untrack(editing) {
            let sc = scope();
            fx.field_mutation(
                q::UPDATE_FIELD,
                "updateCustomField",
                json!({ "id": def.id, "archived": !def.archived, "requestId": request_id() }),
                "Couldn't archive the field",
                move |_| fx.refresh_scope(&sc),
            );
        }
        open.set(false);
    };
    view! {
        <Dialog open=open size="md" class="pl-field-dialog">
            <DialogHeader>
                <DialogTitle>{move || if is_new() { "New custom field" } else { "Edit custom field" }}</DialogTitle>
            </DialogHeader>
            <DialogCloseButton />
            <DialogBody>
                <div class="pl-field-form">
                    <label class="pl-field-form__label" for="field-name">"Name"</label>
                    <input
                        id="field-name"
                        class="pl-input pl-input--sm"
                        placeholder="e.g. Estimate"
                        prop:value=move || name.get()
                        on:input=move |e| name.set(event_target_value(&e))
                    />
                    <label class="pl-field-form__label" for="field-type">"Type"</label>
                    <select
                        id="field-type"
                        class="pl-input pl-input--sm pl-select"
                        prop:value=move || kind.get().as_str().to_owned()
                        disabled=move || !is_new()
                        on:change=move |e| {
                            let t = FieldType::parse(&event_target_value(&e)).unwrap_or_default();
                            kind.set(t);
                            if t == FieldType::Currency {
                                decimals.set(2);
                                if unit.get_untracked().is_empty() {
                                    unit.set("USD".into());
                                }
                            }
                        }
                    >
                        {FieldType::ALL.into_iter().map(|t| view! { <option value=t.as_str()>{t.label()}</option> }).collect_view()}
                    </select>
                    <label class="pl-field-form__label" for="field-description">"Description"</label>
                    <input
                        id="field-description"
                        class="pl-input pl-input--sm"
                        placeholder="Optional"
                        prop:value=move || description.get()
                        on:input=move |e| description.set(event_target_value(&e))
                    />
                    <Show when=move || kind.get().is_numeric()>
                        <div class="pl-field-form__row">
                            <div>
                                <label class="pl-field-form__label" for="field-unit">{move || if kind.get() == FieldType::Currency { "Currency" } else { "Unit" }}</label>
                                <input
                                    id="field-unit"
                                    class="pl-input pl-input--sm"
                                    placeholder=move || if kind.get() == FieldType::Currency { "USD" } else { "h, pts…" }
                                    disabled=move || kind.get() == FieldType::Percent
                                    prop:value=move || unit.get()
                                    on:input=move |e| unit.set(event_target_value(&e))
                                />
                            </div>
                            <div>
                                <label class="pl-field-form__label" for="field-decimals">"Decimals"</label>
                                <input
                                    id="field-decimals"
                                    type="number"
                                    min="0"
                                    max="6"
                                    class="pl-input pl-input--sm"
                                    prop:value=move || decimals.get().to_string()
                                    on:input=move |e| decimals.set(event_target_value(&e).parse().unwrap_or(0).clamp(0, 6))
                                />
                            </div>
                            <div>
                                <label class="pl-field-form__label" for="field-format">"Format"</label>
                                <select
                                    id="field-format"
                                    class="pl-input pl-input--sm pl-select"
                                    prop:value=move || format.get()
                                    on:change=move |e| format.set(event_target_value(&e))
                                >
                                    <option value="PLAIN">"1234.5"</option>
                                    <option value="GROUPED">"1,234.5"</option>
                                </select>
                            </div>
                        </div>
                    </Show>
                    <Show when=move || kind.get().is_select()>
                        <span class="pl-field-form__label">"Options"</span>
                        <div class="pl-field-options">
                            {move || {
                                let list = options.get();
                                let n = list.len();
                                list.into_iter()
                                    .enumerate()
                                    .map(|(i, o)| view! { <OptionRow index=i count=n option=o options=options /> })
                                    .collect_view()
                            }}
                            <div class="pl-field-options__add">
                                <input
                                    class="pl-input pl-input--sm"
                                    placeholder="Add an option"
                                    aria-label="New option"
                                    prop:value=move || new_option.get()
                                    on:input=move |e| new_option.set(event_target_value(&e))
                                    on:keydown=move |e| if e.key() == "Enter" { e.prevent_default(); add_option(); }
                                />
                                <Button variant=ButtonVariant::Outline size=ButtonSize::Sm on:click=move |_| add_option()>"Add"</Button>
                            </div>
                        </div>
                    </Show>
                    <Show when=move || is_new() && scope().starts_with("p:")>
                        <label class="pl-field-form__check">
                            <input type="checkbox" prop:checked=move || in_library.get() on:change=move |e| in_library.set(event_target_checked(&e)) />
                            "Add to the workspace library (other projects can use it)"
                        </label>
                    </Show>
                </div>
            </DialogBody>
            <div class="pl-separator"></div>
            <DialogFooter>
                <Show when=move || !is_new()>
                    <Button variant=ButtonVariant::Ghost on:click=archive>
                        {move || if editing().is_some_and(|d| d.archived) { "Unarchive field" } else { "Archive field" }}
                    </Button>
                </Show>
                <Button variant=ButtonVariant::Outline style="margin-left:auto" on:click=move |_| open.set(false)>"Cancel"</Button>
                <Button
                    palette=Palette::Teal
                    style="margin-left:var(--spacing-2)"
                    disabled=Signal::derive(move || name.with(|n| n.trim().is_empty()))
                    on:click=save
                >
                    {move || if is_new() { "Create field" } else { "Save" }}
                </Button>
            </DialogFooter>
        </Dialog>
    }
}

#[component]
fn OptionRow(
    index: usize,
    count: usize,
    option: DraftOption,
    options: RwSignal<Vec<DraftOption>>,
) -> impl IntoView {
    let set = move |f: Box<dyn Fn(&mut DraftOption)>| {
        options.update(|o| {
            if let Some(x) = o.get_mut(index) {
                f(x)
            }
        })
    };
    let color = option.color.clone();
    view! {
        <div class="pl-field-option" data-archived=option.archived.then_some("")>
            <Menu placement=Placement::BottomStart>
                <MenuTrigger slot>
                    <button type="button" class="pl-field-color" data-color=color aria-label="Option color"></button>
                </MenuTrigger>
                <div class="pl-field-colors">
                    {OPTION_COLORS.into_iter().map(|c| view! {
                        <MenuItem on_select=Callback::new(move |_| set(Box::new(move |x| x.color = c.to_owned())))>
                            <span class="pl-field-color" data-color=c></span>
                            <span class="pl-menu-item__text">{c}</span>
                        </MenuItem>
                    }).collect_view()}
                </div>
            </Menu>
            <input
                class="pl-input pl-input--sm"
                aria-label="Option name"
                prop:value=option.name.clone()
                on:change=move |e| {
                    let v = event_target_value(&e);
                    set(Box::new(move |x| x.name = v.clone()))
                }
            />
            <IconButton label="Move up" variant=ButtonVariant::Ghost size=ButtonSize::Xs disabled={index == 0}
                on:click=move |_| options.update(|o| if index > 0 { o.swap(index, index - 1) })>
                <Icon icon=IconName::ChevronDown size=IconSize::Sm style="transform:rotate(180deg)" />
            </IconButton>
            <IconButton label="Move down" variant=ButtonVariant::Ghost size=ButtonSize::Xs disabled={index + 1 >= count}
                on:click=move |_| options.update(|o| if index + 1 < o.len() { o.swap(index, index + 1) })>
                <Icon icon=IconName::ChevronDown size=IconSize::Sm />
            </IconButton>
            {option.id.is_some().then(|| view! {
                <IconButton
                    label=if option.archived { "Unarchive option" } else { "Archive option" }
                    variant=ButtonVariant::Ghost
                    size=ButtonSize::Xs
                    on:click=move |_| set(Box::new(|x| x.archived = !x.archived))
                >
                    <Icon icon=IconName::Save size=IconSize::Sm color="fg.muted" />
                </IconButton>
            })}
            <IconButton label="Delete option" variant=ButtonVariant::Ghost size=ButtonSize::Xs
                on:click=move |_| options.update(|o| { if index < o.len() { o.remove(index); } })>
                <Icon icon=IconName::Trash size=IconSize::Sm color="fg.muted" />
            </IconButton>
        </div>
    }
}

struct SaveEdits {
    name: String,
    description: String,
    format: String,
    unit: String,
    decimals: i32,
    options: Vec<DraftOption>,
}

/// Save an edited field: the definition, then option changes (deleted,
/// added, renamed/recolored/archived, order), one after the other, then
/// re-read the scope.
fn save_edits(fx: super::state::FieldsState, def: &FieldDef, scope: &str, e: SaveEdits) {
    use crate::api::gql;
    let numeric = def.ty().is_numeric();
    let select = def.ty().is_select();
    let def = def.clone();
    let scope = scope.to_owned();
    let toasts = crate::components::ui::use_toasts();
    leptos::task::spawn_local(async move {
        let mut steps: Vec<(&'static str, serde_json::Value)> = vec![(
            q::UPDATE_FIELD,
            json!({
                "id": def.id, "name": e.name, "description": e.description,
                "numberFormat": numeric.then_some(e.format.clone()),
                "unit": numeric.then_some(e.unit.clone()),
                "decimals": numeric.then_some(e.decimals),
                "requestId": request_id(),
            }),
        )];
        if select {
            let kept: Vec<String> = e.options.iter().filter_map(|o| o.id.clone()).collect();
            for o in def.options.iter().filter(|o| !kept.contains(&o.id)) {
                steps.push((
                    q::DELETE_OPTION,
                    json!({ "id": o.id, "requestId": request_id() }),
                ));
            }
            for o in &e.options {
                match &o.id {
                    Some(oid) => {
                        if let Some(cur) = def.option(oid)
                            && (cur.name != o.name || cur.color != o.color || cur.archived != o.archived)
                        {
                            steps.push((
                                q::UPDATE_OPTION,
                                json!({ "id": oid, "name": o.name, "color": o.color, "archived": o.archived, "requestId": request_id() }),
                            ));
                        }
                    }
                    None => steps.push((
                        q::CREATE_OPTION,
                        json!({ "fieldId": def.id, "name": o.name, "color": o.color, "requestId": request_id() }),
                    )),
                }
            }
            let order: Vec<String> = e.options.iter().filter_map(|o| o.id.clone()).collect();
            let current: Vec<String> = def
                .options
                .iter()
                .map(|o| o.id.clone())
                .filter(|i| order.contains(i))
                .collect();
            if order != current {
                steps.push((
                    q::REORDER_OPTIONS,
                    json!({ "fieldId": def.id, "optionIds": order, "requestId": request_id() }),
                ));
            }
        }
        for (doc, input) in steps {
            if let Err(err) = gql::<serde_json::Value>(doc, json!({ "input": input })).await {
                toasts.error(
                    "Couldn't save the field",
                    crate::api::handle_error(err).to_string(),
                );
                break;
            }
        }
        fx.refresh_scope(&scope);
        if def.project_id.is_none() {
            let ws = def.workspace_id.clone();
            fx.load_library(&ws);
        }
    });
}
