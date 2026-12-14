use crate::{Result, db::Db, id::Prefixed};

/// Fetch one row by id from any prefixed table.
pub async fn find<T>(db: &Db, id: &str) -> Result<T>
where
    T: Prefixed + for<'r> sqlx::FromRow<'r, sqlx::postgres::PgRow> + Send + Unpin,
{
    let sql = format!(r#"SELECT * FROM "{}" WHERE id = $1"#, T::TABLE);
    sqlx::query_as::<_, T>(sqlx::AssertSqlSafe(sql))
        .bind(id)
        .fetch_optional(db)
        .await?
        .ok_or_else(|| crate::Error::NotFound(format!("{} {id}", T::TABLE)))
}

/// Fetch every row of a (small, lookup) table, oldest first.
pub async fn all<T>(db: &Db) -> Result<Vec<T>>
where
    T: Prefixed + for<'r> sqlx::FromRow<'r, sqlx::postgres::PgRow> + Send + Unpin,
{
    let sql = format!(r#"SELECT * FROM "{}" ORDER BY created_at, id"#, T::TABLE);
    Ok(sqlx::query_as::<_, T>(sqlx::AssertSqlSafe(sql))
        .fetch_all(db)
        .await?)
}

/// Fetch rows where `column = value`, oldest first.
pub async fn by<T>(db: &Db, column: &str, value: &str) -> Result<Vec<T>>
where
    T: Prefixed + for<'r> sqlx::FromRow<'r, sqlx::postgres::PgRow> + Send + Unpin,
{
    let sql = format!(
        r#"SELECT * FROM "{}" WHERE "{column}" = $1 ORDER BY created_at, id"#,
        T::TABLE
    );
    Ok(sqlx::query_as::<_, T>(sqlx::AssertSqlSafe(sql))
        .bind(value)
        .fetch_all(db)
        .await?)
}

/// Delete a row by id.
pub async fn delete<T: Prefixed>(db: &Db, id: &str) -> Result<()> {
    let sql = format!(r#"DELETE FROM "{}" WHERE id = $1"#, T::TABLE);
    sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(id)
        .execute(db)
        .await?;
    Ok(())
}

/// Fail with `Forbidden` unless the teammate belongs to the workspace.
/// Call this for every workspace-scoped read or write.
pub async fn ensure_member(db: &Db, teammate_id: &str, workspace_id: &str) -> Result<()> {
    let ok: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM workspace_teammates WHERE teammate_id = $1 AND workspace_id = $2)",
    )
    .bind(teammate_id)
    .bind(workspace_id)
    .fetch_one(db)
    .await?;
    if ok {
        Ok(())
    } else {
        Err(crate::Error::Forbidden)
    }
}
