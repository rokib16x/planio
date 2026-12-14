use std::future::Future;

use sqlx::postgres::{PgPool, PgPoolOptions};

pub type Db = PgPool;

/// The migrations embedded in the binary.
pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("../../migrations");

tokio::task_local! {
    /// The teammate whose request is running (see [`with_actor`]).
    static ACTOR: String;
}

/// Run `fut` on behalf of `actor`: every connection it takes from the pool has
/// the `planio.actor` setting, which the database triggers use as the actor of
/// notifications and task history (migrations/0011_notifications.sql).
/// Connections taken outside such a scope have it cleared.
pub async fn with_actor<F: Future>(actor: String, fut: F) -> F::Output {
    ACTOR.scope(actor, fut).await
}

/// The actor of the current [`with_actor`] scope, if any.
pub fn current_actor() -> Option<String> {
    ACTOR.try_with(Clone::clone).ok()
}

async fn set_actor(conn: &mut sqlx::PgConnection) -> Result<(), sqlx::Error> {
    sqlx::query("SELECT set_config('planio.actor', $1, false)")
        .bind(current_actor().unwrap_or_default())
        .execute(conn)
        .await?;
    Ok(())
}

/// Connect to Postgres and apply pending migrations.
///
/// `DATABASE_MAX_CONNECTIONS` sets the pool size (default 20); with several
/// instances keep `instances × pool size` below Postgres' `max_connections`.
pub async fn connect(database_url: &str) -> crate::Result<Db> {
    let max = std::env::var("DATABASE_MAX_CONNECTIONS")
        .ok()
        .and_then(|v| v.parse().ok())
        .filter(|n: &u32| *n > 0)
        .unwrap_or(20);
    let pool = PgPoolOptions::new()
        .max_connections(max)
        // `planio.actor` follows the task that takes the connection.
        .after_connect(|conn, _| Box::pin(set_actor(conn)))
        .before_acquire(|conn, _| {
            Box::pin(async move {
                set_actor(conn).await?;
                Ok(true)
            })
        })
        .connect(database_url)
        .await?;
    MIGRATOR
        .run(&pool)
        .await
        .map_err(|e| crate::Error::Internal(format!("migration failed: {e}")))?;
    Ok(pool)
}

/// Embedded migrations that are not (successfully) applied to the database.
pub async fn pending_migrations(db: &Db) -> crate::Result<Vec<i64>> {
    let applied: Vec<i64> =
        sqlx::query_scalar("SELECT version FROM _sqlx_migrations WHERE success")
            .fetch_all(db)
            .await?;
    Ok(MIGRATOR
        .iter()
        .filter(|m| !m.migration_type.is_down_migration())
        .map(|m| m.version)
        .filter(|v| !applied.contains(v))
        .collect())
}
