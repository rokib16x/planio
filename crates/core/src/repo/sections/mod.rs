//! Sections and list settings: teammate (My Tasks) and project task sections,
//! task sections, task columns, list statuses and the My Tasks tab status.
//!
//! Every operation runs in one transaction.

pub mod project_task_section;
pub mod settings;
pub mod task_trash;
pub mod teammate_task_section;

use sqlx::PgConnection;

use crate::{Error, Result, db::Db};

/// Workspace of a project (for authorization and event routing).
pub async fn project_workspace(db: &Db, project_id: &str) -> Result<String> {
    sqlx::query_scalar("SELECT workspace_id FROM projects WHERE id = $1")
        .bind(project_id)
        .fetch_optional(db)
        .await?
        .ok_or_else(|| Error::NotFound(format!("projects {project_id}")))
}

/// Map a foreign-key violation to `Invalid` (e.g. deleting a section that
/// still has tasks), anything else to the usual database error.
pub(crate) fn fk_invalid(e: sqlx::Error, what: &str) -> Error {
    match &e {
        sqlx::Error::Database(db) if db.is_foreign_key_violation() => {
            Error::Invalid(what.to_owned())
        }
        _ => e.into(),
    }
}

/// `SELECT * FROM table WHERE id = $1` inside a transaction, `NotFound` if missing.
pub(crate) async fn find_in<T>(conn: &mut PgConnection, table: &str, id: &str) -> Result<T>
where
    T: for<'r> sqlx::FromRow<'r, sqlx::postgres::PgRow> + Send + Unpin,
{
    let sql = format!(r#"SELECT * FROM "{table}" WHERE id = $1"#);
    sqlx::query_as::<_, T>(sqlx::AssertSqlSafe(sql))
        .bind(id)
        .fetch_optional(conn)
        .await?
        .ok_or_else(|| Error::NotFound(format!("{table} {id}")))
}
