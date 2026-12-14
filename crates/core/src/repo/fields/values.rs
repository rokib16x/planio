//! Typed custom field values of tasks.
//!
//! **For other areas** (automations, forms, importers):
//! - [`get_field_values`]`(db, task_id)` – every value of a task (no access
//!   check; check the task yourself, e.g. with `planning::ensure_task_visible`).
//! - [`set_field_value`]`(conn, task_id, field_id, &value, actor)` – validate
//!   and store (or clear, with an empty [`FieldValue`]) one value inside your
//!   own transaction; no permission check. Returns the stored value.
//! - [`set_field_value_as`]`(db, viewer, workspace_id, task_id, field_id, &value)`
//!   – the same for a signed-in teammate, with the task access checks, in its
//!   own transaction.
//!
//! Then broadcast `taskFieldValuesChanged` (see `api::domains::fields`) so open
//! views update.

use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{PgConnection, Postgres, QueryBuilder};

use super::{
    MAX_TEXT_LEN,
    defs::{Field, field_in, visible_field},
};
use crate::{
    Error, Result,
    db::Db,
    models::fields::{FieldFilter, FieldType, FieldValue, op, valid_url},
};

/// A task's value of a field.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskFieldValue {
    pub task_id: String,
    pub field_id: String,
    #[serde(flatten)]
    pub value: FieldValue,
    pub updated_by: Option<String>,
    pub updated_at: DateTime<Utc>,
}

#[derive(sqlx::FromRow)]
struct ValueRow {
    task_id: String,
    field_id: String,
    text_value: Option<String>,
    number_value: Option<f64>,
    date_value: Option<NaiveDate>,
    bool_value: Option<bool>,
    teammate_id: Option<String>,
    option_id: Option<String>,
    updated_by: Option<String>,
    updated_at: DateTime<Utc>,
    option_ids: Vec<String>,
}

impl From<ValueRow> for TaskFieldValue {
    fn from(r: ValueRow) -> Self {
        let option_ids = match r.option_id {
            Some(o) => vec![o],
            None => r.option_ids,
        };
        TaskFieldValue {
            task_id: r.task_id,
            field_id: r.field_id,
            value: FieldValue {
                text: r.text_value,
                number: r.number_value,
                date: r.date_value.map(|d| d.to_string()),
                checked: r.bool_value,
                teammate_id: r.teammate_id,
                option_ids,
            },
            updated_by: r.updated_by,
            updated_at: r.updated_at,
        }
    }
}

const SELECT_VALUES: &str = r#"SELECT v.task_id, v.field_id, v.text_value, v.number_value, v.date_value,
       v.bool_value, v.teammate_id, v.option_id, v.updated_by, v.updated_at,
       ARRAY(SELECT o.option_id FROM task_custom_field_value_options o
             JOIN custom_field_options co ON co.id = o.option_id
             WHERE o.task_id = v.task_id AND o.field_id = v.field_id
             ORDER BY co.position, co.id)::text[] AS option_ids
FROM task_custom_field_values v"#;

/// Every value of a task (no access check), by field.
pub async fn get_field_values(db: &Db, task_id: &str) -> Result<Vec<TaskFieldValue>> {
    let rows: Vec<ValueRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{SELECT_VALUES} WHERE v.task_id = $1 ORDER BY v.field_id"
    )))
    .bind(task_id)
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().map(Into::into).collect())
}

async fn value_in(
    conn: &mut PgConnection,
    task_id: &str,
    field_id: &str,
) -> Result<Option<TaskFieldValue>> {
    let row: Option<ValueRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{SELECT_VALUES} WHERE v.task_id = $1 AND v.field_id = $2"
    )))
    .bind(task_id)
    .bind(field_id)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(row.map(Into::into))
}

/// Visible values (the viewer may see the task and the field) of `where_sql`
/// (a condition on `v.task_id`, with `$1` = viewer and `$2` the argument).
async fn visible_values(
    db: &Db,
    viewer: &str,
    where_sql: &str,
    arg: impl for<'q> sqlx::Encode<'q, Postgres> + sqlx::Type<Postgres> + Send + 'static,
) -> Result<Vec<TaskFieldValue>> {
    let sql = format!(
        r#"{SELECT_VALUES} JOIN custom_fields f ON f.id = v.field_id
           WHERE ({where_sql}) AND planio_task_visible(v.task_id, $1)
             AND (f.project_id IS NULL OR planio_project_visible(f.project_id, $1))
           ORDER BY v.task_id, v.field_id"#
    );
    let rows: Vec<ValueRow> = sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(viewer)
        .bind(arg)
        .fetch_all(db)
        .await?;
    Ok(rows.into_iter().map(Into::into).collect())
}

/// The values of the given tasks the viewer may see.
pub async fn values_for_tasks(
    db: &Db,
    viewer: &str,
    task_ids: &[String],
) -> Result<Vec<TaskFieldValue>> {
    if task_ids.is_empty() {
        return Ok(Vec::new());
    }
    visible_values(db, viewer, "v.task_id = ANY($2)", task_ids.to_vec()).await
}

/// The values of a project's tasks and their subtasks (the caller checks
/// project access).
pub async fn values_for_project(
    db: &Db,
    viewer: &str,
    project_id: &str,
) -> Result<Vec<TaskFieldValue>> {
    visible_values(
        db,
        viewer,
        r#"v.task_id IN (
             WITH RECURSIVE tree(id, depth) AS (
               SELECT task_id, 0 FROM project_tasks WHERE project_id = $2
               UNION ALL
               SELECT c.id, tree.depth + 1 FROM tasks c JOIN tree ON c.task_parent_id = tree.id
               WHERE tree.depth < 12)
             SELECT id FROM tree)"#,
        project_id.to_owned(),
    )
    .await
}

/// The values of the tasks in the viewer's My Tasks of a workspace.
pub async fn values_for_my_tasks(
    db: &Db,
    viewer: &str,
    workspace_id: &str,
) -> Result<Vec<TaskFieldValue>> {
    visible_values(
        db,
        viewer,
        "v.task_id IN (SELECT task_id FROM teammate_tasks WHERE teammate_id = $1 AND workspace_id = $2)",
        workspace_id.to_owned(),
    )
    .await
}

/// The field applies to the task: same workspace, and a project field only
/// to tasks of that project (or their subtasks).
async fn check_applicable(conn: &mut PgConnection, f: &Field, task_id: &str) -> Result<()> {
    let ok: bool = sqlx::query_scalar(
        r#"WITH RECURSIVE chain(id, depth) AS (
             SELECT $1::varchar, 0
             UNION ALL
             SELECT t.task_parent_id, c.depth + 1 FROM tasks t JOIN chain c ON t.id = c.id
             WHERE t.task_parent_id IS NOT NULL AND c.depth < 32)
           SELECT CASE WHEN $3::varchar IS NOT NULL THEN
               EXISTS (SELECT 1 FROM chain c JOIN project_tasks pt ON pt.task_id = c.id WHERE pt.project_id = $3)
             ELSE
               EXISTS (SELECT 1 FROM chain c JOIN teammate_tasks tt ON tt.task_id = c.id WHERE tt.workspace_id = $2)
               OR EXISTS (SELECT 1 FROM chain c JOIN project_tasks pt ON pt.task_id = c.id
                          JOIN projects p ON p.id = pt.project_id WHERE p.workspace_id = $2)
               OR NOT EXISTS (SELECT 1 FROM chain c WHERE EXISTS (SELECT 1 FROM teammate_tasks WHERE task_id = c.id)
                                                     OR EXISTS (SELECT 1 FROM project_tasks WHERE task_id = c.id))
             END"#,
    )
    .bind(task_id)
    .bind(&f.row.workspace_id)
    .bind(&f.row.project_id)
    .fetch_one(&mut *conn)
    .await?;
    if ok {
        Ok(())
    } else {
        Err(Error::Invalid(format!(
            "the field {:?} doesn't apply to this task",
            f.row.name
        )))
    }
}

/// A value checked against the field type, ready to store.
#[derive(Debug, Default, PartialEq)]
struct Normalized {
    text: Option<String>,
    number: Option<f64>,
    date: Option<NaiveDate>,
    checked: Option<bool>,
    teammate_id: Option<String>,
    option_id: Option<String>,
    option_ids: Vec<String>,
}

async fn normalize(conn: &mut PgConnection, f: &Field, v: &FieldValue) -> Result<Normalized> {
    let ty = f.ty();
    let bad = |what: &str| {
        Error::Invalid(format!(
            "{what} doesn't fit the {} field {:?}",
            ty.label(),
            f.row.name
        ))
    };
    // Only the slot of the field's type may be set.
    let other_set = |slot: &str| -> bool {
        (slot != "text" && v.text.as_deref().is_some_and(|t| !t.trim().is_empty()))
            || (slot != "number" && v.number.is_some())
            || (slot != "date" && v.date.as_deref().is_some_and(|d| !d.is_empty()))
            || (slot != "checked" && v.checked == Some(true))
            || (slot != "teammate" && v.teammate_id.as_deref().is_some_and(|t| !t.is_empty()))
            || (slot != "options" && !v.option_ids.is_empty())
    };
    let mut n = Normalized::default();
    match ty {
        FieldType::Text | FieldType::Url => {
            if other_set("text") {
                return Err(bad("this value"));
            }
            let t = v.text.as_deref().unwrap_or_default().trim().to_owned();
            if t.chars().count() > MAX_TEXT_LEN {
                return Err(Error::Invalid("the text is too long".into()));
            }
            if ty == FieldType::Url && !valid_url(&t) {
                return Err(Error::Invalid(format!("{t:?} is not an http(s) URL")));
            }
            n.text = Some(t);
        }
        FieldType::Number | FieldType::Currency | FieldType::Percent => {
            if other_set("number") {
                return Err(bad("this value"));
            }
            let x = v.number.unwrap_or_default();
            if !x.is_finite() || x.abs() > 1e15 {
                return Err(Error::Invalid("the number is out of range".into()));
            }
            let scale = 10f64.powi(f.row.decimals as i32);
            n.number = Some((x * scale).round() / scale);
        }
        FieldType::Date => {
            if other_set("date") {
                return Err(bad("this value"));
            }
            let d = v.date.as_deref().unwrap_or_default().trim();
            n.date = Some(
                NaiveDate::parse_from_str(d, "%Y-%m-%d")
                    .map_err(|_| Error::Invalid(format!("dates are YYYY-MM-DD, got {d:?}")))?,
            );
        }
        FieldType::Checkbox => {
            if other_set("checked") {
                return Err(bad("this value"));
            }
            n.checked = Some(true);
        }
        FieldType::Person => {
            if other_set("teammate") {
                return Err(bad("this value"));
            }
            let t = v.teammate_id.clone().unwrap_or_default();
            let member: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM workspace_teammates WHERE teammate_id = $1 AND workspace_id = $2)",
            )
            .bind(&t)
            .bind(&f.row.workspace_id)
            .fetch_one(&mut *conn)
            .await?;
            if !member {
                return Err(Error::Invalid(
                    "the person must be a member of the workspace".into(),
                ));
            }
            n.teammate_id = Some(t);
        }
        FieldType::SingleSelect | FieldType::MultiSelect => {
            if other_set("options") {
                return Err(bad("this value"));
            }
            let mut ids: Vec<String> = Vec::new();
            for id in &v.option_ids {
                if !ids.contains(id) {
                    ids.push(id.clone());
                }
            }
            for id in &ids {
                match f.option(id) {
                    None => {
                        return Err(Error::Invalid(format!(
                            "{id} is not an option of {:?}",
                            f.row.name
                        )));
                    }
                    Some(o) if o.archived => {
                        return Err(Error::Invalid(format!(
                            "the option {:?} is archived",
                            o.name
                        )));
                    }
                    Some(_) => {}
                }
            }
            if ty == FieldType::SingleSelect {
                if ids.len() > 1 {
                    return Err(Error::Invalid(
                        "a single-select field takes one option".into(),
                    ));
                }
                n.option_id = ids.into_iter().next();
            } else {
                n.option_ids = ids;
            }
        }
    }
    Ok(n)
}

/// Validate and store one value in the caller's transaction (an empty value
/// clears it). No permission check: the caller checks the task. Archived
/// fields can't be set.
pub async fn set_field_value(
    conn: &mut PgConnection,
    task_id: &str,
    field_id: &str,
    value: &FieldValue,
    actor: Option<&str>,
) -> Result<Option<TaskFieldValue>> {
    let before = value_in(conn, task_id, field_id).await?;
    let after = store_value(conn, task_id, field_id, value, actor).await?;
    let (old, new) = (
        before.map(|v| v.value),
        after.as_ref().map(|v| v.value.clone()),
    );
    if old != new {
        // Task history (`task_history`, migration 0011): field `custom:<id>`,
        // values `{fieldId, name, value}` with the value as display text.
        let f = field_in(conn, field_id).await?;
        let text = |v: Option<FieldValue>| {
            v.map(|v| {
                serde_json::json!({ "fieldId": f.row.id, "name": f.row.name, "value": history_text(&f, &v) })
            })
        };
        let (o, n) = (text(old), text(new));
        crate::repo::notify::history::record(conn, task_id, &format!("custom:{field_id}"), o, n)
            .await?;
    }
    Ok(after)
}

/// A value as text for the task history (people by id; the history UI
/// resolves names).
fn history_text(f: &Field, v: &FieldValue) -> String {
    match f.ty() {
        FieldType::Text | FieldType::Url => v.text.clone().unwrap_or_default(),
        FieldType::Number | FieldType::Currency | FieldType::Percent => v
            .number
            .map(|n| crate::models::fields::format_number(f.ty(), n, &f.number_format()))
            .unwrap_or_default(),
        FieldType::Date => v.date.clone().unwrap_or_default(),
        FieldType::Checkbox => (v.checked == Some(true)).to_string(),
        FieldType::Person => v.teammate_id.clone().unwrap_or_default(),
        FieldType::SingleSelect | FieldType::MultiSelect => v
            .option_ids
            .iter()
            .filter_map(|o| f.option(o).map(|o| o.name.clone()))
            .collect::<Vec<_>>()
            .join(", "),
    }
}

async fn store_value(
    conn: &mut PgConnection,
    task_id: &str,
    field_id: &str,
    value: &FieldValue,
    actor: Option<&str>,
) -> Result<Option<TaskFieldValue>> {
    let f = field_in(conn, field_id).await?;
    let exists: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM tasks WHERE id = $1)")
        .bind(task_id)
        .fetch_one(&mut *conn)
        .await?;
    if !exists {
        return Err(Error::NotFound(format!("tasks {task_id}")));
    }
    if value.is_empty() {
        sqlx::query("DELETE FROM task_custom_field_values WHERE task_id = $1 AND field_id = $2")
            .bind(task_id)
            .bind(field_id)
            .execute(&mut *conn)
            .await?;
        return Ok(None);
    }
    if f.row.archived_at.is_some() {
        return Err(Error::Invalid(format!(
            "the field {:?} is archived",
            f.row.name
        )));
    }
    check_applicable(conn, &f, task_id).await?;
    let n = normalize(conn, &f, value).await?;
    sqlx::query(
        r#"INSERT INTO task_custom_field_values
             (task_id, field_id, text_value, number_value, date_value, bool_value, teammate_id, option_id, updated_by, updated_at)
           VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, now())
           ON CONFLICT (task_id, field_id) DO UPDATE SET
             text_value = $3, number_value = $4, date_value = $5, bool_value = $6,
             teammate_id = $7, option_id = $8, updated_by = $9, updated_at = now()"#,
    )
    .bind(task_id)
    .bind(field_id)
    .bind(&n.text)
    .bind(n.number)
    .bind(n.date)
    .bind(n.checked)
    .bind(&n.teammate_id)
    .bind(&n.option_id)
    .bind(actor)
    .execute(&mut *conn)
    .await?;
    sqlx::query("DELETE FROM task_custom_field_value_options WHERE task_id = $1 AND field_id = $2")
        .bind(task_id)
        .bind(field_id)
        .execute(&mut *conn)
        .await?;
    for o in &n.option_ids {
        sqlx::query(
            "INSERT INTO task_custom_field_value_options (task_id, field_id, option_id) VALUES ($1, $2, $3)",
        )
        .bind(task_id)
        .bind(field_id)
        .bind(o)
        .execute(&mut *conn)
        .await?;
    }
    value_in(conn, task_id, field_id).await
}

/// [`set_field_value`] for a signed-in teammate: they must be able to change
/// the task (workspace member, task visible and not read-only) and see the
/// field, which must belong to `workspace_id`.
pub async fn set_field_value_as(
    db: &Db,
    viewer: &str,
    workspace_id: &str,
    task_id: &str,
    field_id: &str,
    value: &FieldValue,
) -> Result<Option<TaskFieldValue>> {
    crate::repo::planning::task_write_access(db, viewer, task_id, workspace_id).await?;
    let f = visible_field(db, viewer, field_id).await?;
    if f.row.workspace_id != workspace_id {
        return Err(Error::NotFound(format!("custom_fields {field_id}")));
    }
    let mut tx = db.begin().await?;
    let v = set_field_value(&mut tx, task_id, field_id, value, Some(viewer)).await?;
    tx.commit().await?;
    Ok(v)
}

/// The fields shown on a task: the fields of its (visible) projects — or of
/// its parent's projects for a subtask — in project order, then any other
/// visible field it has a value for.
pub async fn task_fields(db: &Db, viewer: &str, task_id: &str) -> Result<Vec<Field>> {
    crate::repo::planning::ensure_task_visible(db, viewer, task_id).await?;
    let ids: Vec<String> = sqlx::query_scalar(
        r#"WITH RECURSIVE chain(id, depth) AS (
             SELECT $1::varchar, 0
             UNION ALL
             SELECT t.task_parent_id, c.depth + 1 FROM tasks t JOIN chain c ON t.id = c.id
             WHERE t.task_parent_id IS NOT NULL AND c.depth < 32),
           placed AS (
             SELECT pf.field_id, min(c.depth) AS depth, min(p.name) AS pname, min(pf.position) AS pos
             FROM chain c JOIN project_tasks pt ON pt.task_id = c.id
             JOIN projects p ON p.id = pt.project_id
             JOIN project_custom_fields pf ON pf.project_id = p.id
             WHERE planio_project_visible(p.id, $2)
             GROUP BY pf.field_id),
           valued AS (
             SELECT v.field_id FROM task_custom_field_values v JOIN custom_fields f ON f.id = v.field_id
             WHERE v.task_id = $1 AND (f.project_id IS NULL OR planio_project_visible(f.project_id, $2)))
           SELECT field_id FROM (
             SELECT field_id, depth, pname, pos FROM placed
             UNION ALL
             SELECT field_id, 99, '', 0 FROM valued WHERE field_id NOT IN (SELECT field_id FROM placed)) x
           ORDER BY depth, pname, pos, field_id"#,
    )
    .bind(task_id)
    .bind(viewer)
    .fetch_all(db)
    .await?;
    let mut conn = db.acquire().await?;
    super::defs::load_fields(&mut conn, &ids).await
}

/// Check filters against the fields the viewer may see (`NotFound` for
/// unknown fields) and their types.
pub async fn check_filters(db: &Db, viewer: &str, filters: &[FieldFilter]) -> Result<()> {
    for f in filters {
        let field = visible_field(db, viewer, &f.field_id).await?;
        crate::models::fields::check_filter(field.ty(), f).map_err(Error::Invalid)?;
    }
    Ok(())
}

/// Append `AND …` conditions for custom field filters on the task column
/// `task_col` (e.g. `t.id`). The caller checks them with [`check_filters`].
pub fn push_filters(qb: &mut QueryBuilder<Postgres>, task_col: &str, filters: &[FieldFilter]) {
    for f in filters {
        let value = |qb: &mut QueryBuilder<Postgres>| {
            qb.push(format!(
                "SELECT 1 FROM task_custom_field_values v WHERE v.task_id = {task_col} AND v.field_id = "
            ));
            qb.push_bind(f.field_id.clone());
        };
        let has_ids = |qb: &mut QueryBuilder<Postgres>, ids: &[String]| {
            qb.push(" AND (v.option_id = ANY(");
            qb.push_bind(ids.to_vec());
            qb.push(") OR v.teammate_id = ANY(");
            qb.push_bind(ids.to_vec());
            qb.push(") OR EXISTS (SELECT 1 FROM task_custom_field_value_options o WHERE o.task_id = v.task_id AND o.field_id = v.field_id AND o.option_id = ANY(");
            qb.push_bind(ids.to_vec());
            qb.push(")))");
        };
        match f.op.as_str() {
            op::IS_SET | op::IS_CHECKED => {
                qb.push(" AND EXISTS (");
                value(qb);
                qb.push(")");
            }
            op::IS_NOT_SET | op::IS_NOT_CHECKED => {
                qb.push(" AND NOT EXISTS (");
                value(qb);
                qb.push(")");
            }
            op::CONTAINS => {
                let t = f.text.as_deref().unwrap_or_default().trim();
                let like = format!(
                    "%{}%",
                    t.replace('\\', "\\\\")
                        .replace('%', "\\%")
                        .replace('_', "\\_")
                );
                qb.push(" AND EXISTS (");
                value(qb);
                qb.push(" AND v.text_value ILIKE ");
                qb.push_bind(like);
                qb.push(")");
            }
            op::ANY_OF => {
                qb.push(" AND EXISTS (");
                value(qb);
                has_ids(qb, &f.ids);
                qb.push(")");
            }
            op::NONE_OF => {
                qb.push(" AND NOT EXISTS (");
                value(qb);
                has_ids(qb, &f.ids);
                qb.push(")");
            }
            op::ALL_OF => {
                for id in &f.ids {
                    qb.push(" AND EXISTS (");
                    value(qb);
                    has_ids(qb, std::slice::from_ref(id));
                    qb.push(")");
                }
            }
            op::RANGE => {
                qb.push(" AND EXISTS (");
                value(qb);
                if f.from.is_some() || f.to.is_some() {
                    qb.push(" AND v.date_value IS NOT NULL");
                    if let Some(d) = f.from.as_deref().and_then(|d| d.parse::<NaiveDate>().ok()) {
                        qb.push(" AND v.date_value >= ");
                        qb.push_bind(d);
                    }
                    if let Some(d) = f.to.as_deref().and_then(|d| d.parse::<NaiveDate>().ok()) {
                        qb.push(" AND v.date_value <= ");
                        qb.push_bind(d);
                    }
                } else {
                    qb.push(" AND (v.number_value IS NOT NULL OR v.date_value IS NOT NULL)");
                    if let Some(m) = f.min {
                        qb.push(" AND v.number_value >= ");
                        qb.push_bind(m);
                    }
                    if let Some(m) = f.max {
                        qb.push(" AND v.number_value <= ");
                        qb.push_bind(m);
                    }
                }
                qb.push(")");
            }
            _ => {}
        }
    }
}
