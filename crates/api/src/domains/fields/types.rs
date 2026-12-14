//! Output and input types of the fields domain.

use async_graphql::{Enum, ID, InputObject, SimpleObject};
use planio_core::{
    models::fields as m,
    repo::fields::{self as repo, views::SavedView as ViewRow},
};
use serde::{Deserialize, Serialize};

use crate::scalars::{Map, fmt_time};

/// The type of a custom field.
#[derive(Enum, Copy, Clone, Eq, PartialEq, Debug, Serialize, Deserialize)]
#[graphql(name = "CustomFieldType")]
pub enum CustomFieldType {
    Text,
    Number,
    Currency,
    Percent,
    Date,
    SingleSelect,
    MultiSelect,
    Person,
    Checkbox,
    Url,
}

impl From<CustomFieldType> for m::FieldType {
    fn from(t: CustomFieldType) -> Self {
        match t {
            CustomFieldType::Text => m::FieldType::Text,
            CustomFieldType::Number => m::FieldType::Number,
            CustomFieldType::Currency => m::FieldType::Currency,
            CustomFieldType::Percent => m::FieldType::Percent,
            CustomFieldType::Date => m::FieldType::Date,
            CustomFieldType::SingleSelect => m::FieldType::SingleSelect,
            CustomFieldType::MultiSelect => m::FieldType::MultiSelect,
            CustomFieldType::Person => m::FieldType::Person,
            CustomFieldType::Checkbox => m::FieldType::Checkbox,
            CustomFieldType::Url => m::FieldType::Url,
        }
    }
}

impl From<m::FieldType> for CustomFieldType {
    fn from(t: m::FieldType) -> Self {
        match t {
            m::FieldType::Text => CustomFieldType::Text,
            m::FieldType::Number => CustomFieldType::Number,
            m::FieldType::Currency => CustomFieldType::Currency,
            m::FieldType::Percent => CustomFieldType::Percent,
            m::FieldType::Date => CustomFieldType::Date,
            m::FieldType::SingleSelect => CustomFieldType::SingleSelect,
            m::FieldType::MultiSelect => CustomFieldType::MultiSelect,
            m::FieldType::Person => CustomFieldType::Person,
            m::FieldType::Checkbox => CustomFieldType::Checkbox,
            m::FieldType::Url => CustomFieldType::Url,
        }
    }
}

/// An option of a select field.
#[derive(SimpleObject, Clone)]
pub struct CustomFieldOption {
    pub id: ID,
    pub field_id: ID,
    pub name: String,
    /// A palette color name (`gray`, `red`, `orange`, `yellow`, `green`,
    /// `teal`, `blue`, `cyan`, `purple`, `pink`).
    pub color: String,
    pub position: f64,
    /// Archived options keep their values but can't be picked.
    pub archived: bool,
}

/// A custom field: a workspace library field (`projectId` null) or a
/// project's own field.
#[derive(SimpleObject, Clone)]
pub struct CustomField {
    pub id: ID,
    pub workspace_id: ID,
    pub project_id: Option<ID>,
    pub name: String,
    pub description: String,
    #[graphql(name = "type")]
    pub field_type: CustomFieldType,
    /// Numbers: `PLAIN` or `GROUPED` (thousands separators).
    pub number_format: String,
    /// Number unit label, or the ISO currency code of a currency field.
    pub unit: String,
    pub decimals: i32,
    pub archived: bool,
    pub created_by: Option<ID>,
    pub created_at: String,
    pub updated_at: String,
    /// Options of select fields, by position (archived ones included).
    pub options: Vec<CustomFieldOption>,
}

impl From<repo::Field> for CustomField {
    fn from(f: repo::Field) -> Self {
        let ty = f.ty();
        let r = f.row;
        Self {
            id: ID(r.id),
            workspace_id: ID(r.workspace_id),
            project_id: r.project_id.map(ID),
            name: r.name,
            description: r.description,
            field_type: ty.into(),
            number_format: r.number_format,
            unit: r.unit,
            decimals: r.decimals as i32,
            archived: r.archived_at.is_some(),
            created_by: r.created_by.map(ID),
            created_at: fmt_time(&r.created_at),
            updated_at: fmt_time(&r.updated_at),
            options: f
                .options
                .into_iter()
                .map(|o| CustomFieldOption {
                    id: ID(o.id),
                    field_id: ID(o.field_id),
                    name: o.name,
                    color: o.color,
                    position: o.position,
                    archived: o.archived,
                })
                .collect(),
        }
    }
}

/// A field as a project (or the viewer's My Tasks) uses it: list column and
/// board card settings.
#[derive(SimpleObject, Clone)]
pub struct ScopedCustomField {
    pub field_id: ID,
    pub field: CustomField,
    /// Order among the project's fields (task detail).
    pub position: f64,
    /// List column width (`"160px"`, empty: default).
    pub column_width: String,
    /// List column order, in the same space as the built-in columns' `order`.
    pub column_order: i32,
    pub column_visible: bool,
    /// Shown on board cards.
    pub board_visible: bool,
}

impl From<repo::ScopedField> for ScopedCustomField {
    fn from(s: repo::ScopedField) -> Self {
        Self {
            field_id: ID(s.settings.field_id),
            field: s.field.into(),
            position: s.settings.position,
            column_width: s.settings.column_width,
            column_order: s.settings.column_order,
            column_visible: s.settings.column_visible,
            board_visible: s.settings.board_visible,
        }
    }
}

/// A task's value of a field: the slot of the field's type is set (`text`
/// for text/URL, `number` for number/currency/percent, `date` YYYY-MM-DD,
/// `checked`, `teammateId` for people, `optionIds` for selects).
#[derive(SimpleObject, Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskFieldValue {
    pub task_id: ID,
    pub field_id: ID,
    pub text: Option<String>,
    pub number: Option<f64>,
    pub date: Option<String>,
    pub checked: Option<bool>,
    pub teammate_id: Option<ID>,
    pub option_ids: Vec<ID>,
    pub updated_by: Option<ID>,
    pub updated_at: String,
}

impl From<repo::TaskFieldValue> for TaskFieldValue {
    fn from(v: repo::TaskFieldValue) -> Self {
        Self {
            task_id: ID(v.task_id),
            field_id: ID(v.field_id),
            text: v.value.text,
            number: v.value.number,
            date: v.value.date,
            checked: v.value.checked,
            teammate_id: v.value.teammate_id.map(ID),
            option_ids: v.value.option_ids.into_iter().map(ID).collect(),
            updated_by: v.updated_by.map(ID),
            updated_at: fmt_time(&v.updated_at),
        }
    }
}

/// A value to store (set only the slot of the field's type; all empty clears).
#[derive(InputObject, Clone, Default, Debug)]
#[graphql(name = "CustomFieldValueInput")]
pub struct CustomFieldValueInput {
    pub text: Option<String>,
    pub number: Option<f64>,
    /// `YYYY-MM-DD`
    pub date: Option<String>,
    pub checked: Option<bool>,
    pub teammate_id: Option<ID>,
    #[graphql(default)]
    pub option_ids: Vec<ID>,
}

impl From<CustomFieldValueInput> for m::FieldValue {
    fn from(i: CustomFieldValueInput) -> Self {
        m::FieldValue {
            text: i.text,
            number: i.number,
            date: i.date,
            checked: i.checked,
            teammate_id: i.teammate_id.map(|t| t.0),
            option_ids: i.option_ids.into_iter().map(|o| o.0).collect(),
        }
    }
}

/// A filter on a custom field. `op`: `IS_SET`, `IS_NOT_SET`, `CONTAINS`
/// (`text`), `ANY_OF` / `NONE_OF` / `ALL_OF` (`ids`: options or teammates),
/// `RANGE` (`min`/`max` numbers, `from`/`to` dates YYYY-MM-DD), `IS_CHECKED`,
/// `IS_NOT_CHECKED`.
#[derive(InputObject, Clone, Default, Debug)]
pub struct CustomFieldFilterInput {
    pub field_id: ID,
    pub op: String,
    pub text: Option<String>,
    #[graphql(default)]
    pub ids: Vec<ID>,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub from: Option<String>,
    pub to: Option<String>,
}

impl From<CustomFieldFilterInput> for m::FieldFilter {
    fn from(i: CustomFieldFilterInput) -> Self {
        m::FieldFilter {
            field_id: i.field_id.0,
            op: i.op,
            text: i.text,
            ids: i.ids.into_iter().map(|x| x.0).collect(),
            min: i.min,
            max: i.max,
            from: i.from,
            to: i.to,
        }
    }
}

/// A saved view: view type plus `config` (JSON: `completed`, `sort`,
/// `fieldSort {fieldId, desc}`, `filters` [custom field filters],
/// `groupBy` (field id), `columns` [{key, visible, width, order}],
/// `boardFields` [field ids]).
#[derive(SimpleObject, Clone)]
pub struct SavedView {
    pub id: ID,
    pub workspace_id: ID,
    /// Null for a My Tasks view.
    pub project_id: Option<ID>,
    /// The owner.
    pub teammate_id: ID,
    pub name: String,
    /// `list`, `board`, `calendar` or `timeline`.
    pub view_kind: String,
    /// Shared with everyone who can see the project (else personal).
    pub shared: bool,
    /// The project's (or the owner's My Tasks) default view.
    pub is_default: bool,
    pub config: Map,
    pub position: f64,
    pub created_at: String,
    pub updated_at: String,
}

impl From<ViewRow> for SavedView {
    fn from(v: ViewRow) -> Self {
        Self {
            id: ID(v.id),
            workspace_id: ID(v.workspace_id),
            project_id: v.project_id.map(ID),
            teammate_id: ID(v.teammate_id),
            name: v.name,
            view_kind: v.view_kind,
            shared: v.shared,
            is_default: v.is_default,
            config: Map(v.config),
            position: v.position,
            created_at: fmt_time(&v.created_at),
            updated_at: fmt_time(&v.updated_at),
        }
    }
}

/// `customFieldsChanged`: re-read the fields of the workspace / project.
#[derive(SimpleObject, Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomFieldsChange {
    pub workspace_id: ID,
    /// Set when one project's fields changed (its own fields or links).
    pub project_id: Option<ID>,
    pub field_id: Option<ID>,
}

/// `savedViewsChanged`: re-read the views of the scope.
#[derive(SimpleObject, Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedViewsChange {
    pub workspace_id: ID,
    pub project_id: Option<ID>,
    pub view_id: ID,
}
