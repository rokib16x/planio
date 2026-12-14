//! Custom fields, saved views and bulk actions in the UI.
//!
//! - [`state`]: `FieldsState` (definitions, column settings, values, views),
//!   loading per scope and the live sync (`FieldsSync`, mounted by the shell);
//! - [`editor`]: value display and editors (list cells, task detail, bulk bar);
//! - [`manage`]: the Customize drawer's field rows and the field dialog;
//! - [`filters`]: the Filter / Group menus and field sorting of list and board;
//! - [`views`]: the saved views switcher of the project and My Tasks headers;
//! - [`bulk`]: the bulk action bar of the multi-select;
//! - [`detail`]: the "Fields" section of the task detail.
//!
//! API: `crates/api/src/domains/fields`.

pub mod bulk;
pub mod detail;
pub mod editor;
pub mod filters;
pub mod graphql;
pub mod manage;
pub mod state;
pub mod timeline;
pub mod views;

pub use bulk::BulkActionBar;
pub use detail::TaskFieldsSection;
pub use editor::{FieldCell, FieldInput, FieldValueView, OptionChip, value_text};
pub use filters::{FilterMenu, GroupMenu};
pub use manage::{CustomizeFields, FieldDialog};
pub use state::{
    BulkChange, ColumnPatch, CurrentView, FieldDef, FieldSettings, FieldsState, FieldsSync,
    SavedViewRes, apply_bulk, provide_fields, scope_key, use_fields,
};
pub use timeline::{tooltip_text, use_project_fields};
pub use views::SavedViewsSwitcher;
