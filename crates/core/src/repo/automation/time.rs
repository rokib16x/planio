//! Time tracking: estimates, timers (one running per teammate) and manual
//! entries; per-task totals, My Tasks totals and the project time report.
//!
//! Privacy follows the task: callers check the viewer may see (reads) or
//! change (writes) the task; aggregate reads filter with
//! `planio_task_visible`. Teammates edit and delete only their own entries.

use chrono::{DateTime, Datelike, Duration, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use sqlx::PgConnection;

use super::{Outbox, TIME_ENTRY_PREFIX, tz};
use crate::{Error, Result, db::Db, id::new_id};

pub const TOPIC: &str = "timeTrackingChanged";
pub const TIMER_TOPIC: &str = "myTimerChanged";

/// Longest single entry (24 h).
pub const MAX_ENTRY_SECONDS: i32 = 24 * 3600;

/// A `time_entries` row.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct TimeEntry {
    pub id: String,
    pub task_id: String,
    pub teammate_id: String,
    pub workspace_id: String,
    pub entry_date: NaiveDate,
    pub duration_seconds: i32,
    pub started_at: Option<DateTime<Utc>>,
    pub running: bool,
    pub note: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Estimate and tracked time of a task (running timers not included; the
/// client adds their elapsed time).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct TaskTimeTotals {
    pub task_id: String,
    pub estimate_minutes: Option<i32>,
    pub tracked_seconds: i64,
    pub running_count: i64,
}

/// `timeTrackingChanged` payload.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TimeChange {
    pub task_id: String,
    pub totals: TaskTimeTotals,
}

/// The viewer's running timer with its task's name.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunningTimer {
    pub entry: TimeEntry,
    pub task_name: String,
}

/// `myTimerChanged` payload.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TimerChange {
    pub running: Option<RunningTimer>,
}

pub async fn totals_of(conn: &mut PgConnection, task_id: &str) -> Result<TaskTimeTotals> {
    Ok(sqlx::query_as(
        r#"SELECT $1::varchar AS task_id,
                  (SELECT minutes FROM task_time_estimates WHERE task_id = $1) AS estimate_minutes,
                  COALESCE((SELECT SUM(duration_seconds)::bigint FROM time_entries WHERE task_id = $1 AND NOT running), 0) AS tracked_seconds,
                  (SELECT COUNT(*) FROM time_entries WHERE task_id = $1 AND running) AS running_count"#,
    )
    .bind(task_id)
    .fetch_one(&mut *conn)
    .await?)
}

async fn changed(
    conn: &mut PgConnection,
    task_id: &str,
    ws: &str,
    out: &mut Outbox,
) -> Result<TaskTimeTotals> {
    let totals = totals_of(conn, task_id).await?;
    out.push(
        TOPIC,
        ws,
        task_id,
        &TimeChange {
            task_id: task_id.to_owned(),
            totals: totals.clone(),
        },
    );
    Ok(totals)
}

async fn timer_changed(conn: &mut PgConnection, viewer: &str, out: &mut Outbox) -> Result<()> {
    let running = running_in(conn, viewer).await?;
    out.push(TIMER_TOPIC, "", viewer, &TimerChange { running });
    Ok(())
}

pub async fn task_totals(db: &Db, task_id: &str) -> Result<TaskTimeTotals> {
    let mut c = db.acquire().await?;
    totals_of(&mut c, task_id).await
}

/// `setTaskEstimate` (`None` clears it).
pub async fn set_estimate(
    db: &Db,
    viewer: &str,
    task_id: &str,
    workspace_id: &str,
    minutes: Option<i32>,
) -> Result<(TaskTimeTotals, Outbox)> {
    if let Some(m) = minutes
        && !(0..=100_000).contains(&m)
    {
        return Err(Error::Invalid(
            "the estimate must be between 0 and 100000 minutes".into(),
        ));
    }
    let mut tx = db.begin().await?;
    let old: Option<i32> =
        sqlx::query_scalar("SELECT minutes FROM task_time_estimates WHERE task_id = $1")
            .bind(task_id)
            .fetch_optional(&mut *tx)
            .await?;
    if old != minutes {
        // Task history (attributed to the viewer by `planio.actor`).
        sqlx::query("SELECT set_config('planio.actor', $1, true)")
            .bind(viewer)
            .execute(&mut *tx)
            .await?;
        crate::repo::notify::history::record(
            &mut tx,
            task_id,
            "estimate",
            old.map(|m| serde_json::json!(m)),
            minutes.map(|m| serde_json::json!(m)),
        )
        .await?;
    }
    match minutes {
        Some(m) => {
            sqlx::query(
                r#"INSERT INTO task_time_estimates (task_id, minutes, updated_by) VALUES ($1, $2, $3)
                   ON CONFLICT (task_id) DO UPDATE SET minutes = EXCLUDED.minutes,
                     updated_by = EXCLUDED.updated_by, updated_at = now()"#,
            )
            .bind(task_id)
            .bind(m)
            .bind(viewer)
            .execute(&mut *tx)
            .await?;
        }
        None => {
            sqlx::query("DELETE FROM task_time_estimates WHERE task_id = $1")
                .bind(task_id)
                .execute(&mut *tx)
                .await?;
        }
    }
    let mut out = Outbox::default();
    let totals = changed(&mut tx, task_id, workspace_id, &mut out).await?;
    tx.commit().await?;
    Ok((totals, out))
}

/// Entries of a task, newest first.
pub async fn entries(db: &Db, task_id: &str) -> Result<Vec<TimeEntry>> {
    Ok(sqlx::query_as(
        "SELECT * FROM time_entries WHERE task_id = $1 ORDER BY entry_date DESC, created_at DESC, id DESC",
    )
    .bind(task_id)
    .fetch_all(db)
    .await?)
}

async fn running_in(conn: &mut PgConnection, viewer: &str) -> Result<Option<RunningTimer>> {
    let row: Option<TimeEntry> =
        sqlx::query_as("SELECT * FROM time_entries WHERE teammate_id = $1 AND running")
            .bind(viewer)
            .fetch_optional(&mut *conn)
            .await?;
    match row {
        None => Ok(None),
        Some(entry) => {
            let task_name: String = sqlx::query_scalar("SELECT name FROM tasks WHERE id = $1")
                .bind(&entry.task_id)
                .fetch_optional(&mut *conn)
                .await?
                .unwrap_or_default();
            Ok(Some(RunningTimer { entry, task_name }))
        }
    }
}

/// The viewer's running timer.
pub async fn running_timer(db: &Db, viewer: &str) -> Result<Option<RunningTimer>> {
    let mut c = db.acquire().await?;
    running_in(&mut c, viewer).await
}

async fn lock_teammate(conn: &mut PgConnection, viewer: &str) -> Result<()> {
    sqlx::query("SELECT pg_advisory_xact_lock(hashtext('planio_timer:' || $1))")
        .bind(viewer)
        .execute(&mut *conn)
        .await?;
    Ok(())
}

/// Stop the running timer (if any) inside a transaction.
async fn stop_in(
    conn: &mut PgConnection,
    viewer: &str,
    out: &mut Outbox,
) -> Result<Option<TimeEntry>> {
    let stopped: Option<TimeEntry> = sqlx::query_as(
        r#"UPDATE time_entries SET running = false,
                  duration_seconds = LEAST($2, GREATEST(0, EXTRACT(EPOCH FROM (now() - started_at))::int)),
                  updated_at = now()
           WHERE teammate_id = $1 AND running RETURNING *"#,
    )
    .bind(viewer)
    .bind(MAX_ENTRY_SECONDS)
    .fetch_optional(&mut *conn)
    .await?;
    if let Some(e) = &stopped {
        changed(conn, &e.task_id, &e.workspace_id, out).await?;
    }
    Ok(stopped)
}

/// `startTimer`: stops the viewer's running timer first.
pub async fn start_timer(
    db: &Db,
    viewer: &str,
    task_id: &str,
    workspace_id: &str,
) -> Result<(TimeEntry, Outbox)> {
    let mut tx = db.begin().await?;
    lock_teammate(&mut tx, viewer).await?;
    let mut out = Outbox::default();
    stop_in(&mut tx, viewer, &mut out).await?;
    let tz_name = tz::of_teammate(&mut tx, viewer).await?;
    let today = tz::today(&mut tx, &tz_name).await?;
    let entry: TimeEntry = sqlx::query_as(
        r#"INSERT INTO time_entries (id, task_id, teammate_id, workspace_id, entry_date, started_at, running)
           VALUES ($1, $2, $3, $4, $5, now(), true) RETURNING *"#,
    )
    .bind(new_id(TIME_ENTRY_PREFIX))
    .bind(task_id)
    .bind(viewer)
    .bind(workspace_id)
    .bind(today)
    .fetch_one(&mut *tx)
    .await?;
    changed(&mut tx, task_id, workspace_id, &mut out).await?;
    timer_changed(&mut tx, viewer, &mut out).await?;
    tx.commit().await?;
    Ok((entry, out))
}

/// `stopTimer`: the stopped entry (`None` when nothing ran).
pub async fn stop_timer(db: &Db, viewer: &str) -> Result<(Option<TimeEntry>, Outbox)> {
    let mut tx = db.begin().await?;
    lock_teammate(&mut tx, viewer).await?;
    let mut out = Outbox::default();
    let stopped = stop_in(&mut tx, viewer, &mut out).await?;
    timer_changed(&mut tx, viewer, &mut out).await?;
    tx.commit().await?;
    Ok((stopped, out))
}

fn check_entry(seconds: i32, note: &str) -> Result<()> {
    if !(1..=MAX_ENTRY_SECONDS).contains(&seconds) {
        return Err(Error::Invalid(
            "a time entry is between 1 minute and 24 hours".into(),
        ));
    }
    if note.chars().count() > 1000 {
        return Err(Error::Invalid("the note is too long".into()));
    }
    Ok(())
}

/// `logTime`: a manual entry.
pub async fn log_time(
    db: &Db,
    viewer: &str,
    task_id: &str,
    workspace_id: &str,
    date: NaiveDate,
    seconds: i32,
    note: &str,
) -> Result<(TimeEntry, Outbox)> {
    check_entry(seconds, note)?;
    let mut tx = db.begin().await?;
    let entry: TimeEntry = sqlx::query_as(
        r#"INSERT INTO time_entries (id, task_id, teammate_id, workspace_id, entry_date, duration_seconds, note)
           VALUES ($1, $2, $3, $4, $5, $6, $7) RETURNING *"#,
    )
    .bind(new_id(TIME_ENTRY_PREFIX))
    .bind(task_id)
    .bind(viewer)
    .bind(workspace_id)
    .bind(date)
    .bind(seconds)
    .bind(note.trim())
    .fetch_one(&mut *tx)
    .await?;
    let mut out = Outbox::default();
    changed(&mut tx, task_id, workspace_id, &mut out).await?;
    tx.commit().await?;
    Ok((entry, out))
}

pub async fn entry(db: &Db, id: &str) -> Result<TimeEntry> {
    sqlx::query_as("SELECT * FROM time_entries WHERE id = $1")
        .bind(id)
        .fetch_optional(db)
        .await?
        .ok_or_else(|| Error::NotFound(format!("time_entries {id}")))
}

/// `updateTimeEntry` (own, stopped entries).
pub async fn update_entry(
    db: &Db,
    viewer: &str,
    id: &str,
    date: Option<NaiveDate>,
    seconds: Option<i32>,
    note: Option<String>,
) -> Result<(TimeEntry, Outbox)> {
    let mut tx = db.begin().await?;
    let cur: TimeEntry = sqlx::query_as("SELECT * FROM time_entries WHERE id = $1 FOR UPDATE")
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| Error::NotFound(format!("time_entries {id}")))?;
    if cur.teammate_id != viewer {
        return Err(Error::Forbidden);
    }
    if cur.running {
        return Err(Error::Invalid(
            "stop the timer before editing the entry".into(),
        ));
    }
    let seconds = seconds.unwrap_or(cur.duration_seconds);
    let note = note.unwrap_or(cur.note);
    check_entry(seconds, &note)?;
    let entry: TimeEntry = sqlx::query_as(
        r#"UPDATE time_entries SET entry_date = $2, duration_seconds = $3, note = $4, updated_at = now()
           WHERE id = $1 RETURNING *"#,
    )
    .bind(id)
    .bind(date.unwrap_or(cur.entry_date))
    .bind(seconds)
    .bind(note.trim())
    .fetch_one(&mut *tx)
    .await?;
    let mut out = Outbox::default();
    changed(&mut tx, &entry.task_id, &entry.workspace_id, &mut out).await?;
    tx.commit().await?;
    Ok((entry, out))
}

/// `deleteTimeEntry` (own entries; deleting a running one stops it).
pub async fn delete_entry(db: &Db, viewer: &str, id: &str) -> Result<(TimeEntry, Outbox)> {
    let mut tx = db.begin().await?;
    let cur: TimeEntry =
        sqlx::query_as("DELETE FROM time_entries WHERE id = $1 AND teammate_id = $2 RETURNING *")
            .bind(id)
            .bind(viewer)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(|| Error::NotFound(format!("time_entries {id}")))?;
    let mut out = Outbox::default();
    changed(&mut tx, &cur.task_id, &cur.workspace_id, &mut out).await?;
    if cur.running {
        timer_changed(&mut tx, viewer, &mut out).await?;
    }
    tx.commit().await?;
    Ok((cur, out))
}

/// Totals of the workspace's tasks the viewer may see that have an estimate
/// or tracked time (list column).
pub async fn workspace_totals(
    db: &Db,
    viewer: &str,
    workspace_id: &str,
) -> Result<Vec<TaskTimeTotals>> {
    Ok(sqlx::query_as(
        r#"WITH ids AS (
             SELECT task_id FROM time_entries WHERE workspace_id = $1
             UNION
             SELECT e.task_id FROM task_time_estimates e
               WHERE EXISTS (SELECT 1 FROM project_tasks pt JOIN projects p ON p.id = pt.project_id
                             WHERE pt.task_id = e.task_id AND p.workspace_id = $1)
                  OR EXISTS (SELECT 1 FROM teammate_tasks tt WHERE tt.task_id = e.task_id AND tt.workspace_id = $1)
                  OR EXISTS (SELECT 1 FROM tasks s JOIN project_tasks pt ON pt.task_id = s.task_parent_id
                             JOIN projects p ON p.id = pt.project_id
                             WHERE s.id = e.task_id AND p.workspace_id = $1)
           )
           SELECT ids.task_id,
                  (SELECT minutes FROM task_time_estimates WHERE task_id = ids.task_id) AS estimate_minutes,
                  COALESCE((SELECT SUM(duration_seconds)::bigint FROM time_entries WHERE task_id = ids.task_id AND NOT running), 0) AS tracked_seconds,
                  (SELECT COUNT(*) FROM time_entries WHERE task_id = ids.task_id AND running) AS running_count
           FROM ids WHERE planio_task_visible(ids.task_id, $2)
           ORDER BY ids.task_id"#,
    )
    .bind(workspace_id)
    .bind(viewer)
    .fetch_all(db)
    .await?)
}

/// My Tasks totals: the viewer's incomplete assigned tasks.
#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct MyTimeTotals {
    pub estimate_minutes: i64,
    pub tracked_seconds: i64,
    /// What the viewer logged this week (Monday–Sunday, their time zone).
    pub week_seconds: i64,
}

pub async fn my_totals(db: &Db, viewer: &str, workspace_id: &str) -> Result<MyTimeTotals> {
    let mut c = db.acquire().await?;
    let tz_name = tz::of_teammate(&mut c, viewer).await?;
    let today = tz::today(&mut c, &tz_name).await?;
    let monday = today - Duration::days(today.weekday().num_days_from_monday() as i64);
    Ok(sqlx::query_as(
        r#"WITH mine AS (
             SELECT t.id FROM tasks t JOIN teammate_tasks tt ON tt.task_id = t.id
             WHERE tt.teammate_id = $1 AND tt.workspace_id = $2 AND NOT t.completed
           )
           SELECT COALESCE((SELECT SUM(minutes)::bigint FROM task_time_estimates WHERE task_id IN (SELECT id FROM mine)), 0) AS estimate_minutes,
                  COALESCE((SELECT SUM(duration_seconds)::bigint FROM time_entries WHERE task_id IN (SELECT id FROM mine) AND NOT running), 0) AS tracked_seconds,
                  COALESCE((SELECT SUM(duration_seconds)::bigint FROM time_entries
                            WHERE teammate_id = $1 AND workspace_id = $2 AND NOT running
                              AND entry_date >= $3 AND entry_date < $3 + 7), 0) AS week_seconds"#,
    )
    .bind(viewer)
    .bind(workspace_id)
    .bind(monday)
    .fetch_one(&mut *c)
    .await?)
}

/// One cell of the project time report.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct ReportRow {
    pub teammate_id: String,
    pub teammate_name: String,
    /// Monday of the week.
    pub week_start: NaiveDate,
    pub seconds: i64,
    pub entries: i64,
}

/// Tracked time on the project's tasks (and their subtasks) by person and
/// week, between `from` and `to` (inclusive).
pub async fn project_report(
    db: &Db,
    project_id: &str,
    from: NaiveDate,
    to: NaiveDate,
) -> Result<Vec<ReportRow>> {
    if to < from || (to - from).num_days() > 366 * 2 {
        return Err(Error::Invalid("pick a range of at most two years".into()));
    }
    Ok(sqlx::query_as(
        r#"WITH tasks_in AS (
             SELECT pt.task_id AS id FROM project_tasks pt WHERE pt.project_id = $1
             UNION
             SELECT s.id FROM tasks s JOIN project_tasks pt ON pt.task_id = s.task_parent_id WHERE pt.project_id = $1
           )
           SELECT e.teammate_id, tm.name AS teammate_name,
                  (e.entry_date - ((EXTRACT(ISODOW FROM e.entry_date)::int - 1)))::date AS week_start,
                  SUM(e.duration_seconds)::bigint AS seconds, COUNT(*) AS entries
           FROM time_entries e JOIN teammates tm ON tm.id = e.teammate_id
           WHERE e.task_id IN (SELECT id FROM tasks_in) AND NOT e.running
             AND e.entry_date BETWEEN $2 AND $3
           GROUP BY e.teammate_id, tm.name, week_start
           ORDER BY week_start, tm.name, e.teammate_id"#,
    )
    .bind(project_id)
    .bind(from)
    .bind(to)
    .fetch_all(db)
    .await?)
}

/// A detailed CSV of the project's entries in the range (one row per entry).
pub async fn project_report_csv(
    db: &Db,
    project_id: &str,
    from: NaiveDate,
    to: NaiveDate,
) -> Result<String> {
    use crate::repo::planning::text::csv_line;
    if to < from || (to - from).num_days() > 366 * 2 {
        return Err(Error::Invalid("pick a range of at most two years".into()));
    }
    let rows: Vec<(NaiveDate, String, String, i32, String)> = sqlx::query_as(
        r#"WITH tasks_in AS (
             SELECT pt.task_id AS id FROM project_tasks pt WHERE pt.project_id = $1
             UNION
             SELECT s.id FROM tasks s JOIN project_tasks pt ON pt.task_id = s.task_parent_id WHERE pt.project_id = $1
           )
           SELECT e.entry_date, tm.name, t.name, e.duration_seconds, e.note
           FROM time_entries e JOIN teammates tm ON tm.id = e.teammate_id JOIN tasks t ON t.id = e.task_id
           WHERE e.task_id IN (SELECT id FROM tasks_in) AND NOT e.running AND e.entry_date BETWEEN $2 AND $3
           ORDER BY e.entry_date, tm.name, t.name, e.id"#,
    )
    .bind(project_id)
    .bind(from)
    .bind(to)
    .fetch_all(db)
    .await?;
    let mut out = csv_line(&["Date", "Week", "Person", "Task", "Hours", "Minutes", "Note"]);
    for (date, person, task, secs, note) in rows {
        let monday = date - Duration::days(date.weekday().num_days_from_monday() as i64);
        out.push_str(&csv_line(&[
            date.format("%Y-%m-%d").to_string(),
            monday.format("%Y-%m-%d").to_string(),
            person,
            task,
            format!("{:.2}", secs as f64 / 3600.0),
            (secs / 60).to_string(),
            note,
        ]));
    }
    Ok(out)
}
