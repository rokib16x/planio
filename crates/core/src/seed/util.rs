//! Helpers shared by the seed modules.
//!
//! Lookup tables are found by natural key (they may have been created by an
//! earlier sign-up). Demo rows are tracked in [`Ids`] instead, so the seed never
//! picks up a same-named row that a real user created.

use std::collections::HashMap;

use chrono::{DateTime, Duration, Utc};
use serde_json::Value;
use sqlx::PgConnection;

use crate::{Error, Result, id::Prefixed};

/// A bindable column value for [`insert`].
pub(crate) enum V {
    Str(String),
    OptStr(Option<String>),
    Bool(bool),
    Int(i32),
    Json(Value),
    Time(DateTime<Utc>),
    OptTime(Option<DateTime<Utc>>),
}

impl From<&str> for V {
    fn from(v: &str) -> Self {
        V::Str(v.to_owned())
    }
}
impl From<String> for V {
    fn from(v: String) -> Self {
        V::Str(v)
    }
}
impl From<&String> for V {
    fn from(v: &String) -> Self {
        V::Str(v.clone())
    }
}
impl From<Option<String>> for V {
    fn from(v: Option<String>) -> Self {
        V::OptStr(v)
    }
}
impl From<bool> for V {
    fn from(v: bool) -> Self {
        V::Bool(v)
    }
}
impl From<i32> for V {
    fn from(v: i32) -> Self {
        V::Int(v)
    }
}
impl From<Value> for V {
    fn from(v: Value) -> Self {
        V::Json(v)
    }
}
impl From<DateTime<Utc>> for V {
    fn from(v: DateTime<Utc>) -> Self {
        V::Time(v)
    }
}
impl From<Option<DateTime<Utc>>> for V {
    fn from(v: Option<DateTime<Utc>>) -> Self {
        V::OptTime(v)
    }
}

/// Insert one row into `T::TABLE` with a fresh prefixed id and return the id.
///
/// `created_at` / `updated_at` default to `clock_timestamp()` (not `now()`, which
/// is fixed for the whole transaction) so rows keep their insertion order when
/// the app sorts by `created_at`.
pub(crate) async fn insert<T: Prefixed>(
    conn: &mut PgConnection,
    cols: Vec<(&'static str, V)>,
) -> Result<String> {
    let id = T::new_id();
    let mut names = vec![r#""id""#.to_owned()];
    let mut values = vec!["$1".to_owned()];
    for (i, (name, _)) in cols.iter().enumerate() {
        names.push(format!(r#""{name}""#));
        values.push(format!("${}", i + 2));
    }
    for ts in ["created_at", "updated_at"] {
        if !cols.iter().any(|(n, _)| *n == ts) {
            names.push(format!(r#""{ts}""#));
            values.push("clock_timestamp()".to_owned());
        }
    }
    let sql = format!(
        r#"INSERT INTO "{}" ({}) VALUES ({})"#,
        T::TABLE,
        names.join(", "),
        values.join(", ")
    );
    let mut q = sqlx::query(sqlx::AssertSqlSafe(sql)).bind(id.clone());
    for (_, v) in cols {
        q = match v {
            V::Str(v) => q.bind(v),
            V::OptStr(v) => q.bind(v),
            V::Bool(v) => q.bind(v),
            V::Int(v) => q.bind(v),
            V::Json(v) => q.bind(v),
            V::Time(v) => q.bind(v),
            V::OptTime(v) => q.bind(v),
        };
    }
    q.execute(&mut *conn).await?;
    Ok(id)
}

/// Whether `T::TABLE` has no rows.
pub(crate) async fn is_empty<T: Prefixed>(conn: &mut PgConnection) -> Result<bool> {
    let sql = format!(r#"SELECT NOT EXISTS (SELECT 1 FROM "{}")"#, T::TABLE);
    Ok(sqlx::query_scalar::<_, bool>(sqlx::AssertSqlSafe(sql))
        .fetch_one(&mut *conn)
        .await?)
}

/// The oldest row of `T::TABLE` whose `column` equals `value` (lookup by
/// natural key: a color token, an icon name, a task column name…).
pub(crate) async fn id_by<T: Prefixed>(
    conn: &mut PgConnection,
    column: &str,
    value: &str,
) -> Result<String> {
    let sql = format!(
        r#"SELECT id FROM "{}" WHERE "{column}" = $1 ORDER BY created_at, id LIMIT 1"#,
        T::TABLE
    );
    sqlx::query_scalar::<_, String>(sqlx::AssertSqlSafe(sql))
        .bind(value)
        .fetch_optional(&mut *conn)
        .await?
        .ok_or_else(|| Error::NotFound(format!("{} where {column} = {value}", T::TABLE)))
}

/// Ids of the demo rows created so far, keyed by a natural key
/// (e.g. `("task", "Design iOS prototype")`).
#[derive(Default)]
pub(crate) struct Ids(HashMap<(&'static str, String), String>);

impl Ids {
    pub(crate) fn set(&mut self, kind: &'static str, key: impl Into<String>, id: String) {
        self.0.insert((kind, key.into()), id);
    }

    pub(crate) fn get(&self, kind: &'static str, key: &str) -> Result<String> {
        self.0
            .get(&(kind, key.to_owned()))
            .cloned()
            .ok_or_else(|| Error::Internal(format!("seed: missing {kind} {key:?}")))
    }
}

/// `now + days`.
pub(crate) fn add_date(days: i64) -> DateTime<Utc> {
    Utc::now() + Duration::days(days)
}

/// Parse a ProseMirror JSON document literal.
pub(crate) fn doc(json: &str) -> Value {
    serde_json::from_str(json).expect("seed description literals are valid JSON")
}

/// The empty ProseMirror document most demo rows use.
pub(crate) const EMPTY_DOC: &str =
    r#"{"type": "doc", "content": [{ "type": "paragraph", "content": null }]}"#;

/// Number the given task placement rows (`teammate_tasks` / `project_tasks`)
/// 1, 2, 3, … per section in the order of their tasks' creation, which is the
/// order the app showed before lists had a manual order (the insert trigger
/// would otherwise number them in insertion order).
pub(crate) async fn order_by_task_creation<T: Prefixed>(
    conn: &mut PgConnection,
    section_column: &str,
    ids: &[String],
) -> Result<()> {
    let sql = format!(
        r#"UPDATE "{table}" AS x SET position = r.n
           FROM (SELECT p.id, row_number() OVER (PARTITION BY p."{section_column}" ORDER BY t.created_at, p.id) AS n
                 FROM "{table}" p JOIN tasks t ON t.id = p.task_id WHERE p.id = ANY($1)) AS r
           WHERE r.id = x.id"#,
        table = T::TABLE
    );
    sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(ids)
        .execute(&mut *conn)
        .await?;
    Ok(())
}
