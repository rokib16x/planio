//! Showing and editing one value: the same editor in list cells, the task
//! detail, board cards (read-only) and the bulk action bar.

use leptos::{ev, html, prelude::*};
use planio_core::models::fields::{FieldType, FieldValue, format_number, valid_url};
use wasm_bindgen::JsCast;

use super::state::{FieldDef, OptionDef, use_fields};
use crate::{
    components::ui::{
        Icon, IconName, IconSize, Menu, MenuItem, MenuSeparator, MenuTrigger, Placement,
        date_picker::DatePickerPopover,
    },
    features::{
        task::{components::focus_later, dates},
        teammate::TeammateAvatar,
    },
    state::global::GlobalState,
};

/// An option as a colored chip.
#[component]
pub fn OptionChip(option: OptionDef) -> impl IntoView {
    view! {
        <span class="pl-field-chip" data-color=option.color.clone() title=option.name.clone()>
            <span class="pl-truncate">{option.name.clone()}</span>
        </span>
    }
}

/// A value as text (exports, tooltips, group names).
pub fn value_text(def: &FieldDef, v: &FieldValue, g: &GlobalState) -> String {
    let ty = def.ty();
    match ty {
        FieldType::Text | FieldType::Url => v.text.clone().unwrap_or_default(),
        FieldType::Number | FieldType::Currency | FieldType::Percent => v
            .number
            .map(|n| format_number(ty, n, &def.number_format()))
            .unwrap_or_default(),
        FieldType::Date => v
            .date
            .as_deref()
            .and_then(|d| chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").ok())
            .map(|d| dates::format_due_date_on(d, dates::today()))
            .unwrap_or_default(),
        FieldType::Checkbox => if v.checked == Some(true) { "✓" } else { "" }.into(),
        FieldType::Person => v
            .teammate_id
            .as_deref()
            .and_then(|t| g.teammates.with(t, |m| m.map(|m| m.name.clone())))
            .unwrap_or_default(),
        FieldType::SingleSelect | FieldType::MultiSelect => v
            .option_ids
            .iter()
            .filter_map(|o| def.option(o).map(|o| o.name.clone()))
            .collect::<Vec<_>>()
            .join(", "),
    }
}

/// A value, read-only (board cards, timeline tooltip).
#[component]
pub fn FieldValueView(def: FieldDef, value: FieldValue) -> impl IntoView {
    let g = expect_context::<GlobalState>();
    match def.ty() {
        FieldType::SingleSelect | FieldType::MultiSelect => value
            .option_ids
            .iter()
            .filter_map(|o| def.option(o).cloned())
            .map(|o| view! { <OptionChip option=o /> })
            .collect_view()
            .into_any(),
        FieldType::Person => {
            let t = value.teammate_id.clone().unwrap_or_default();
            view! {
                <span class="pl-field-person">
                    <TeammateAvatar teammate_id=t.clone() />
                    <span class="pl-truncate">{value_text(&def, &value, &g)}</span>
                </span>
            }
            .into_any()
        }
        FieldType::Checkbox => view! {
            <span class="pl-field-check" data-checked=(value.checked == Some(true)).then_some("")>
                <Icon icon=IconName::Check size=IconSize::Xs inherit=true />
            </span>
        }
        .into_any(),
        FieldType::Url => {
            let href = value.text.clone().unwrap_or_default();
            let safe = valid_url(&href);
            let label = href
                .trim_start_matches("https://")
                .trim_start_matches("http://")
                .to_owned();
            view! {
                <a
                    class="pl-field-link pl-truncate"
                    href=safe.then_some(href)
                    target="_blank"
                    rel="noopener noreferrer"
                    on:click=|e| e.stop_propagation()
                >
                    {label}
                </a>
            }
            .into_any()
        }
        _ => view! { <span class="pl-truncate">{value_text(&def, &value, &g)}</span> }.into_any(),
    }
}

/// An editable value: shows it and opens the type's editor on click.
/// `on_change` gets the new value (empty clears).
#[component]
pub fn FieldInput(
    #[prop(into)] field_id: String,
    #[prop(into)] value: Signal<Option<FieldValue>>,
    #[prop(into)] on_change: Callback<FieldValue>,
    /// Placeholder shown without a value (e.g. "—").
    #[prop(into, optional)]
    placeholder: String,
    #[prop(optional)] disabled: bool,
) -> impl IntoView {
    let fx = use_fields();
    let g = expect_context::<GlobalState>();
    let fid = StoredValue::new(field_id);
    let def = Memo::new(move |_| fx.defs.with(|d| d.get(&fid.get_value()).cloned()));
    let placeholder = StoredValue::new(placeholder);
    move || {
        let Some(def) = def.get() else {
            return ().into_any();
        };
        let ty = def.ty();
        let current = move || value.get().filter(|v| !v.is_empty());
        let empty = move || {
            view! { <span class="pl-field-input__empty">{placeholder.get_value()}</span> }
        };
        if disabled {
            return match current() {
                Some(v) => view! { <span class="pl-field-input"><FieldValueView def=def.clone() value=v /></span> }.into_any(),
                None => empty().into_any(),
            };
        }
        match ty {
            FieldType::Text | FieldType::Url | FieldType::Number | FieldType::Currency
            | FieldType::Percent => {
                let editing = RwSignal::new(false);
                let draft = RwSignal::new(String::new());
                let input_ref = NodeRef::<html::Input>::new();
                let def2 = def.clone();
                let start = move |e: ev::MouseEvent| {
                    e.stop_propagation();
                    let cur = value.get_untracked().unwrap_or_default();
                    draft.set(match ty {
                        FieldType::Text | FieldType::Url => cur.text.unwrap_or_default(),
                        _ => cur.number.map(|n| n.to_string()).unwrap_or_default(),
                    });
                    editing.set(true);
                };
                Effect::new(move |_| {
                    if editing.get() {
                        focus_later(input_ref.get().map(|e| e.unchecked_into()));
                    }
                });
                let commit = move || {
                    if !editing.get_untracked() {
                        return;
                    }
                    editing.set(false);
                    let d = draft.get_untracked().trim().to_owned();
                    let next = match ty {
                        FieldType::Text | FieldType::Url => FieldValue {
                            text: (!d.is_empty()).then_some(d),
                            ..Default::default()
                        },
                        _ => FieldValue {
                            number: d
                                .trim_end_matches('%')
                                .replace(',', "")
                                .parse::<f64>()
                                .ok(),
                            ..Default::default()
                        },
                    };
                    if Some(&next) != value.get_untracked().as_ref() {
                        on_change.run(next);
                    }
                };
                view! {
                    <span class="pl-field-input pl-field-input--text" on:click=start>
                        <Show
                            when=move || editing.get()
                            fallback=move || {
                                let def = def2.clone();
                                match current() {
                                    Some(v) => view! { <FieldValueView def=def value=v /> }.into_any(),
                                    None => empty().into_any(),
                                }
                            }
                        >
                            <input
                                node_ref=input_ref
                                class="pl-field-input__input"
                                inputmode=if matches!(ty, FieldType::Text | FieldType::Url) { "text" } else { "decimal" }
                                placeholder=if ty == FieldType::Url { "https://" } else { "" }
                                prop:value=move || draft.get()
                                on:input=move |e| draft.set(event_target_value(&e))
                                on:click=|e| e.stop_propagation()
                                on:blur=move |_| commit()
                                on:keydown=move |e: ev::KeyboardEvent| match e.key().as_str() {
                                    "Enter" => {
                                        e.prevent_default();
                                        commit();
                                    }
                                    "Escape" => editing.set(false),
                                    _ => {}
                                }
                            />
                        </Show>
                    </span>
                }
                .into_any()
            }
            FieldType::Date => {
                let date = Signal::derive(move || {
                    value
                        .get()
                        .and_then(|v| v.date)
                        .and_then(|d| chrono::NaiveDate::parse_from_str(&d, "%Y-%m-%d").ok())
                });
                let def2 = def.clone();
                view! {
                    <span class="pl-field-input" on:click=|e| e.stop_propagation()>
                        <DatePickerPopover
                            value=date
                            on_change=Callback::new(move |d: Option<chrono::NaiveDate>| {
                                on_change.run(FieldValue { date: d.map(|d| d.to_string()), ..Default::default() })
                            })
                        >
                            <span class="pl-field-input__trigger">
                                {move || match current() {
                                    Some(v) => view! { <FieldValueView def=def2.clone() value=v /> }.into_any(),
                                    None => view! { <Icon icon=IconName::CalendarAlt size=IconSize::Sm color="fg.muted" /> }.into_any(),
                                }}
                            </span>
                        </DatePickerPopover>
                    </span>
                }
                .into_any()
            }
            FieldType::Checkbox => view! {
                <span class="pl-field-input pl-field-input--check">
                    <button
                        type="button"
                        class="pl-field-check pl-field-check--button"
                        role="checkbox"
                        aria-checked=move || if current().is_some() { "true" } else { "false" }
                        aria-label=def.name.clone()
                        data-checked=move || current().is_some().then_some("")
                        on:click=move |e| {
                            e.stop_propagation();
                            let on = current().is_none();
                            on_change.run(FieldValue { checked: on.then_some(true), ..Default::default() });
                        }
                    >
                        <Icon icon=IconName::Check size=IconSize::Xs inherit=true />
                    </button>
                </span>
            }
            .into_any(),
            FieldType::SingleSelect | FieldType::MultiSelect => {
                let multi = ty == FieldType::MultiSelect;
                let def2 = def.clone();
                let options = StoredValue::new(def.live_options());
                view! {
                    <span class="pl-field-input" on:click=|e| e.stop_propagation()>
                        <Menu placement=Placement::BottomStart trigger_class="pl-field-input__trigger">
                            <MenuTrigger slot>
                                <span class="pl-field-input__trigger">
                                    {move || match current() {
                                        Some(v) => view! { <FieldValueView def=def2.clone() value=v /> }.into_any(),
                                        None => view! { <span class="pl-field-input__empty">{placeholder.get_value()}</span> }.into_any(),
                                    }}
                                </span>
                            </MenuTrigger>
                            {move || options.get_value()
                                .into_iter()
                                .map(|o| {
                                    let oid = o.id.clone();
                                    let oid2 = o.id.clone();
                                    let selected = move || value.get().is_some_and(|v| v.option_ids.contains(&oid2));
                                    view! {
                                        <MenuItem
                                            keep_open=multi
                                            class="pl-menu-item--radio"
                                            on_select=Callback::new(move |_| {
                                                let cur = value.get_untracked().unwrap_or_default();
                                                let mut ids = cur.option_ids.clone();
                                                if multi {
                                                    if ids.contains(&oid) {
                                                        ids.retain(|x| *x != oid);
                                                    } else {
                                                        ids.push(oid.clone());
                                                    }
                                                } else if ids == vec![oid.clone()] {
                                                    ids.clear();
                                                } else {
                                                    ids = vec![oid.clone()];
                                                }
                                                on_change.run(FieldValue { option_ids: ids, ..Default::default() });
                                            })
                                        >
                                            <span class="pl-menu-item__text"><OptionChip option=o.clone() /></span>
                                            <span class="pl-menu-item__indicator" style=move || if selected() { "" } else { "visibility:hidden" }>
                                                <Icon icon=IconName::Check size=IconSize::Sm inherit=true />
                                            </span>
                                        </MenuItem>
                                    }
                                })
                                .collect_view()}
                            <MenuSeparator />
                            <MenuItem on_select=Callback::new(move |_| on_change.run(FieldValue::default()))>"Clear"</MenuItem>
                        </Menu>
                    </span>
                }
                .into_any()
            }
            FieldType::Person => {
                let def2 = def.clone();
                view! {
                    <span class="pl-field-input" on:click=|e| e.stop_propagation()>
                        <Menu placement=Placement::BottomStart trigger_class="pl-field-input__trigger" content_class="pl-field-person-menu">
                            <MenuTrigger slot>
                                <span class="pl-field-input__trigger">
                                    {move || match current() {
                                        Some(v) => view! { <FieldValueView def=def2.clone() value=v /> }.into_any(),
                                        None => view! { <span class="pl-field-input__empty">{placeholder.get_value()}</span> }.into_any(),
                                    }}
                                </span>
                            </MenuTrigger>
                            {move || {
                                g.teammates
                                    .all()
                                    .into_iter()
                                    .map(|t| {
                                        let id = t.id.clone();
                                        view! {
                                            <MenuItem on_select=Callback::new(move |_| on_change.run(FieldValue { teammate_id: Some(id.clone()), ..Default::default() }))>
                                                <span class="pl-field-person">
                                                    <TeammateAvatar teammate_id=t.id.clone() />
                                                    <span>{t.name.clone()}</span>
                                                </span>
                                            </MenuItem>
                                        }
                                    })
                                    .collect_view()
                            }}
                            <MenuSeparator />
                            <MenuItem on_select=Callback::new(move |_| on_change.run(FieldValue::default()))>"Clear"</MenuItem>
                        </Menu>
                    </span>
                }
                .into_any()
            }
        }
    }
}

/// A list cell of a custom field column.
#[component]
pub fn FieldCell(
    task_id: String,
    field_id: String,
    #[prop(into)] width: Signal<String>,
) -> impl IntoView {
    let fx = use_fields();
    let (tid, fid) = (
        StoredValue::new(task_id),
        StoredValue::new(field_id.clone()),
    );
    let value = Signal::derive(move || fx.value(&tid.get_value(), &fid.get_value()));
    let style = move || {
        let w = crate::features::task_views::px_width(&width.get(), 120.0).clamp(120.0, 280.0);
        format!("width:{w}px;min-width:{w}px")
    };
    let numeric = move || {
        fx.defs
            .with(|d| d.get(&fid.get_value()).is_some_and(|f| f.ty().is_numeric()))
    };
    view! {
        <div class="pl-cell pl-cell--hover pl-cell--field" class:pl-cell--numeric=numeric style=style>
            <FieldInput
                field_id=field_id
                value=value
                on_change=Callback::new(move |v: FieldValue| fx.set_value(&tid.get_value(), &fid.get_value(), v))
            />
        </div>
    }
}
