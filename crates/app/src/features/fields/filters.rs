//! Filtering, grouping and sorting the list/board by custom fields.

use leptos::prelude::*;
use planio_core::models::fields::{FieldFilter, FieldSort, FieldType, op, ops_for};

use super::state::FieldDef;
use crate::{
    components::ui::{
        Button, ButtonSize, ButtonVariant, Icon, IconButton, IconName, IconSize, Menu,
        MenuGroupLabel, MenuItem, MenuSeparator, MenuTrigger, Placement, Popover, PopoverTrigger,
    },
    features::{task_views::ViewCtx, teammate::TeammateAvatar},
};

fn op_label(o: &str) -> &'static str {
    match o {
        op::IS_SET => "is set",
        op::IS_NOT_SET => "is empty",
        op::CONTAINS => "contains",
        op::ANY_OF => "is any of",
        op::NONE_OF => "is none of",
        op::ALL_OF => "has all of",
        op::RANGE => "is between",
        op::IS_CHECKED => "is checked",
        op::IS_NOT_CHECKED => "is not checked",
        _ => "",
    }
}

/// Sort by a field: ascending, then descending, then off.
pub fn cycle_field_sort(ctx: &ViewCtx, field_id: &str) {
    let next = match ctx.field_sort.get_untracked() {
        Some(s) if s.field_id == field_id && !s.desc => Some(FieldSort {
            field_id: field_id.to_owned(),
            desc: true,
        }),
        Some(s) if s.field_id == field_id => None,
        _ => Some(FieldSort {
            field_id: field_id.to_owned(),
            desc: false,
        }),
    };
    ctx.field_sort.set(next);
}

/// The "Filter" button: custom field filters of the list/board.
#[component]
pub fn FilterMenu() -> impl IntoView {
    let ctx = expect_context::<ViewCtx>();
    let open = RwSignal::new(false);
    let count = move || ctx.field_filters.with(Vec::len);
    let defs = Signal::derive(move || ctx.scope_field_defs());
    view! {
        <Popover open=open placement=Placement::BottomEnd auto_width=true content_class="pl-filter-popover">
            <PopoverTrigger slot>
                <Button variant=ButtonVariant::Ghost size=ButtonSize::Xs attr:aria-label="Filter tasks" attr:data-active=move || (count() > 0).then_some("")>
                    <Icon icon=IconName::FilterAlt />
                    "Filter"
                    {move || (count() > 0).then(|| view! { <span class="pl-filter-count">{count()}</span> })}
                </Button>
            </PopoverTrigger>
            <div class="pl-filter-panel" on:click=|e| e.stop_propagation()>
                <div class="pl-filter-panel__head">
                    <span class="pl-text pl-text--sm pl-text--medium">"Filters"</span>
                    <Show when=move || { count() > 0 }>
                        <Button variant=ButtonVariant::Ghost size=ButtonSize::Xs on:click=move |_| ctx.field_filters.set(Vec::new())>"Clear"</Button>
                    </Show>
                </div>
                <FilterList list=ctx.field_filters defs=defs />
            </div>
        </Popover>
    }
}

/// Custom field filters of the advanced search (`/search`): the
/// workspace's fields the viewer may see.
#[component]
pub fn SearchFieldFilters(
    #[prop(into)] value: Signal<Vec<FieldFilter>>,
    #[prop(into)] on_change: Callback<Vec<FieldFilter>>,
) -> impl IntoView {
    let g = expect_context::<crate::state::global::GlobalState>();
    let defs = RwSignal::new(Vec::<FieldDef>::new());
    let fx = super::state::use_fields();
    Effect::new(move |_| {
        let Some(ws) = g.workspace_id() else { return };
        leptos::task::spawn_local(async move {
            #[derive(serde::Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct D {
                workspace_custom_fields: Vec<FieldDef>,
            }
            if let Ok(d) = crate::api::gql::<D>(
                super::graphql::WORKSPACE_FIELDS,
                serde_json::json!({ "w": ws }),
            )
            .await
            {
                fx.defs.update(|m| {
                    for f in &d.workspace_custom_fields {
                        m.insert(f.id.clone(), f.clone());
                    }
                });
                defs.try_set(
                    d.workspace_custom_fields
                        .into_iter()
                        .filter(|f| !f.archived)
                        .collect(),
                );
            }
        });
    });
    let list = RwSignal::new(value.get_untracked());
    Effect::new(move |_| {
        let v = value.get();
        if list.with_untracked(|l| *l != v) {
            list.set(v);
        }
    });
    Effect::new(move |prev: Option<()>| {
        let l = list.get();
        if prev.is_some() && value.with_untracked(|v| *v != l) {
            on_change.run(l);
        }
    });
    view! {
        <div class="pl-filter-panel pl-filter-panel--inline">
            <FilterList list=list defs=Signal::derive(move || defs.get()) />
        </div>
    }
}

/// Filter rows plus "Add filter".
#[component]
fn FilterList(
    list: RwSignal<Vec<FieldFilter>>,
    #[prop(into)] defs: Signal<Vec<FieldDef>>,
) -> impl IntoView {
    let fx = super::state::use_fields();
    view! {
        {move || {
            let filters = list.get();
            if filters.is_empty() {
                return view! { <p class="pl-filter-panel__empty">"Filter by a custom field."</p> }.into_any();
            }
            filters
                .into_iter()
                .enumerate()
                .map(|(i, f)| {
                    let def = fx.def(&f.field_id);
                    view! { <FilterRow index=i filter=f def=def list=list /> }
                })
                .collect_view()
                .into_any()
        }}
        <select
            class="pl-input pl-input--sm pl-select pl-filter-add"
            aria-label="Add filter"
            prop:value=""
            on:change=move |e| {
                let fid = event_target_value(&e);
                if let Some(d) = defs.get_untracked().into_iter().find(|d| d.id == fid) {
                    let first = ops_for(d.ty())[0];
                    list.update(|v| v.push(FieldFilter { field_id: fid.clone(), op: first.to_owned(), ..Default::default() }));
                }
                if let Some(el) = e.target().and_then(|t| wasm_bindgen::JsCast::dyn_into::<web_sys::HtmlSelectElement>(t).ok()) {
                    el.set_value("");
                }
            }
        >
            <option value="">"+ Add filter…"</option>
            {move || defs.get().into_iter().map(|d| view! { <option value=d.id.clone()>{d.name.clone()}</option> }).collect_view()}
        </select>
    }
}

#[component]
fn FilterRow(
    index: usize,
    filter: FieldFilter,
    def: Option<FieldDef>,
    list: RwSignal<Vec<FieldFilter>>,
) -> impl IntoView {
    let g = expect_context::<crate::state::global::GlobalState>();
    let Some(def) = def else {
        return ().into_any();
    };
    let ty = def.ty();
    let update = move |f: Box<dyn Fn(&mut FieldFilter)>| {
        list.update(|v| {
            if let Some(x) = v.get_mut(index) {
                f(x)
            }
        })
    };
    let current = filter.clone();
    let value_editor = match filter.op.as_str() {
        op::CONTAINS => view! {
            <input
                class="pl-input pl-input--sm"
                aria-label="Text"
                placeholder="Text"
                prop:value=filter.text.clone().unwrap_or_default()
                on:change=move |e| {
                    let v = event_target_value(&e);
                    update(Box::new(move |x| x.text = Some(v.clone())))
                }
            />
        }
        .into_any(),
        op::ANY_OF | op::NONE_OF | op::ALL_OF => {
            let choices: Vec<(String, String, Option<String>)> = match ty {
                FieldType::Person => {
                    g.teammates
                        .all()
                        .into_iter()
                        .map(|t| (t.id.clone(), t.name.clone(), None))
                        .collect()
                }
                _ => def
                    .options
                    .iter()
                    .filter(|o| !o.archived)
                    .map(|o| (o.id.clone(), o.name.clone(), Some(o.color.clone())))
                    .collect(),
            };
            view! {
                <div class="pl-filter-choices">
                    {choices.into_iter().map(|(id, name, color)| {
                        let checked = current.ids.contains(&id);
                        let id2 = id.clone();
                        view! {
                            <label class="pl-filter-choice">
                                <input
                                    type="checkbox"
                                    prop:checked=checked
                                    on:change=move |e| {
                                        let on = event_target_checked(&e);
                                        let id = id2.clone();
                                        update(Box::new(move |x| {
                                            x.ids.retain(|i| *i != id);
                                            if on {
                                                x.ids.push(id.clone());
                                            }
                                        }))
                                    }
                                />
                                {match color {
                                    Some(c) => view! { <span class="pl-field-chip" data-color=c>{name}</span> }.into_any(),
                                    None => view! { <span class="pl-field-person"><TeammateAvatar teammate_id=id.clone() /><span>{name}</span></span> }.into_any(),
                                }}
                            </label>
                        }
                    }).collect_view()}
                </div>
            }
            .into_any()
        }
        op::RANGE if ty == FieldType::Date => view! {
            <div class="pl-filter-range">
                <input type="date" class="pl-input pl-input--sm" aria-label="From"
                    prop:value=filter.from.clone().unwrap_or_default()
                    on:change=move |e| { let v = event_target_value(&e); update(Box::new(move |x| x.from = (!v.is_empty()).then(|| v.clone()))) } />
                <span>"–"</span>
                <input type="date" class="pl-input pl-input--sm" aria-label="To"
                    prop:value=filter.to.clone().unwrap_or_default()
                    on:change=move |e| { let v = event_target_value(&e); update(Box::new(move |x| x.to = (!v.is_empty()).then(|| v.clone()))) } />
            </div>
        }
        .into_any(),
        op::RANGE => view! {
            <div class="pl-filter-range">
                <input type="number" class="pl-input pl-input--sm" aria-label="Minimum" placeholder="Min"
                    prop:value=filter.min.map(|m| m.to_string()).unwrap_or_default()
                    on:change=move |e| { let v = event_target_value(&e).parse().ok(); update(Box::new(move |x| x.min = v)) } />
                <span>"–"</span>
                <input type="number" class="pl-input pl-input--sm" aria-label="Maximum" placeholder="Max"
                    prop:value=filter.max.map(|m| m.to_string()).unwrap_or_default()
                    on:change=move |e| { let v = event_target_value(&e).parse().ok(); update(Box::new(move |x| x.max = v)) } />
            </div>
        }
        .into_any(),
        _ => ().into_any(),
    };
    view! {
        <div class="pl-filter-row">
            <span class="pl-filter-row__field pl-truncate">{def.name.clone()}</span>
            <select
                class="pl-input pl-input--sm pl-select"
                aria-label="Operator"
                prop:value=filter.op.clone()
                on:change=move |e| {
                    let v = event_target_value(&e);
                    update(Box::new(move |x| x.op = v.clone()))
                }
            >
                {ops_for(ty).iter().map(|o| view! { <option value=*o>{op_label(o)}</option> }).collect_view()}
            </select>
            <IconButton label="Remove filter" variant=ButtonVariant::Ghost size=ButtonSize::Xs
                on:click=move |_| list.update(|v| { if index < v.len() { v.remove(index); } })>
                <Icon icon=IconName::X size=IconSize::Sm color="fg.muted" />
            </IconButton>
            <div class="pl-filter-row__value">{value_editor}</div>
        </div>
    }
    .into_any()
}

/// The "Group" menu: group by a select, person or checkbox field.
#[component]
pub fn GroupMenu() -> impl IntoView {
    let ctx = expect_context::<ViewCtx>();
    let label = move || {
        ctx.group_by
            .get()
            .and_then(|id| ctx.fx.def(&id))
            .map(|d| format!(": {}", d.name))
            .unwrap_or_default()
    };
    view! {
        <Menu placement=Placement::BottomEnd>
            <MenuTrigger slot>
                <Button variant=ButtonVariant::Ghost size=ButtonSize::Xs attr:aria-label="Group tasks" attr:data-active=move || ctx.group_by.with(Option::is_some).then_some("")>
                    <Icon icon=IconName::Group />
                    "Group"
                    {label}
                </Button>
            </MenuTrigger>
            <MenuItem class="pl-menu-item--radio" on_select=Callback::new(move |_| ctx.group_by.set(None))>
                <span class="pl-menu-item__text">"Sections"</span>
                <span class="pl-menu-item__indicator" style=move || if ctx.group_by.with(Option::is_none) { "" } else { "visibility:hidden" }>
                    <Icon icon=IconName::Check size=IconSize::Sm inherit=true />
                </span>
            </MenuItem>
            <MenuSeparator />
            <MenuGroupLabel>"Custom fields"</MenuGroupLabel>
            {move || {
                let list: Vec<FieldDef> = ctx.scope_field_defs().into_iter().filter(|d| d.ty().groupable()).collect();
                if list.is_empty() {
                    return view! { <MenuItem disabled=true>"No select, people or checkbox fields"</MenuItem> }.into_any();
                }
                list.into_iter()
                    .map(|d| {
                        let id = d.id.clone();
                        let id2 = d.id.clone();
                        view! {
                            <MenuItem class="pl-menu-item--radio" on_select=Callback::new(move |_| ctx.group_by.set(Some(id.clone())))>
                                <span class="pl-menu-item__text">{d.name.clone()}</span>
                                <span class="pl-menu-item__indicator" style=move || if ctx.group_by.get().as_deref() == Some(id2.as_str()) { "" } else { "visibility:hidden" }>
                                    <Icon icon=IconName::Check size=IconSize::Sm inherit=true />
                                </span>
                            </MenuItem>
                        }
                    })
                    .collect_view()
                    .into_any()
            }}
        </Menu>
    }
}
