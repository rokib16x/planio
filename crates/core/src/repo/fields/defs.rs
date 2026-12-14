//! Field definitions, options, project fields and column settings.

use std::collections::HashMap;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::PgConnection;

use super::{FIELD_PREFIX, MAX_FIELDS_PER_WORKSPACE, MAX_OPTIONS, OPTION_PREFIX};
use crate::{
    Error, Result,
    db::Db,
    id::new_id,
    models::fields::{FieldType, NumberFormat, OPTION_COLORS},
    repo::{
        collab::roles::{Role, require_role},
        planning::{ensure_project_visible, project_access, project_write_access},
        util::ensure_member,
    },
};

/// Row of `custom_fields`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct FieldRow {
    pub id: String,
    pub workspace_id: String,
    pub project_id: Option<String>,
    pub name: String,
    pub description: String,
    pub field_type: String,
    pub number_format: String,
    pub unit: String,
    pub decimals: i16,
    pub created_by: Option<String>,
    pub archived_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Row of `custom_field_options`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct OptionRow {
    pub id: String,
    pub field_id: String,
    pub name: String,
    pub color: String,
    pub position: f64,
    pub archived: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// A field with its options (by position).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Field {
    #[serde(flatten)]
    pub row: FieldRow,
    pub options: Vec<OptionRow>,
}

impl Field {
    pub fn ty(&self) -> FieldType {
        FieldType::parse(&self.row.field_type).unwrap_or_default()
    }

    pub fn number_format(&self) -> NumberFormat {
        NumberFormat {
            format: self.row.number_format.clone(),
            unit: self.row.unit.clone(),
            decimals: self.row.decimals as i32,
        }
    }

    pub fn option(&self, id: &str) -> Option<&OptionRow> {
        self.options.iter().find(|o| o.id == id)
    }

    /// An option by name (case-insensitive, archived ones too).
    pub fn option_named(&self, name: &str) -> Option<&OptionRow> {
        let name = name.trim();
        self.options
            .iter()
            .find(|o| o.name.eq_ignore_ascii_case(name))
    }
}

/// List column and board settings of a field in a project or in My Tasks.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct ColumnSettings {
    pub field_id: String,
    pub position: f64,
    pub column_width: String,
    pub column_order: i32,
    pub column_visible: bool,
    pub board_visible: bool,
}

/// A field as a project (or My Tasks) uses it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScopedField {
    pub field: Field,
    pub settings: ColumnSettings,
}

/// Load fields (with options) by id, in the given order.
pub async fn load_fields(conn: &mut PgConnection, ids: &[String]) -> Result<Vec<Field>> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let rows: Vec<FieldRow> = sqlx::query_as("SELECT * FROM custom_fields WHERE id = ANY($1)")
        .bind(ids)
        .fetch_all(&mut *conn)
        .await?;
    let options: Vec<OptionRow> = sqlx::query_as(
        "SELECT * FROM custom_field_options WHERE field_id = ANY($1) ORDER BY position, created_at, id",
    )
    .bind(ids)
    .fetch_all(&mut *conn)
    .await?;
    let mut by_field: HashMap<String, Vec<OptionRow>> = HashMap::new();
    for o in options {
        by_field.entry(o.field_id.clone()).or_default().push(o);
    }
    let mut by_id: HashMap<String, FieldRow> =
        rows.into_iter().map(|r| (r.id.clone(), r)).collect();
    Ok(ids
        .iter()
        .filter_map(|id| by_id.remove(id))
        .map(|row| Field {
            options: by_field.remove(&row.id).unwrap_or_default(),
            row,
        })
        .collect())
}

/// One field (NotFound when it doesn't exist). No access check.
pub async fn field(db: &Db, id: &str) -> Result<Field> {
    let mut conn = db.acquire().await?;
    field_in(&mut conn, id).await
}

pub(crate) async fn field_in(conn: &mut PgConnection, id: &str) -> Result<Field> {
    load_fields(conn, &[id.to_owned()])
        .await?
        .into_iter()
        .next()
        .ok_or_else(|| Error::NotFound(format!("custom_fields {id}")))
}

/// The viewer may see the field: a member of its workspace, and for a
/// project field the project is visible to them.
pub async fn ensure_field_visible(db: &Db, viewer: &str, f: &FieldRow) -> Result<()> {
    if ensure_member(db, viewer, &f.workspace_id).await.is_err() {
        return Err(Error::NotFound(format!("custom_fields {}", f.id)));
    }
    if let Some(p) = &f.project_id {
        ensure_project_visible(db, viewer, p)
            .await
            .map_err(|_| Error::NotFound(format!("custom_fields {}", f.id)))?;
    }
    Ok(())
}

/// The viewer may change the field's definition: library fields need a
/// workspace Member (not a guest), project fields write access to the project.
pub async fn ensure_field_editable(db: &Db, viewer: &str, f: &FieldRow) -> Result<()> {
    ensure_field_visible(db, viewer, f).await?;
    match &f.project_id {
        Some(p) => {
            project_write_access(db, viewer, p).await?;
            require_role(db, viewer, &f.workspace_id, Role::Member).await?;
        }
        None => {
            require_role(db, viewer, &f.workspace_id, Role::Member).await?;
        }
    }
    Ok(())
}

/// A field the viewer may see.
pub async fn visible_field(db: &Db, viewer: &str, id: &str) -> Result<Field> {
    let f = field(db, id).await?;
    ensure_field_visible(db, viewer, &f.row).await?;
    Ok(f)
}

/// An option of a new field.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct NewOption {
    pub name: String,
    pub color: Option<String>,
}

/// `createCustomField`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct NewField {
    pub workspace_id: String,
    /// A project field (only in that project); `None`: a library field.
    pub project_id: Option<String>,
    /// Also add the new library field to this project.
    pub add_to_project_id: Option<String>,
    pub name: String,
    pub description: String,
    pub field_type: FieldType,
    pub number_format: Option<String>,
    pub unit: Option<String>,
    pub decimals: Option<i32>,
    pub options: Vec<NewOption>,
}

fn check_name(name: &str) -> Result<String> {
    let name = name.trim();
    if name.is_empty() {
        return Err(Error::Invalid("the field needs a name".into()));
    }
    if name.chars().count() > 255 {
        return Err(Error::Invalid("the name is too long".into()));
    }
    Ok(name.to_owned())
}

fn check_color(c: Option<&str>, i: usize) -> Result<String> {
    match c.map(str::trim).filter(|c| !c.is_empty()) {
        None => Ok(OPTION_COLORS[i % OPTION_COLORS.len()].to_owned()),
        Some(c) if OPTION_COLORS.contains(&c) => Ok(c.to_owned()),
        Some(c) => Err(Error::Invalid(format!(
            "unknown color {c:?} (one of {})",
            OPTION_COLORS.join(", ")
        ))),
    }
}

/// Validate number settings: `(format, unit, decimals)`.
fn check_number(
    ty: FieldType,
    format: Option<&str>,
    unit: Option<&str>,
    decimals: Option<i32>,
) -> Result<(String, String, i16)> {
    let format = format.unwrap_or("PLAIN").trim().to_ascii_uppercase();
    if !["PLAIN", "GROUPED"].contains(&format.as_str()) {
        return Err(Error::Invalid(
            "the number format is PLAIN or GROUPED".into(),
        ));
    }
    let decimals = decimals.unwrap_or(if ty == FieldType::Currency { 2 } else { 0 });
    if !(0..=6).contains(&decimals) {
        return Err(Error::Invalid("decimals must be between 0 and 6".into()));
    }
    let mut unit = unit.unwrap_or_default().trim().to_owned();
    if ty == FieldType::Currency {
        unit = if unit.is_empty() {
            "USD".into()
        } else {
            unit.to_ascii_uppercase()
        };
        if unit.len() != 3 || !unit.chars().all(|c| c.is_ascii_alphabetic()) {
            return Err(Error::Invalid(
                "the currency is a 3-letter code (USD, EUR…)".into(),
            ));
        }
    } else if !ty.is_numeric() {
        unit.clear();
    }
    if unit.chars().count() > 32 {
        return Err(Error::Invalid("the unit is too long".into()));
    }
    Ok((format, unit, decimals as i16))
}

async fn insert_option(
    conn: &mut PgConnection,
    field_id: &str,
    name: &str,
    color: &str,
) -> Result<OptionRow> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 255 {
        return Err(Error::Invalid(
            "an option needs a name (≤ 255 characters)".into(),
        ));
    }
    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM custom_field_options WHERE field_id = $1")
            .bind(field_id)
            .fetch_one(&mut *conn)
            .await?;
    if count as usize >= MAX_OPTIONS {
        return Err(Error::Invalid(format!(
            "a field has at most {MAX_OPTIONS} options"
        )));
    }
    let dup: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM custom_field_options WHERE field_id = $1 AND lower(name) = lower($2))",
    )
    .bind(field_id)
    .bind(name)
    .fetch_one(&mut *conn)
    .await?;
    if dup {
        return Err(Error::Conflict(format!(
            "the option {name:?} already exists"
        )));
    }
    Ok(sqlx::query_as(
        r#"INSERT INTO custom_field_options (id, field_id, name, color, position)
           VALUES ($1, $2, $3, $4,
                   COALESCE((SELECT max(position) FROM custom_field_options WHERE field_id = $2), 0) + 1)
           RETURNING *"#,
    )
    .bind(new_id(OPTION_PREFIX))
    .bind(field_id)
    .bind(name)
    .bind(color)
    .fetch_one(&mut *conn)
    .await?)
}

/// Link a field to a project (appended, shown as a list column).
pub(crate) async fn link_to_project(
    conn: &mut PgConnection,
    project_id: &str,
    field_id: &str,
) -> Result<()> {
    sqlx::query(
        r#"INSERT INTO project_custom_fields (project_id, field_id, position)
           VALUES ($1, $2, COALESCE((SELECT max(position) FROM project_custom_fields WHERE project_id = $1), 0) + 1)
           ON CONFLICT DO NOTHING"#,
    )
    .bind(project_id)
    .bind(field_id)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// `createCustomField`: a library field (Members) or a project field
/// (project write access), with its options.
pub async fn create_field(db: &Db, viewer: &str, n: NewField) -> Result<Field> {
    let name = check_name(&n.name)?;
    require_role(db, viewer, &n.workspace_id, Role::Member).await?;
    for p in n.project_id.iter().chain(n.add_to_project_id.iter()) {
        let ws = project_write_access(db, viewer, p).await?;
        if ws != n.workspace_id {
            return Err(Error::Forbidden);
        }
    }
    let ty = n.field_type;
    let (format, unit, decimals) = check_number(
        ty,
        n.number_format.as_deref(),
        n.unit.as_deref(),
        n.decimals,
    )?;
    if !ty.is_select() && !n.options.is_empty() {
        return Err(Error::Invalid("only select fields have options".into()));
    }
    if n.options.len() > MAX_OPTIONS {
        return Err(Error::Invalid(format!(
            "a field has at most {MAX_OPTIONS} options"
        )));
    }
    let description: String = n.description.trim().chars().take(2000).collect();
    let mut tx = db.begin().await?;
    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM custom_fields WHERE workspace_id = $1")
            .bind(&n.workspace_id)
            .fetch_one(&mut *tx)
            .await?;
    if count >= MAX_FIELDS_PER_WORKSPACE {
        return Err(Error::Invalid(format!(
            "a workspace has at most {MAX_FIELDS_PER_WORKSPACE} fields"
        )));
    }
    let id = new_id(FIELD_PREFIX);
    sqlx::query(
        r#"INSERT INTO custom_fields (id, workspace_id, project_id, name, description, field_type,
                                      number_format, unit, decimals, created_by)
           VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)"#,
    )
    .bind(&id)
    .bind(&n.workspace_id)
    .bind(&n.project_id)
    .bind(&name)
    .bind(&description)
    .bind(ty.as_str())
    .bind(&format)
    .bind(&unit)
    .bind(decimals)
    .bind(viewer)
    .execute(&mut *tx)
    .await?;
    for (i, o) in n.options.iter().enumerate() {
        let color = check_color(o.color.as_deref(), i)?;
        insert_option(&mut tx, &id, &o.name, &color).await?;
    }
    for p in n.project_id.iter().chain(n.add_to_project_id.iter()) {
        link_to_project(&mut tx, p, &id).await?;
    }
    let f = field_in(&mut tx, &id).await?;
    tx.commit().await?;
    Ok(f)
}

/// `updateCustomField` (the type can't change).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct FieldPatch {
    pub name: Option<String>,
    pub description: Option<String>,
    pub number_format: Option<String>,
    pub unit: Option<String>,
    pub decimals: Option<i32>,
    pub archived: Option<bool>,
}

pub async fn update_field(db: &Db, viewer: &str, id: &str, p: FieldPatch) -> Result<Field> {
    let f = field(db, id).await?;
    ensure_field_editable(db, viewer, &f.row).await?;
    let ty = f.ty();
    let name = match &p.name {
        Some(n) => check_name(n)?,
        None => f.row.name.clone(),
    };
    let (format, unit, decimals) = check_number(
        ty,
        Some(p.number_format.as_deref().unwrap_or(&f.row.number_format)),
        Some(p.unit.as_deref().unwrap_or(&f.row.unit)),
        Some(p.decimals.unwrap_or(f.row.decimals as i32)),
    )?;
    let description: String = p
        .description
        .as_deref()
        .unwrap_or(&f.row.description)
        .trim()
        .chars()
        .take(2000)
        .collect();
    let mut tx = db.begin().await?;
    sqlx::query(
        r#"UPDATE custom_fields SET name = $2, description = $3, number_format = $4, unit = $5,
             decimals = $6,
             archived_at = CASE WHEN $7::boolean IS NULL THEN archived_at
                                WHEN $7 THEN COALESCE(archived_at, now()) ELSE NULL END,
             updated_at = now()
           WHERE id = $1"#,
    )
    .bind(id)
    .bind(&name)
    .bind(&description)
    .bind(&format)
    .bind(&unit)
    .bind(decimals)
    .bind(p.archived)
    .execute(&mut *tx)
    .await?;
    let f = field_in(&mut tx, id).await?;
    tx.commit().await?;
    Ok(f)
}

/// `deleteCustomField`: the field and all its values (prefer archiving).
pub async fn delete_field(db: &Db, viewer: &str, id: &str) -> Result<Field> {
    let f = field(db, id).await?;
    ensure_field_editable(db, viewer, &f.row).await?;
    sqlx::query("DELETE FROM custom_fields WHERE id = $1")
        .bind(id)
        .execute(db)
        .await?;
    Ok(f)
}

/// `createCustomFieldOption`.
pub async fn add_option(
    db: &Db,
    viewer: &str,
    field_id: &str,
    name: &str,
    color: Option<&str>,
) -> Result<Field> {
    let f = field(db, field_id).await?;
    ensure_field_editable(db, viewer, &f.row).await?;
    if !f.ty().is_select() {
        return Err(Error::Invalid("only select fields have options".into()));
    }
    let color = check_color(color, f.options.len())?;
    let mut tx = db.begin().await?;
    insert_option(&mut tx, field_id, name, &color).await?;
    let f = field_in(&mut tx, field_id).await?;
    tx.commit().await?;
    Ok(f)
}

async fn option_field(db: &Db, option_id: &str) -> Result<Field> {
    let field_id: String =
        sqlx::query_scalar("SELECT field_id FROM custom_field_options WHERE id = $1")
            .bind(option_id)
            .fetch_optional(db)
            .await?
            .ok_or_else(|| Error::NotFound(format!("custom_field_options {option_id}")))?;
    field(db, &field_id).await
}

/// `updateCustomFieldOption`: rename, recolor, archive (archived options
/// keep their values but can't be picked any more).
pub async fn update_option(
    db: &Db,
    viewer: &str,
    option_id: &str,
    name: Option<&str>,
    color: Option<&str>,
    archived: Option<bool>,
) -> Result<Field> {
    let f = option_field(db, option_id).await?;
    ensure_field_editable(db, viewer, &f.row).await?;
    let cur = f
        .option(option_id)
        .cloned()
        .ok_or_else(|| Error::NotFound(format!("custom_field_options {option_id}")))?;
    let name = match name.map(str::trim) {
        Some("") => return Err(Error::Invalid("an option needs a name".into())),
        Some(n) if n.chars().count() > 255 => {
            return Err(Error::Invalid("the name is too long".into()));
        }
        Some(n) => {
            if f.options
                .iter()
                .any(|o| o.id != option_id && o.name.eq_ignore_ascii_case(n))
            {
                return Err(Error::Conflict(format!("the option {n:?} already exists")));
            }
            n.to_owned()
        }
        None => cur.name.clone(),
    };
    let color = match color {
        Some(c) => check_color(Some(c), 0)?,
        None => cur.color.clone(),
    };
    let mut tx = db.begin().await?;
    sqlx::query(
        "UPDATE custom_field_options SET name = $2, color = $3, archived = $4, updated_at = now() WHERE id = $1",
    )
    .bind(option_id)
    .bind(&name)
    .bind(&color)
    .bind(archived.unwrap_or(cur.archived))
    .execute(&mut *tx)
    .await?;
    let f = field_in(&mut tx, &f.row.id).await?;
    tx.commit().await?;
    Ok(f)
}

/// `reorderCustomFieldOptions`: the options in the order of `ids` (others
/// keep their relative order after them).
pub async fn reorder_options(
    db: &Db,
    viewer: &str,
    field_id: &str,
    ids: &[String],
) -> Result<Field> {
    let f = field(db, field_id).await?;
    ensure_field_editable(db, viewer, &f.row).await?;
    let mut order: Vec<String> = ids
        .iter()
        .filter(|i| f.option(i).is_some())
        .cloned()
        .collect();
    order.dedup();
    for o in &f.options {
        if !order.contains(&o.id) {
            order.push(o.id.clone());
        }
    }
    let mut tx = db.begin().await?;
    for (i, id) in order.iter().enumerate() {
        sqlx::query(
            "UPDATE custom_field_options SET position = $2, updated_at = now() WHERE id = $1",
        )
        .bind(id)
        .bind((i + 1) as f64)
        .execute(&mut *tx)
        .await?;
    }
    let f = field_in(&mut tx, field_id).await?;
    tx.commit().await?;
    Ok(f)
}

/// `deleteCustomFieldOption`: removes it from every task.
pub async fn delete_option(db: &Db, viewer: &str, option_id: &str) -> Result<Field> {
    let f = option_field(db, option_id).await?;
    ensure_field_editable(db, viewer, &f.row).await?;
    let mut tx = db.begin().await?;
    // Single-select values pointing at it go away (FK cascade); multi-select
    // values left without options are removed too.
    sqlx::query("DELETE FROM custom_field_options WHERE id = $1")
        .bind(option_id)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        r#"DELETE FROM task_custom_field_values v WHERE v.field_id = $1 AND v.option_id IS NULL
             AND v.text_value IS NULL AND v.number_value IS NULL AND v.date_value IS NULL
             AND v.bool_value IS NULL AND v.teammate_id IS NULL
             AND NOT EXISTS (SELECT 1 FROM task_custom_field_value_options o
                             WHERE o.task_id = v.task_id AND o.field_id = v.field_id)"#,
    )
    .bind(&f.row.id)
    .execute(&mut *tx)
    .await?;
    let f = field_in(&mut tx, &f.row.id).await?;
    tx.commit().await?;
    Ok(f)
}

// ---------------------------------------------------------------------------
// Library, project fields and columns
// ---------------------------------------------------------------------------

/// The workspace library (fields without a project), by name; archived ones
/// only with `include_archived`.
pub async fn library_fields(
    db: &Db,
    viewer: &str,
    workspace_id: &str,
    include_archived: bool,
) -> Result<Vec<Field>> {
    ensure_member(db, viewer, workspace_id).await?;
    let ids: Vec<String> = sqlx::query_scalar(
        r#"SELECT id FROM custom_fields WHERE workspace_id = $1 AND project_id IS NULL
             AND ($2 OR archived_at IS NULL) ORDER BY lower(name), id"#,
    )
    .bind(workspace_id)
    .bind(include_archived)
    .fetch_all(db)
    .await?;
    let mut conn = db.acquire().await?;
    load_fields(&mut conn, &ids).await
}

/// Every field of a workspace the viewer may see (library fields and the
/// fields of visible projects), by name. Used by search and MCP.
pub async fn workspace_fields(db: &Db, viewer: &str, workspace_id: &str) -> Result<Vec<Field>> {
    ensure_member(db, viewer, workspace_id).await?;
    let ids: Vec<String> = sqlx::query_scalar(
        r#"SELECT id FROM custom_fields WHERE workspace_id = $1
             AND (project_id IS NULL OR planio_project_visible(project_id, $2))
           ORDER BY lower(name), id"#,
    )
    .bind(workspace_id)
    .bind(viewer)
    .fetch_all(db)
    .await?;
    let mut conn = db.acquire().await?;
    load_fields(&mut conn, &ids).await
}

/// The fields of a project with their column settings, by position
/// (archived fields included; the client hides them from pickers).
pub async fn project_fields(db: &Db, viewer: &str, project_id: &str) -> Result<Vec<ScopedField>> {
    project_access(db, viewer, project_id).await?;
    project_fields_unchecked(db, project_id).await
}

pub(crate) async fn project_fields_unchecked(
    db: &Db,
    project_id: &str,
) -> Result<Vec<ScopedField>> {
    let settings: Vec<ColumnSettings> = sqlx::query_as(
        r#"SELECT field_id, position, column_width, column_order, column_visible, board_visible
           FROM project_custom_fields WHERE project_id = $1 ORDER BY position, created_at, field_id"#,
    )
    .bind(project_id)
    .fetch_all(db)
    .await?;
    let ids: Vec<String> = settings.iter().map(|s| s.field_id.clone()).collect();
    let mut conn = db.acquire().await?;
    let fields = load_fields(&mut conn, &ids).await?;
    Ok(settings
        .into_iter()
        .zip(fields)
        .map(|(settings, field)| ScopedField { field, settings })
        .collect())
}

/// `addCustomFieldToProject`: a library field of the project's workspace.
pub async fn add_to_project(
    db: &Db,
    viewer: &str,
    project_id: &str,
    field_id: &str,
) -> Result<Vec<ScopedField>> {
    let ws = project_write_access(db, viewer, project_id).await?;
    let f = visible_field(db, viewer, field_id).await?;
    if f.row.workspace_id != ws || f.row.project_id.as_deref().is_some_and(|p| p != project_id) {
        return Err(Error::Invalid(
            "only library fields of this workspace can be added".into(),
        ));
    }
    let mut conn = db.acquire().await?;
    link_to_project(&mut conn, project_id, field_id).await?;
    drop(conn);
    project_fields_unchecked(db, project_id).await
}

/// `removeCustomFieldFromProject`: library fields are unlinked (their values
/// stay on the tasks); a project's own field is deleted with its values.
pub async fn remove_from_project(
    db: &Db,
    viewer: &str,
    project_id: &str,
    field_id: &str,
) -> Result<Vec<ScopedField>> {
    project_write_access(db, viewer, project_id).await?;
    let f = visible_field(db, viewer, field_id).await?;
    if f.row.project_id.as_deref() == Some(project_id) {
        delete_field(db, viewer, field_id).await?;
    } else {
        sqlx::query("DELETE FROM project_custom_fields WHERE project_id = $1 AND field_id = $2")
            .bind(project_id)
            .bind(field_id)
            .execute(db)
            .await?;
    }
    project_fields_unchecked(db, project_id).await
}

/// Column/board settings to change (`None`: keep).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ColumnPatch {
    pub width: Option<String>,
    pub order: Option<i32>,
    pub visible: Option<bool>,
    pub board_visible: Option<bool>,
    /// Position among the project's fields (task detail order).
    pub position: Option<f64>,
}

fn check_width(w: &Option<String>) -> Result<()> {
    if let Some(w) = w
        && (w.len() > 32
            || !w
                .trim_end_matches("px")
                .chars()
                .all(|c| c.is_ascii_digit() || c == '.'))
    {
        return Err(Error::Invalid(format!("bad column width {w:?}")));
    }
    Ok(())
}

/// `updateProjectCustomField`: the field's list column / board settings in a project.
pub async fn update_project_field(
    db: &Db,
    viewer: &str,
    project_id: &str,
    field_id: &str,
    p: ColumnPatch,
) -> Result<ColumnSettings> {
    project_write_access(db, viewer, project_id).await?;
    check_width(&p.width)?;
    sqlx::query_as(
        r#"UPDATE project_custom_fields SET
             column_width = COALESCE($3, column_width),
             column_order = COALESCE($4, column_order),
             column_visible = COALESCE($5, column_visible),
             board_visible = COALESCE($6, board_visible),
             position = COALESCE($7, position)
           WHERE project_id = $1 AND field_id = $2
           RETURNING field_id, position, column_width, column_order, column_visible, board_visible"#,
    )
    .bind(project_id)
    .bind(field_id)
    .bind(&p.width)
    .bind(p.order)
    .bind(p.visible)
    .bind(p.board_visible)
    .bind(p.position)
    .fetch_optional(db)
    .await?
    .ok_or_else(|| Error::NotFound(format!("field {field_id} in project {project_id}")))
}

/// My Tasks: the library fields with the viewer's column settings (fields
/// without settings are hidden columns, after the built-in ones).
pub async fn my_tasks_fields(
    db: &Db,
    viewer: &str,
    workspace_id: &str,
) -> Result<Vec<ScopedField>> {
    let fields = library_fields(db, viewer, workspace_id, false).await?;
    let rows: Vec<ColumnSettings> = sqlx::query_as(
        r#"SELECT field_id, 0::float8 AS position, column_width, column_order, column_visible, board_visible
           FROM teammate_custom_field_columns WHERE teammate_id = $1 AND workspace_id = $2"#,
    )
    .bind(viewer)
    .bind(workspace_id)
    .fetch_all(db)
    .await?;
    Ok(fields
        .into_iter()
        .enumerate()
        .map(|(i, field)| {
            let settings = rows
                .iter()
                .find(|r| r.field_id == field.row.id)
                .cloned()
                .unwrap_or(ColumnSettings {
                    field_id: field.row.id.clone(),
                    position: i as f64,
                    column_width: String::new(),
                    column_order: 100 + i as i32,
                    column_visible: false,
                    board_visible: false,
                });
            ScopedField { field, settings }
        })
        .collect())
}

/// `updateMyTasksCustomFieldColumn`: the viewer's My Tasks column of a library field.
pub async fn update_my_tasks_column(
    db: &Db,
    viewer: &str,
    workspace_id: &str,
    field_id: &str,
    p: ColumnPatch,
) -> Result<ColumnSettings> {
    ensure_member(db, viewer, workspace_id).await?;
    check_width(&p.width)?;
    let f = visible_field(db, viewer, field_id).await?;
    if f.row.workspace_id != workspace_id || f.row.project_id.is_some() {
        return Err(Error::Invalid("My Tasks shows library fields only".into()));
    }
    Ok(sqlx::query_as(
        r#"INSERT INTO teammate_custom_field_columns
             (teammate_id, workspace_id, field_id, column_width, column_order, column_visible, board_visible)
           VALUES ($1, $2, $3, COALESCE($4, ''), COALESCE($5, 100), COALESCE($6, true), COALESCE($7, false))
           ON CONFLICT (teammate_id, field_id) DO UPDATE SET
             column_width = COALESCE($4, teammate_custom_field_columns.column_width),
             column_order = COALESCE($5, teammate_custom_field_columns.column_order),
             column_visible = COALESCE($6, teammate_custom_field_columns.column_visible),
             board_visible = COALESCE($7, teammate_custom_field_columns.board_visible)
           RETURNING field_id, 0::float8 AS position, column_width, column_order, column_visible, board_visible"#,
    )
    .bind(viewer)
    .bind(workspace_id)
    .bind(field_id)
    .bind(&p.width)
    .bind(p.order)
    .bind(p.visible)
    .bind(p.board_visible)
    .fetch_one(db)
    .await?)
}
