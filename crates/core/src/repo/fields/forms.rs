//! Intake forms → custom fields: [`install_form_hook`] registers
//! [`set_from_text`] with `integrations::forms::set_custom_field_hook`, so a
//! form answer mapped to `custom:<field id>` is stored as a typed value. An
//! answer that doesn't fit the field (unknown option, not a number, …) is
//! appended to the task description instead (`Field: answer`), so nothing is
//! lost.

use std::sync::Arc;

use serde_json::{Value, json};

use super::{defs::field_in, values::set_field_value};
use crate::{
    Result,
    db::Db,
    models::fields::{FieldType, FieldValue, valid_url},
};

/// Register the forms hook (once, at server start; later calls are no-ops).
pub fn install_form_hook() {
    crate::repo::integrations::forms::set_custom_field_hook(Arc::new(
        |db: Db, task: String, field: String, text: String, actor: String| {
            Box::pin(async move { set_from_text(&db, &task, &field, &text, &actor).await })
        },
    ));
}

/// Parse a text answer for a field (options by name, people by email or
/// name, dates YYYY-MM-DD or RFC 3339, numbers, yes/no). `None` when it
/// doesn't fit.
pub async fn value_from_text(
    conn: &mut sqlx::PgConnection,
    field: &super::Field,
    text: &str,
) -> Result<Option<FieldValue>> {
    let t = text.trim();
    let mut v = FieldValue::default();
    if t.is_empty() {
        return Ok(Some(v));
    }
    match field.ty() {
        FieldType::Text => v.text = Some(t.to_owned()),
        FieldType::Url => {
            if !valid_url(t) {
                return Ok(None);
            }
            v.text = Some(t.to_owned());
        }
        FieldType::Number | FieldType::Currency | FieldType::Percent => {
            let cleaned: String = t
                .chars()
                .filter(|c| c.is_ascii_digit() || *c == '.' || *c == '-')
                .collect();
            match cleaned.parse::<f64>() {
                Ok(n) => v.number = Some(n),
                Err(_) => return Ok(None),
            }
        }
        FieldType::Date => match crate::repo::planning::projects::parse_date(t) {
            Some(d) => v.date = Some(d.date_naive().to_string()),
            None => return Ok(None),
        },
        FieldType::Checkbox => match t.to_ascii_lowercase().as_str() {
            "true" | "yes" | "1" | "x" | "checked" | "on" => v.checked = Some(true),
            "false" | "no" | "0" | "off" => {}
            _ => return Ok(None),
        },
        FieldType::Person => {
            let id: Option<String> = sqlx::query_scalar(
                r#"SELECT t.id FROM teammates t JOIN workspace_teammates wt ON wt.teammate_id = t.id
                   WHERE wt.workspace_id = $1 AND (lower(t.email) = lower($2) OR lower(t.name) = lower($2))
                   ORDER BY t.id LIMIT 1"#,
            )
            .bind(&field.row.workspace_id)
            .bind(t)
            .fetch_optional(&mut *conn)
            .await?;
            match id {
                Some(id) => v.teammate_id = Some(id),
                None => return Ok(None),
            }
        }
        FieldType::SingleSelect | FieldType::MultiSelect => {
            for name in t.split(',').map(str::trim).filter(|n| !n.is_empty()) {
                match field.option_named(name).filter(|o| !o.archived) {
                    Some(o) => v.option_ids.push(o.id.clone()),
                    None => return Ok(None),
                }
            }
            if field.ty() == FieldType::SingleSelect && v.option_ids.len() > 1 {
                return Ok(None);
            }
        }
    }
    Ok(Some(v))
}

/// Store a text answer on a task's field, or append it to the description
/// when it doesn't fit (see the module docs).
pub async fn set_from_text(
    db: &Db,
    task_id: &str,
    field_id: &str,
    text: &str,
    actor: &str,
) -> Result<()> {
    let mut tx = db.begin().await?;
    let field = field_in(&mut tx, field_id).await?;
    let stored = match value_from_text(&mut tx, &field, text).await? {
        Some(v) => {
            let mut sp = sqlx::Connection::begin(&mut *tx).await?;
            let actor = (!actor.is_empty()).then_some(actor);
            match set_field_value(&mut sp, task_id, field_id, &v, actor).await {
                Ok(_) => {
                    sp.commit().await?;
                    true
                }
                Err(_) => {
                    sp.rollback().await?;
                    false
                }
            }
        }
        None => false,
    };
    if !stored && !text.trim().is_empty() {
        let desc: Value = sqlx::query_scalar("SELECT description FROM tasks WHERE id = $1")
            .bind(task_id)
            .fetch_one(&mut *tx)
            .await?;
        let mut content = desc["content"].as_array().cloned().unwrap_or_default();
        // Drop a single empty paragraph (the default description).
        content.retain(|p| p.get("content").is_some_and(|c| !c.is_null()));
        content.push(json!({ "type": "paragraph", "content": [
            { "type": "text", "text": format!("{}: {}", field.row.name, text.trim()) }
        ] }));
        sqlx::query("UPDATE tasks SET description = $2, updated_at = now() WHERE id = $1")
            .bind(task_id)
            .bind(json!({ "type": "doc", "content": content }))
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(())
}
