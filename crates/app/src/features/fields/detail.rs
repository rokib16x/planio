//! The "Fields" section of the task detail: the fields of the task's
//! projects (and any other field it has a value for), editable in place;
//! library fields can be added to the task.

use leptos::{prelude::*, task::spawn_local};
use serde::Deserialize;
use serde_json::json;

use super::{
    editor::FieldInput,
    graphql as q,
    state::{FieldDef, ValueRes, use_fields},
};
use crate::{
    api::gql,
    components::ui::{Icon, IconName, IconSize, Menu, MenuItem, MenuTrigger, Placement},
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TaskFieldsData {
    task_custom_fields: TaskFields,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TaskFields {
    fields: Vec<FieldDef>,
    values: Vec<ValueRes>,
}

#[component]
pub fn TaskFieldsSection(
    #[prop(into)] task_id: Signal<String>,
    /// Read-only (archived projects, guests).
    #[prop(into, optional)]
    disabled: Signal<bool>,
) -> impl IntoView {
    let fx = use_fields();
    let fields = RwSignal::new(Vec::<String>::new());
    // Re-read when the task or a definition changes (options, renames).
    Effect::new(move |_| {
        let tid = task_id.get();
        if tid.is_empty() {
            return;
        }
        fx.defs.track();
        spawn_local(async move {
            if let Ok(d) = gql::<TaskFieldsData>(q::TASK_FIELDS, json!({ "t": tid.clone() })).await
            {
                let ids: Vec<String> = d
                    .task_custom_fields
                    .fields
                    .iter()
                    .map(|f| f.id.clone())
                    .collect();
                let set = std::collections::HashSet::from([tid]);
                fx.defs.update_untracked(|m| {
                    for f in d.task_custom_fields.fields {
                        m.insert(f.id.clone(), f);
                    }
                });
                fx.put_values(Some(&set), d.task_custom_fields.values);
                fields.try_update(|v| {
                    // Keep fields added here but not saved yet.
                    let extra: Vec<String> =
                        v.iter().filter(|x| !ids.contains(x)).cloned().collect();
                    *v = ids;
                    v.extend(extra);
                });
            }
        });
    });
    let rows = move || {
        fields
            .get()
            .into_iter()
            .filter_map(|id| fx.def(&id))
            .filter(|d| !d.archived || fx.value(&task_id.get(), &d.id).is_some())
            .collect::<Vec<_>>()
    };
    let addable = move || {
        let have = fields.get();
        fx.library
            .get()
            .into_iter()
            .filter(|id| !have.contains(id))
            .filter_map(|id| fx.def(&id))
            .filter(|d| !d.archived)
            .collect::<Vec<_>>()
    };
    view! {
        <div class="pl-task-fields" data-testid="TaskFields">
            <For each=rows key=|d| (d.id.clone(), d.name.clone(), d.options.len()) let:d>
                {
                    let fid = StoredValue::new(d.id.clone());
                    view! {
                        <div class="pl-td-row pl-task-field">
                            <div class="pl-td-row__label" title=d.description.clone()>
                                <span class="pl-truncate">{d.name.clone()}</span>
                            </div>
                            <div class="pl-td-row__content pl-task-field__value">
                                {move || view! {
                                    <FieldInput
                                        field_id=fid.get_value()
                                        value=Signal::derive(move || fx.value(&task_id.get(), &fid.get_value()))
                                        placeholder="—"
                                        disabled=disabled.get()
                                        on_change=Callback::new(move |v| fx.set_value(&task_id.get_untracked(), &fid.get_value(), v))
                                    />
                                }}
                            </div>
                        </div>
                    }
                }
            </For>
            <Show when=move || !disabled.get() && !addable().is_empty()>
                <div class="pl-td-row pl-task-field">
                    <div class="pl-td-row__label"><span>"Fields"</span></div>
                    <div class="pl-td-row__content">
                        <Menu placement=Placement::BottomStart>
                            <MenuTrigger slot>
                                <button type="button" class="pl-icon-button--unstyled pl-clickable-light pl-task-fields__add" aria-label="Add a field to this task">
                                    <Icon icon=IconName::Plus size=IconSize::Sm color="fg.muted" />
                                    <span>"Add field"</span>
                                </button>
                            </MenuTrigger>
                            {move || addable().into_iter().map(|d| {
                                let id = d.id.clone();
                                view! {
                                    <MenuItem on_select=Callback::new(move |_| fields.update(|v| v.push(id.clone())))>
                                        <span class="pl-menu-item__text">{d.name.clone()}</span>
                                        <span class="pl-field-type-label">{d.ty().label()}</span>
                                    </MenuItem>
                                }
                            }).collect_view()}
                        </Menu>
                    </div>
                </div>
            </Show>
        </div>
    }
}
