//! Custom fields, saved views and bulk task actions (migration `0013_fields.sql`,
//! API `domains/fields`, UI `features/fields`).
//!
//! - [`defs`]: field definitions (workspace library and project fields),
//!   select options, the fields of a project and the list/board column
//!   settings of fields (per project, and per teammate for My Tasks).
//! - [`values`]: typed values per task. **Other areas** (automations, forms,
//!   importers) read and write values through [`get_field_values`] and
//!   [`set_field_value`] / [`set_field_value_as`]; they validate the value
//!   against the field type, and `set_field_value` runs inside the caller's
//!   transaction.
//! - [`views`]: saved views (personal or shared with the project, My Tasks).
//! - [`bulk`]: batch task changes in one transaction, with per-task
//!   permission and privacy checks.
//! - [`io`]: CSV/JSON export columns, CSV import mapping, duplication.
//! - [`forms`]: intake form answers mapped to `custom:<field id>`
//!   ([`forms::install_form_hook`], called once by the server).
//!
//! Privacy: field values follow their task (`planio_task_visible`); a project's
//! fields follow the project (`planio_project_visible`). Hidden tasks,
//! projects and fields answer `NotFound`.

pub mod bulk;
pub mod defs;
pub mod forms;
pub mod io;
pub mod values;
pub mod views;

pub use defs::*;
pub use values::{
    TaskFieldValue, get_field_values, set_field_value, set_field_value_as, values_for_tasks,
};

use crate::{Error, Result, db::Db};

/// Id prefixes of the hand-written tables.
pub const FIELD_PREFIX: &str = "0FD";
pub const OPTION_PREFIX: &str = "0FO";
pub const VIEW_PREFIX: &str = "0FV";

/// Most fields a workspace (library + project fields) may have.
pub const MAX_FIELDS_PER_WORKSPACE: i64 = 500;
/// Most options a select field may have.
pub const MAX_OPTIONS: usize = 200;
/// Longest text value.
pub const MAX_TEXT_LEN: usize = 10_000;

/// The workspace of a project (NotFound when it doesn't exist).
pub(crate) async fn project_workspace(db: &Db, project_id: &str) -> Result<String> {
    sqlx::query_scalar("SELECT workspace_id FROM projects WHERE id = $1")
        .bind(project_id)
        .fetch_optional(db)
        .await?
        .ok_or_else(|| Error::NotFound(format!("projects {project_id}")))
}
