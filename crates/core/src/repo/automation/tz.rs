//! Time zones, through Postgres' zone database (no tz data in the binary):
//! local calendar dates and wall-clock times of a teammate become instants and
//! back, DST included.

use chrono::{DateTime, NaiveDate, NaiveDateTime, NaiveTime, Utc};
use sqlx::PgConnection;

use crate::{Result, db::Db, models::valid_time_zone_name};

/// Whether Postgres knows the zone name.
pub async fn is_known(db: &Db, tz: &str) -> Result<bool> {
    if !valid_time_zone_name(tz) {
        return Ok(false);
    }
    Ok(
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM pg_timezone_names WHERE name = $1)")
            .bind(tz)
            .fetch_one(db)
            .await?,
    )
}

/// A teammate's time zone (their preference, else UTC).
pub async fn of_teammate(conn: &mut PgConnection, teammate_id: &str) -> Result<String> {
    let tz: Option<String> = sqlx::query_scalar(
        r#"SELECT p.data->>'timeZone' FROM teammate_preferences p
           WHERE p.teammate_id = $1 AND EXISTS (SELECT 1 FROM pg_timezone_names z WHERE z.name = p.data->>'timeZone')"#,
    )
    .bind(teammate_id)
    .fetch_optional(&mut *conn)
    .await?
    .flatten();
    Ok(tz.filter(|t| !t.is_empty()).unwrap_or_else(|| "UTC".into()))
}

/// The wall-clock time of an instant in `tz`.
pub async fn to_local(
    conn: &mut PgConnection,
    at: DateTime<Utc>,
    tz: &str,
) -> Result<NaiveDateTime> {
    Ok(
        sqlx::query_scalar("SELECT ($1::timestamptz AT TIME ZONE $2)")
            .bind(at)
            .bind(tz)
            .fetch_one(&mut *conn)
            .await?,
    )
}

/// The instant of a wall-clock time in `tz` (a time skipped by DST resolves
/// the way Postgres does: as if before the change).
pub async fn to_utc(
    conn: &mut PgConnection,
    local: NaiveDateTime,
    tz: &str,
) -> Result<DateTime<Utc>> {
    Ok(sqlx::query_scalar("SELECT ($1::timestamp AT TIME ZONE $2)")
        .bind(local)
        .bind(tz)
        .fetch_one(&mut *conn)
        .await?)
}

/// Today in `tz`.
pub async fn today(conn: &mut PgConnection, tz: &str) -> Result<NaiveDate> {
    Ok(to_local(conn, Utc::now(), tz).await?.date())
}

/// 00:00 of `day` in `tz`.
pub async fn start_of_day(
    conn: &mut PgConnection,
    day: NaiveDate,
    tz: &str,
) -> Result<DateTime<Utc>> {
    to_utc(conn, day.and_time(NaiveTime::MIN), tz).await
}

/// 23:59:59 of `day` in `tz` (how the app stores a due date without a time).
pub async fn end_of_day(
    conn: &mut PgConnection,
    day: NaiveDate,
    tz: &str,
) -> Result<DateTime<Utc>> {
    to_utc(
        conn,
        day.and_time(NaiveTime::from_hms_opt(23, 59, 59).expect("valid time")),
        tz,
    )
    .await
}

/// Move an instant by whole days on the local calendar, keeping its local
/// time of day (09:00 stays 09:00 across a DST change).
pub async fn shift_days(
    conn: &mut PgConnection,
    at: DateTime<Utc>,
    days: i64,
    tz: &str,
) -> Result<DateTime<Utc>> {
    let local = to_local(conn, at, tz).await?;
    to_utc(conn, local + chrono::Duration::days(days), tz).await
}
