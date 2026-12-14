//! Custom fields in exports, CSV imports and duplication.
//!
//! - Exports add one column per field (CSV) or a `customFields` object per
//!   task (JSON), with values as text ([`ExportColumns`]).
//! - Imports map columns named like a field of the project (or a library
//!   field) to values ([`CsvFieldImporter`]); unknown select options are
//!   created.
//! - Duplicating a task copies its values ([`copy_values`]); duplicating a
//!   project copies its own fields (new ids), its library field links and
//!   the values of the copied tasks ([`copy_project_fields`]).

use std::collections::HashMap;

use serde_json::{Map, Value, json};
use sqlx::PgConnection;

use super::{
    FIELD_PREFIX, OPTION_PREFIX,
    defs::{Field, load_fields},
    values::TaskFieldValue,
};
use crate::{
    Result,
    db::Db,
    id::new_id,
    models::fields::{FieldType, FieldValue, OPTION_COLORS, format_number},
};

/// A raw value row: field, text, number, date, checkbox, person, option, author.
type ValueTuple = (
    String,
    Option<String>,
    Option<f64>,
    Option<chrono::NaiveDate>,
    Option<bool>,
    Option<String>,
    Option<String>,
    Option<String>,
);

/// Copy every value of task `from` to task `to`; `option_map` maps option
/// ids when the field was copied too (project duplication).
pub async fn copy_values(
    conn: &mut PgConnection,
    from: &str,
    to: &str,
    maps: Option<&FieldMaps>,
) -> Result<()> {
    let field = |f: &str| -> String {
        maps.and_then(|m| m.fields.get(f).cloned())
            .unwrap_or_else(|| f.to_owned())
    };
    let opt = |o: Option<String>| -> Option<String> {
        o.map(|o| maps.and_then(|m| m.options.get(&o).cloned()).unwrap_or(o))
    };
    let rows: Vec<ValueTuple> =
        sqlx::query_as(
            r#"SELECT field_id, text_value, number_value, date_value, bool_value, teammate_id, option_id, updated_by
               FROM task_custom_field_values WHERE task_id = $1"#,
        )
        .bind(from)
        .fetch_all(&mut *conn)
        .await?;
    for (field_id, text, number, date, checked, teammate, option, by) in rows {
        let new_field = field(&field_id);
        sqlx::query(
            r#"INSERT INTO task_custom_field_values
                 (task_id, field_id, text_value, number_value, date_value, bool_value, teammate_id, option_id, updated_by)
               VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9) ON CONFLICT DO NOTHING"#,
        )
        .bind(to)
        .bind(&new_field)
        .bind(text)
        .bind(number)
        .bind(date)
        .bind(checked)
        .bind(teammate)
        .bind(opt(option))
        .bind(by)
        .execute(&mut *conn)
        .await?;
        let options: Vec<String> = sqlx::query_scalar(
            "SELECT option_id FROM task_custom_field_value_options WHERE task_id = $1 AND field_id = $2",
        )
        .bind(from)
        .bind(&field_id)
        .fetch_all(&mut *conn)
        .await?;
        for o in options {
            sqlx::query(
                "INSERT INTO task_custom_field_value_options (task_id, field_id, option_id) VALUES ($1, $2, $3) ON CONFLICT DO NOTHING",
            )
            .bind(to)
            .bind(&new_field)
            .bind(opt(Some(o)))
            .execute(&mut *conn)
            .await?;
        }
    }
    Ok(())
}

/// Old → new ids of copied fields and options.
#[derive(Debug, Default)]
pub struct FieldMaps {
    pub fields: HashMap<String, String>,
    pub options: HashMap<String, String>,
}

/// Project duplication: copy `from`'s own fields into `to` (new ids and
/// options), link its library fields with the same settings, and copy the
/// values of the copied tasks (`tasks`: old → new task id).
pub async fn copy_project_fields(
    conn: &mut PgConnection,
    from: &str,
    to: &str,
    tasks: &[(String, String)],
    viewer: &str,
) -> Result<()> {
    let links: Vec<(String, f64, String, i32, bool, bool)> = sqlx::query_as(
        r#"SELECT field_id, position, column_width, column_order, column_visible, board_visible
           FROM project_custom_fields WHERE project_id = $1 ORDER BY position"#,
    )
    .bind(from)
    .fetch_all(&mut *conn)
    .await?;
    let ids: Vec<String> = links.iter().map(|l| l.0.clone()).collect();
    let fields = load_fields(conn, &ids).await?;
    let mut maps = FieldMaps::default();
    for f in fields
        .iter()
        .filter(|f| f.row.project_id.as_deref() == Some(from))
    {
        let id = new_id(FIELD_PREFIX);
        sqlx::query(
            r#"INSERT INTO custom_fields (id, workspace_id, project_id, name, description, field_type,
                                          number_format, unit, decimals, created_by, archived_at)
               VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)"#,
        )
        .bind(&id)
        .bind(&f.row.workspace_id)
        .bind(to)
        .bind(&f.row.name)
        .bind(&f.row.description)
        .bind(&f.row.field_type)
        .bind(&f.row.number_format)
        .bind(&f.row.unit)
        .bind(f.row.decimals)
        .bind(viewer)
        .bind(f.row.archived_at)
        .execute(&mut *conn)
        .await?;
        for o in &f.options {
            let oid = new_id(OPTION_PREFIX);
            sqlx::query(
                "INSERT INTO custom_field_options (id, field_id, name, color, position, archived) VALUES ($1, $2, $3, $4, $5, $6)",
            )
            .bind(&oid)
            .bind(&id)
            .bind(&o.name)
            .bind(&o.color)
            .bind(o.position)
            .bind(o.archived)
            .execute(&mut *conn)
            .await?;
            maps.options.insert(o.id.clone(), oid);
        }
        maps.fields.insert(f.row.id.clone(), id);
    }
    for (field_id, position, width, order, visible, board) in links {
        let target = maps.fields.get(&field_id).cloned().unwrap_or(field_id);
        sqlx::query(
            r#"INSERT INTO project_custom_fields
                 (project_id, field_id, position, column_width, column_order, column_visible, board_visible)
               VALUES ($1, $2, $3, $4, $5, $6, $7) ON CONFLICT DO NOTHING"#,
        )
        .bind(to)
        .bind(target)
        .bind(position)
        .bind(width)
        .bind(order)
        .bind(visible)
        .bind(board)
        .execute(&mut *conn)
        .await?;
    }
    for (old, new) in tasks {
        copy_values(conn, old, new, Some(&maps)).await?;
    }
    Ok(())
}

/// A value as export text: option names, the person's email, dates as
/// `YYYY-MM-DD`, checkboxes as `true`, numbers formatted.
pub fn value_text(f: &Field, v: &FieldValue, people: &HashMap<String, String>) -> String {
    let ty = f.ty();
    match ty {
        FieldType::Text | FieldType::Url => v.text.clone().unwrap_or_default(),
        FieldType::Number | FieldType::Currency | FieldType::Percent => v
            .number
            .map(|n| {
                let mut fmt = f.number_format();
                fmt.format = "PLAIN".into();
                if ty == FieldType::Number {
                    fmt.unit.clear();
                }
                match ty {
                    FieldType::Currency => format!("{:.*}", fmt.decimals.clamp(0, 6) as usize, n),
                    _ => format_number(ty, n, &fmt),
                }
            })
            .unwrap_or_default(),
        FieldType::Date => v.date.clone().unwrap_or_default(),
        FieldType::Checkbox => if v.checked == Some(true) { "true" } else { "" }.into(),
        FieldType::Person => v
            .teammate_id
            .as_ref()
            .and_then(|t| people.get(t).cloned())
            .unwrap_or_default(),
        FieldType::SingleSelect | FieldType::MultiSelect => v
            .option_ids
            .iter()
            .filter_map(|o| f.option(o).map(|o| o.name.clone()))
            .collect::<Vec<_>>()
            .join(", "),
    }
}

/// Field columns of an export.
pub struct ExportColumns {
    pub fields: Vec<Field>,
    values: HashMap<(String, String), FieldValue>,
    people: HashMap<String, String>,
}

impl ExportColumns {
    /// The header names (field names).
    pub fn header(&self) -> Vec<String> {
        self.fields.iter().map(|f| f.row.name.clone()).collect()
    }

    /// One cell per field for a task.
    pub fn cells(&self, task_id: &str) -> Vec<String> {
        self.fields
            .iter()
            .map(|f| {
                self.values
                    .get(&(task_id.to_owned(), f.row.id.clone()))
                    .map(|v| value_text(f, v, &self.people))
                    .unwrap_or_default()
            })
            .collect()
    }

    /// `{ fieldName: value }` for the JSON export (typed: numbers, booleans,
    /// lists of option names; set values only).
    pub fn json(&self, task_id: &str) -> Value {
        let mut out = Map::new();
        for f in &self.fields {
            let Some(v) = self.values.get(&(task_id.to_owned(), f.row.id.clone())) else {
                continue;
            };
            let j = match f.ty() {
                FieldType::Number | FieldType::Currency | FieldType::Percent => json!(v.number),
                FieldType::Checkbox => json!(v.checked == Some(true)),
                FieldType::MultiSelect => json!(
                    v.option_ids
                        .iter()
                        .filter_map(|o| f.option(o).map(|o| o.name.clone()))
                        .collect::<Vec<_>>()
                ),
                _ => json!(value_text(f, v, &self.people)),
            };
            out.insert(f.row.name.clone(), j);
        }
        Value::Object(out)
    }
}

async fn columns_for(
    db: &Db,
    field_ids: Vec<String>,
    values: Vec<TaskFieldValue>,
    workspace_id: &str,
) -> Result<ExportColumns> {
    let mut conn = db.acquire().await?;
    let fields = load_fields(&mut conn, &field_ids).await?;
    drop(conn);
    let people: HashMap<String, String> = sqlx::query_as::<_, (String, String)>(
        r#"SELECT t.id, t.email FROM teammates t JOIN workspace_teammates wt ON wt.teammate_id = t.id
           WHERE wt.workspace_id = $1"#,
    )
    .bind(workspace_id)
    .fetch_all(db)
    .await?
    .into_iter()
    .collect();
    Ok(ExportColumns {
        fields,
        values: values
            .into_iter()
            .map(|v| ((v.task_id, v.field_id), v.value))
            .collect(),
        people,
    })
}

/// Export columns of a project: its fields in order (the caller checked access).
pub async fn project_export_columns(
    db: &Db,
    viewer: &str,
    project_id: &str,
) -> Result<ExportColumns> {
    let ws = super::project_workspace(db, project_id).await?;
    let ids: Vec<String> = sqlx::query_scalar(
        "SELECT field_id FROM project_custom_fields WHERE project_id = $1 ORDER BY position, field_id",
    )
    .bind(project_id)
    .fetch_all(db)
    .await?;
    let values = super::values::values_for_project(db, viewer, project_id).await?;
    columns_for(db, ids, values, &ws).await
}

/// Export columns of My Tasks: the fields (visible to the viewer) its tasks
/// have values for, by name.
pub async fn my_tasks_export_columns(
    db: &Db,
    viewer: &str,
    workspace_id: &str,
) -> Result<ExportColumns> {
    let values = super::values::values_for_my_tasks(db, viewer, workspace_id).await?;
    let mut ids: Vec<String> = values.iter().map(|v| v.field_id.clone()).collect();
    ids.sort();
    ids.dedup();
    let mut cols = columns_for(db, ids, values, workspace_id).await?;
    cols.fields
        .sort_by_key(|f| (f.row.name.to_lowercase(), f.row.id.clone()));
    Ok(cols)
}

/// CSV import: the columns named like a field of the target.
pub struct CsvFieldImporter {
    columns: Vec<(usize, Field)>,
    people: Vec<(String, String, String)>,
}

impl CsvFieldImporter {
    /// Match `header` against the project's fields (or, for My Tasks, the
    /// workspace's library fields); case-insensitive names.
    pub async fn new(
        conn: &mut PgConnection,
        workspace_id: &str,
        project_id: Option<&str>,
        header: &[String],
    ) -> Result<Self> {
        let ids: Vec<String> = match project_id {
            Some(p) => sqlx::query_scalar(
                r#"SELECT pf.field_id FROM project_custom_fields pf JOIN custom_fields f ON f.id = pf.field_id
                   WHERE pf.project_id = $1 AND f.archived_at IS NULL ORDER BY pf.position"#,
            )
            .bind(p)
            .fetch_all(&mut *conn)
            .await?,
            None => sqlx::query_scalar(
                r#"SELECT id FROM custom_fields WHERE workspace_id = $1 AND project_id IS NULL
                   AND archived_at IS NULL ORDER BY lower(name)"#,
            )
            .bind(workspace_id)
            .fetch_all(&mut *conn)
            .await?,
        };
        let fields = load_fields(conn, &ids).await?;
        let mut columns = Vec::new();
        for (i, h) in header.iter().enumerate() {
            let h = h.trim();
            if let Some(f) = fields.iter().find(|f| f.row.name.eq_ignore_ascii_case(h)) {
                columns.push((i, f.clone()));
            }
        }
        let people = if columns.iter().any(|(_, f)| f.ty() == FieldType::Person) {
            sqlx::query_as(
                r#"SELECT t.id, lower(t.email), lower(t.name) FROM teammates t
                   JOIN workspace_teammates wt ON wt.teammate_id = t.id WHERE wt.workspace_id = $1"#,
            )
            .bind(workspace_id)
            .fetch_all(&mut *conn)
            .await?
        } else {
            Vec::new()
        };
        Ok(Self { columns, people })
    }

    /// The field names the import fills.
    pub fn field_names(&self) -> Vec<String> {
        self.columns
            .iter()
            .map(|(_, f)| f.row.name.clone())
            .collect()
    }

    /// Store the row's field cells on `task_id`. Cells that don't parse for
    /// their field are skipped; unknown select options are created.
    pub async fn apply(
        &mut self,
        conn: &mut PgConnection,
        task_id: &str,
        row: &[String],
        actor: &str,
    ) -> Result<()> {
        for ci in 0..self.columns.len() {
            let (col, ty) = (self.columns[ci].0, self.columns[ci].1.ty());
            let cell = row.get(col).map(|c| c.trim()).unwrap_or_default();
            if cell.is_empty() {
                continue;
            }
            let mut v = FieldValue::default();
            match ty {
                FieldType::Text | FieldType::Url => v.text = Some(cell.to_owned()),
                FieldType::Number | FieldType::Currency | FieldType::Percent => {
                    let cleaned: String = cell
                        .chars()
                        .filter(|c| c.is_ascii_digit() || *c == '.' || *c == '-')
                        .collect();
                    match cleaned.parse::<f64>() {
                        Ok(n) => v.number = Some(n),
                        Err(_) => continue,
                    }
                }
                FieldType::Date => match crate::repo::planning::projects::parse_date(cell) {
                    Some(d) => v.date = Some(d.date_naive().to_string()),
                    None => continue,
                },
                FieldType::Checkbox => {
                    if !matches!(
                        cell.to_ascii_lowercase().as_str(),
                        "true" | "yes" | "1" | "x" | "checked"
                    ) {
                        continue;
                    }
                    v.checked = Some(true);
                }
                FieldType::Person => {
                    let c = cell.to_lowercase();
                    match self.people.iter().find(|(_, e, n)| *e == c || *n == c) {
                        Some((id, _, _)) => v.teammate_id = Some(id.clone()),
                        None => continue,
                    }
                }
                FieldType::SingleSelect | FieldType::MultiSelect => {
                    let names: Vec<String> = if ty == FieldType::MultiSelect {
                        cell.split(',')
                            .map(|s| s.trim().to_owned())
                            .filter(|s| !s.is_empty())
                            .collect()
                    } else {
                        vec![cell.to_owned()]
                    };
                    for name in names {
                        let field = &mut self.columns[ci].1;
                        let id = match field.option_named(&name) {
                            Some(o) if !o.archived => o.id.clone(),
                            Some(_) => continue,
                            None => {
                                if field.options.len() >= super::MAX_OPTIONS {
                                    continue;
                                }
                                let o: super::defs::OptionRow = sqlx::query_as(
                                    r#"INSERT INTO custom_field_options (id, field_id, name, color, position)
                                       VALUES ($1, $2, $3, $4, COALESCE((SELECT max(position) FROM custom_field_options WHERE field_id = $2), 0) + 1)
                                       RETURNING *"#,
                                )
                                .bind(new_id(OPTION_PREFIX))
                                .bind(&field.row.id)
                                .bind(name.chars().take(255).collect::<String>())
                                .bind(OPTION_COLORS[field.options.len() % OPTION_COLORS.len()])
                                .fetch_one(&mut *conn)
                                .await?;
                                let id = o.id.clone();
                                field.options.push(o);
                                id
                            }
                        };
                        if !v.option_ids.contains(&id) {
                            v.option_ids.push(id);
                        }
                    }
                    if ty == FieldType::SingleSelect {
                        v.option_ids.truncate(1);
                    }
                }
            }
            let field_id = self.columns[ci].1.row.id.clone();
            // A cell that doesn't fit is skipped, not fatal for the import.
            let mut sp = sqlx::Connection::begin(&mut *conn).await?;
            match super::values::set_field_value(&mut sp, task_id, &field_id, &v, Some(actor)).await
            {
                Ok(_) => sp.commit().await?,
                Err(_) => sp.rollback().await?,
            }
        }
        Ok(())
    }
}
