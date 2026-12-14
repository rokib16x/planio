//! Background jobs that are safe with several instances.
//!
//! [`run_exclusive`] takes a Postgres advisory lock named after the job on a
//! dedicated connection, so only one instance runs a job at a time, and skips
//! the run when another instance started it less than ~an interval ago
//! (`ops_jobs.last_started_at`), so a job runs about once per interval however
//! many instances there are. The connection is closed (not returned to the
//! pool) afterwards, which releases the lock even if the job panicked.
//!
//! ```ignore
//! jobs::run_exclusive(&db, "my_job", Duration::from_secs(3600), || async {
//!     do_work(&db).await
//! }).await?;
//! ```

use std::{future::Future, time::Duration};

use crate::{Error, Result, db::Db};

/// First key of every job's advisory lock (`pg_try_advisory_lock(int, int)`),
/// so job locks never collide with other advisory locks.
pub const LOCK_NAMESPACE: i32 = 0x504c_4a42; // "PLJB"

/// What happened to a scheduled run.
#[derive(Debug, PartialEq, Eq)]
pub enum JobOutcome<T> {
    /// This instance ran the job.
    Ran(T),
    /// Another instance is running it right now.
    Busy,
    /// Another instance ran it recently.
    NotDue,
}

/// Run `job` if no other instance is running it and it has not started within
/// 90 % of `every`. The job's result is recorded in `ops_jobs`.
pub async fn run_exclusive<T, F, Fut>(
    db: &Db,
    name: &str,
    every: Duration,
    job: F,
) -> Result<JobOutcome<T>>
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = Result<T>>,
{
    let mut conn = db.acquire().await?;
    // Never hand a connection that may hold the lock back to the pool.
    conn.close_on_drop();
    let locked: bool = sqlx::query_scalar("SELECT pg_try_advisory_lock($1, hashtext($2))")
        .bind(LOCK_NAMESPACE)
        .bind(name)
        .fetch_one(&mut *conn)
        .await?;
    if !locked {
        return Ok(JobOutcome::Busy);
    }
    let due: bool = sqlx::query_scalar(
        r#"SELECT NOT EXISTS (SELECT 1 FROM ops_jobs WHERE name = $1
             AND last_started_at > now() - make_interval(secs => $2))"#,
    )
    .bind(name)
    .bind(every.as_secs_f64() * 0.9)
    .fetch_one(&mut *conn)
    .await?;
    if !due {
        return Ok(JobOutcome::NotDue);
    }
    sqlx::query(
        r#"INSERT INTO ops_jobs (name, last_started_at, runs) VALUES ($1, now(), 1)
           ON CONFLICT (name) DO UPDATE SET last_started_at = now(), runs = ops_jobs.runs + 1"#,
    )
    .bind(name)
    .execute(&mut *conn)
    .await?;
    let result = job().await;
    let error = result.as_ref().err().map(Error::to_string);
    sqlx::query(
        "UPDATE ops_jobs SET last_finished_at = now(), last_ok = $2, last_error = $3 WHERE name = $1",
    )
    .bind(name)
    .bind(error.is_none())
    .bind(&error)
    .execute(&mut *conn)
    .await?;
    let _ = sqlx::query("SELECT pg_advisory_unlock($1, hashtext($2))")
        .bind(LOCK_NAMESPACE)
        .bind(name)
        .execute(&mut *conn)
        .await;
    result.map(JobOutcome::Ran)
}

/// The last run of each job (for `/metrics`).
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct JobStatus {
    pub name: String,
    pub last_started_at: Option<chrono::DateTime<chrono::Utc>>,
    pub last_finished_at: Option<chrono::DateTime<chrono::Utc>>,
    pub last_ok: Option<bool>,
    pub runs: i64,
}

pub async fn statuses(db: &Db) -> Result<Vec<JobStatus>> {
    Ok(sqlx::query_as(
        "SELECT name, last_started_at, last_finished_at, last_ok, runs FROM ops_jobs ORDER BY name",
    )
    .fetch_all(db)
    .await?)
}
