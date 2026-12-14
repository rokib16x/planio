//! Recurring tasks.
//!
//! A series has one `task_recurrences` row attached to its newest occurrence.
//! The next occurrence copies the task (name, description, assignee, project
//! placements right after it, tags, collaborators, subtasks when asked, and
//! [`super::extensions::copy_task_extras`]) with its start / due dates moved
//! to the next date of the rule on the series' local calendar (DST-safe), and
//! the row moves on to it.
//!
//! - `ON_COMPLETE`: a trigger queues a `RECUR` event when the task is
//!   completed; the worker calls [`on_completed`].
//! - `SCHEDULE`: [`run_scheduled`] creates it at 00:00 (series time zone) of
//!   the current occurrence's due day, completed or not.
//!
//! Exactly once: the recurrence row is locked and must still point at the
//! source task, and `task_recurrence_occurrences.source_task_id` is unique.

use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{Acquire, PgConnection};

use super::{OCCURRENCE_PREFIX, Outbox, RECURRENCE_PREFIX, tz};
use crate::{
    Error, Result,
    db::Db,
    events::EventBus,
    id::{Prefixed, new_id},
    models::{
        self, ProjectTask, Task, TeammateTask,
        automation::{RepeatMode, RepeatRule},
    },
    repo::tasks::{AssignTaskResult, insert_first_feed},
};

/// A `task_recurrences` row.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Recurrence {
    pub id: String,
    pub task_id: String,
    pub workspace_id: String,
    pub created_by: String,
    pub mode: String,
    pub rule: serde_json::Value,
    pub time_zone: String,
    pub anchor_date: NaiveDate,
    pub copy_subtasks: bool,
    pub until_date: Option<NaiveDate>,
    pub max_count: Option<i32>,
    pub occurrences: i32,
    pub next_run_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl Recurrence {
    pub fn repeat_rule(&self) -> Result<RepeatRule> {
        serde_json::from_value(self.rule.clone())
            .map_err(|e| Error::Internal(format!("stored repeat rule: {e}")))
    }
}

/// `taskRecurrenceChanged` payload: the task's repeat rule now (`None` when it
/// no longer repeats).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecurrenceChange {
    pub task_id: String,
    pub recurrence: Option<Recurrence>,
}

pub const TOPIC: &str = "taskRepeatChanged";

/// What `setTaskRepeat` sets.
#[derive(Debug, Clone)]
pub struct SetRepeat {
    pub mode: RepeatMode,
    pub rule: RepeatRule,
    pub until_date: Option<NaiveDate>,
    pub max_count: Option<i32>,
    pub copy_subtasks: bool,
    /// Defaults to the viewer's time-zone preference.
    pub time_zone: Option<String>,
}

pub async fn get(db: &Db, task_id: &str) -> Result<Option<Recurrence>> {
    Ok(
        sqlx::query_as("SELECT * FROM task_recurrences WHERE task_id = $1")
            .bind(task_id)
            .fetch_optional(db)
            .await?,
    )
}

async fn task(conn: &mut PgConnection, id: &str) -> Result<Task> {
    sqlx::query_as("SELECT * FROM tasks WHERE id = $1")
        .bind(id)
        .fetch_optional(conn)
        .await?
        .ok_or_else(|| Error::NotFound(format!("tasks {id}")))
}

/// The local day a task is due (its due time when set, else its due date).
async fn due_day(conn: &mut PgConnection, t: &Task, tz_name: &str) -> Result<Option<NaiveDate>> {
    match t.due_time.or(t.due_date) {
        Some(at) => Ok(Some(tz::to_local(conn, at, tz_name).await?.date())),
        None => Ok(None),
    }
}

/// The local day of the series' current occurrence (its due day, else today).
pub async fn current_day(db: &Db, rec: &Recurrence) -> Result<NaiveDate> {
    let mut c = db.acquire().await?;
    let t = task(&mut c, &rec.task_id).await?;
    match due_day(&mut c, &t, &rec.time_zone).await? {
        Some(d) => Ok(d),
        None => tz::today(&mut c, &rec.time_zone).await,
    }
}

/// When a `SCHEDULE` series creates the occurrence after `t`.
async fn next_run_at(
    conn: &mut PgConnection,
    rec_rule: &RepeatRule,
    anchor: NaiveDate,
    t: &Task,
    tz_name: &str,
) -> Result<DateTime<Utc>> {
    let day = match due_day(conn, t, tz_name).await? {
        Some(d) => d,
        None => {
            let today = tz::today(conn, tz_name).await?;
            rec_rule.next_after(anchor, today).unwrap_or(today)
        }
    };
    tz::start_of_day(conn, day, tz_name).await
}

/// `setTaskRepeat`: create or replace the task's repeat rule. The caller
/// checks that the viewer may change the task.
pub async fn set(
    db: &Db,
    viewer: &str,
    task_id: &str,
    workspace_id: &str,
    mut input: SetRepeat,
) -> Result<(Recurrence, Outbox)> {
    input.rule.validate().map_err(Error::Invalid)?;
    if let Some(m) = input.max_count
        && !(1..=1000).contains(&m)
    {
        return Err(Error::Invalid(
            "the number of occurrences must be between 1 and 1000".into(),
        ));
    }
    let tz_name = match input.time_zone.filter(|t| !t.is_empty()) {
        Some(t) => {
            if !tz::is_known(db, &t).await? {
                return Err(Error::Invalid(format!("unknown time zone {t}")));
            }
            t
        }
        None => {
            let mut c = db.acquire().await?;
            tz::of_teammate(&mut c, viewer).await?
        }
    };
    let mut tx = db.begin().await?;
    let t = task(&mut tx, task_id).await?;
    let anchor = match due_day(&mut tx, &t, &tz_name).await? {
        Some(d) => d,
        None => tz::today(&mut tx, &tz_name).await?,
    };
    if let Some(u) = input.until_date
        && u < anchor
    {
        return Err(Error::Invalid(
            "the end date is before the task's due date".into(),
        ));
    }
    let run_at = match input.mode {
        RepeatMode::Schedule => {
            Some(next_run_at(&mut tx, &input.rule, anchor, &t, &tz_name).await?)
        }
        RepeatMode::OnComplete => None,
    };
    let rule = serde_json::to_value(&input.rule).map_err(|e| Error::Internal(e.to_string()))?;
    let rec: Recurrence = sqlx::query_as(
        r#"INSERT INTO task_recurrences
             (id, task_id, workspace_id, created_by, mode, rule, time_zone, anchor_date,
              copy_subtasks, until_date, max_count, next_run_at)
           VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)
           ON CONFLICT (task_id) DO UPDATE SET
             mode = EXCLUDED.mode, rule = EXCLUDED.rule, time_zone = EXCLUDED.time_zone,
             anchor_date = EXCLUDED.anchor_date, copy_subtasks = EXCLUDED.copy_subtasks,
             until_date = EXCLUDED.until_date, max_count = EXCLUDED.max_count,
             next_run_at = EXCLUDED.next_run_at, updated_at = now()
           RETURNING *"#,
    )
    .bind(new_id(RECURRENCE_PREFIX))
    .bind(task_id)
    .bind(workspace_id)
    .bind(viewer)
    .bind(input.mode.as_str())
    .bind(rule)
    .bind(&tz_name)
    .bind(anchor)
    .bind(input.copy_subtasks)
    .bind(input.until_date)
    .bind(input.max_count)
    .bind(run_at)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    let mut out = Outbox::default();
    out.push(
        TOPIC,
        workspace_id,
        task_id,
        &RecurrenceChange {
            task_id: task_id.to_owned(),
            recurrence: Some(rec.clone()),
        },
    );
    Ok((rec, out))
}

/// `clearTaskRepeat`. True when the task repeated.
pub async fn clear(db: &Db, task_id: &str, workspace_id: &str) -> Result<(bool, Outbox)> {
    let n = sqlx::query("DELETE FROM task_recurrences WHERE task_id = $1")
        .bind(task_id)
        .execute(db)
        .await?
        .rows_affected();
    let mut out = Outbox::default();
    if n > 0 {
        out.push(
            TOPIC,
            workspace_id,
            task_id,
            &RecurrenceChange {
                task_id: task_id.to_owned(),
                recurrence: None,
            },
        );
    }
    Ok((n > 0, out))
}

/// Ids of repeating tasks of the workspace the viewer may see (row icons).
pub async fn repeating_task_ids(db: &Db, viewer: &str, workspace_id: &str) -> Result<Vec<String>> {
    Ok(sqlx::query_scalar(
        r#"SELECT task_id FROM task_recurrences
           WHERE workspace_id = $1 AND planio_task_visible(task_id, $2) ORDER BY task_id"#,
    )
    .bind(workspace_id)
    .bind(viewer)
    .fetch_all(db)
    .await?)
}

/// The next dates of a repeat rule after the task's current due day (preview).
pub async fn preview(
    db: &Db,
    rule: &RepeatRule,
    from: NaiveDate,
    until: Option<NaiveDate>,
    max_count: Option<i32>,
    limit: usize,
) -> Result<Vec<NaiveDate>> {
    let _ = db;
    Ok(models::automation::upcoming(
        rule, from, from, until, max_count, 1, limit,
    ))
}

/// Remove the series (it ended) and say so.
async fn end_series(conn: &mut PgConnection, rec: &Recurrence, out: &mut Outbox) -> Result<()> {
    sqlx::query("DELETE FROM task_recurrences WHERE id = $1")
        .bind(&rec.id)
        .execute(&mut *conn)
        .await?;
    out.push(
        TOPIC,
        &rec.workspace_id,
        &rec.task_id,
        &RecurrenceChange {
            task_id: rec.task_id.clone(),
            recurrence: None,
        },
    );
    Ok(())
}

/// `ON_COMPLETE`: the task was completed; create its next occurrence (once).
pub async fn on_completed(
    conn: &mut PgConnection,
    task_id: &str,
    out: &mut Outbox,
) -> Result<Option<Task>> {
    let rec: Option<Recurrence> = sqlx::query_as(
        "SELECT * FROM task_recurrences WHERE task_id = $1 AND mode = 'ON_COMPLETE' FOR UPDATE",
    )
    .bind(task_id)
    .fetch_optional(&mut *conn)
    .await?;
    let Some(rec) = rec else { return Ok(None) };
    let src = task(conn, task_id).await?;
    if !src.completed {
        // Reopened before the worker got to it.
        return Ok(None);
    }
    create_occurrence(conn, &rec, &src, out).await
}

/// `SCHEDULE`: create every occurrence that is due (each in its own
/// transaction, claimed with `SKIP LOCKED`). Returns how many were created.
pub async fn run_scheduled(db: &Db, bus: &EventBus, now: DateTime<Utc>) -> Result<usize> {
    let mut created = 0;
    for _ in 0..500 {
        let mut tx = db.begin().await?;
        let rec: Option<Recurrence> = sqlx::query_as(
            r#"SELECT r.* FROM task_recurrences r
               WHERE r.mode = 'SCHEDULE' AND r.next_run_at <= $1
                 AND NOT EXISTS (SELECT 1 FROM deleted_tasks d WHERE d.task_id = r.task_id)
               ORDER BY r.next_run_at, r.id
               FOR UPDATE SKIP LOCKED LIMIT 1"#,
        )
        .bind(now)
        .fetch_optional(&mut *tx)
        .await?;
        let Some(rec) = rec else { break };
        let mut out = Outbox::default();
        let src = task(&mut tx, &rec.task_id).await?;
        let result = {
            let mut sp = (&mut *tx).begin().await?;
            match create_occurrence(&mut sp, &rec, &src, &mut out).await {
                Ok(t) => {
                    sp.commit().await?;
                    Ok(t)
                }
                Err(e) => {
                    sp.rollback().await?;
                    Err(e)
                }
            }
        };
        match result {
            Ok(Some(_)) => created += 1,
            Ok(None) => {}
            Err(e) => {
                // Don't retry a broken series every minute: retry in a day.
                tracing::warn!(recurrence = %rec.id, error = %e, "scheduled occurrence failed");
                sqlx::query(
                    "UPDATE task_recurrences SET next_run_at = $2 + interval '1 day' WHERE id = $1",
                )
                .bind(&rec.id)
                .bind(now)
                .execute(&mut *tx)
                .await?;
            }
        }
        tx.commit().await?;
        out.flush(bus);
    }
    Ok(created)
}

/// Create the occurrence after `src` (the series' current task, locked by the
/// caller through `rec`). `None` when it already exists or the series ended.
pub async fn create_occurrence(
    conn: &mut PgConnection,
    rec: &Recurrence,
    src: &Task,
    out: &mut Outbox,
) -> Result<Option<Task>> {
    let done: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM task_recurrence_occurrences WHERE source_task_id = $1)",
    )
    .bind(&src.id)
    .fetch_one(&mut *conn)
    .await?;
    if done || rec.task_id != src.id {
        return Ok(None);
    }
    let rule = rec.repeat_rule()?;
    let tz_name = rec.time_zone.as_str();
    if rec.max_count.is_some_and(|m| rec.occurrences >= m) {
        end_series(conn, rec, out).await?;
        return Ok(None);
    }
    let base = match due_day(conn, src, tz_name).await? {
        Some(d) => d,
        None => tz::today(conn, tz_name).await?,
    };
    let Some(next) = rule.next_after(rec.anchor_date, base) else {
        end_series(conn, rec, out).await?;
        return Ok(None);
    };
    if rec.until_date.is_some_and(|u| next > u) {
        end_series(conn, rec, out).await?;
        return Ok(None);
    }
    let delta = (next - base).num_days();
    let shift = async |conn: &mut PgConnection,
                       at: Option<DateTime<Utc>>|
           -> Result<Option<DateTime<Utc>>> {
        match at {
            Some(at) => Ok(Some(tz::shift_days(conn, at, delta, tz_name).await?)),
            None => Ok(None),
        }
    };
    let due_date = match src.due_date {
        Some(_) => shift(conn, src.due_date).await?,
        None => Some(tz::end_of_day(conn, next, tz_name).await?),
    };
    let due_time = shift(conn, src.due_time).await?;
    let start_date = shift(conn, src.start_date).await?;

    // The task.
    let id = Task::new_id();
    let assignee = match &src.assignee_id {
        Some(a) => {
            let member: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM workspace_teammates WHERE teammate_id = $1 AND workspace_id = $2)",
            )
            .bind(a)
            .bind(&rec.workspace_id)
            .fetch_one(&mut *conn)
            .await?;
            member.then(|| a.clone())
        }
        None => None,
    };
    let mut t: Task = sqlx::query_as(
        r#"INSERT INTO tasks (id, created_by, name, description, task_parent_id, task_priority_id,
                              assignee_id, due_date, due_time, start_date, task_kind)
           VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11) RETURNING *"#,
    )
    .bind(&id)
    .bind(&src.created_by)
    .bind(&src.name)
    .bind(&src.description)
    .bind(&src.task_parent_id)
    .bind(&src.task_priority_id)
    .bind(&assignee)
    .bind(due_date)
    .bind(due_time)
    .bind(start_date)
    .bind(&src.task_kind)
    .fetch_one(&mut *conn)
    .await?;
    insert_first_feed(conn, &id, &src.created_by).await?;
    crate::repo::planning::projects::copy_tags(conn, &src.id, &id).await?;
    let collaborators: Vec<String> = sqlx::query_scalar(
        "SELECT teammate_id FROM task_collaborators WHERE task_id = $1 ORDER BY id",
    )
    .bind(&src.id)
    .fetch_all(&mut *conn)
    .await?;
    for teammate in collaborators {
        sqlx::query(
            "INSERT INTO task_collaborators (id, task_id, teammate_id) VALUES ($1, $2, $3)",
        )
        .bind(models::TaskCollaborator::new_id())
        .bind(&id)
        .bind(teammate)
        .execute(&mut *conn)
        .await?;
    }
    super::extensions::copy_task_extras(conn, &src.id, &id).await?;

    // Subtasks (incomplete, dates moved by the same number of days).
    let mut subtasks = Vec::new();
    if rec.copy_subtasks {
        let subs: Vec<Task> = sqlx::query_as(
            "SELECT * FROM tasks WHERE task_parent_id = $1 ORDER BY position, created_at, id",
        )
        .bind(&src.id)
        .fetch_all(&mut *conn)
        .await?;
        for s in subs {
            let sid = Task::new_id();
            let (sd, st, ss) = (
                shift(conn, s.due_date).await?,
                shift(conn, s.due_time).await?,
                shift(conn, s.start_date).await?,
            );
            let row: Task = sqlx::query_as(
                r#"INSERT INTO tasks (id, created_by, name, description, task_parent_id, task_priority_id,
                                      assignee_id, due_date, due_time, start_date, task_kind)
                   VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11) RETURNING *"#,
            )
            .bind(&sid)
            .bind(&s.created_by)
            .bind(&s.name)
            .bind(&s.description)
            .bind(&id)
            .bind(&s.task_priority_id)
            .bind(&s.assignee_id)
            .bind(sd)
            .bind(st)
            .bind(ss)
            .bind(&s.task_kind)
            .fetch_one(&mut *conn)
            .await?;
            insert_first_feed(conn, &sid, &s.created_by).await?;
            crate::repo::planning::projects::copy_tags(conn, &s.id, &sid).await?;
            super::extensions::copy_task_extras(conn, &s.id, &sid).await?;
            subtasks.push(row);
        }
    }

    // Project placements, right after the source.
    let placements: Vec<ProjectTask> = sqlx::query_as(
        r#"SELECT pt.* FROM project_tasks pt JOIN projects p ON p.id = pt.project_id
           WHERE pt.task_id = $1 AND p.deleted_at IS NULL ORDER BY pt.id"#,
    )
    .bind(&src.id)
    .fetch_all(&mut *conn)
    .await?;
    let mut project_tasks = Vec::new();
    for p in placements {
        let next_pos: Option<f64> = sqlx::query_scalar(
            "SELECT MIN(position) FROM project_tasks WHERE project_task_section_id = $1 AND position > $2",
        )
        .bind(&p.project_task_section_id)
        .bind(p.position)
        .fetch_one(&mut *conn)
        .await?;
        let position = next_pos.map_or(p.position + 1.0, |n| (p.position + n) / 2.0);
        let row: ProjectTask = sqlx::query_as(
            r#"INSERT INTO project_tasks (id, project_id, project_task_section_id, task_id, position)
               VALUES ($1, $2, $3, $4, $5) RETURNING *"#,
        )
        .bind(ProjectTask::new_id())
        .bind(&p.project_id)
        .bind(&p.project_task_section_id)
        .bind(&id)
        .bind(position)
        .fetch_one(&mut *conn)
        .await?;
        project_tasks.push(row);
    }

    // My Tasks: the section the source is in, else "Recently assigned".
    let mut assigned: Option<TeammateTask> = None;
    if let Some(a) = &assignee {
        let section: Option<String> = sqlx::query_scalar(
            r#"SELECT COALESCE(
                 (SELECT teammate_task_section_id FROM teammate_tasks
                  WHERE task_id = $1 AND teammate_id = $2 AND workspace_id = $3 LIMIT 1),
                 (SELECT id FROM teammate_task_sections
                  WHERE teammate_id = $2 AND workspace_id = $3 AND assigned ORDER BY created_at, id LIMIT 1))"#,
        )
        .bind(&src.id)
        .bind(a)
        .bind(&rec.workspace_id)
        .fetch_one(&mut *conn)
        .await?;
        if let Some(section) = section {
            assigned = Some(
                sqlx::query_as(
                    r#"INSERT INTO teammate_tasks (id, task_id, teammate_id, teammate_task_section_id, workspace_id)
                       VALUES ($1, $2, $3, $4, $5) RETURNING *"#,
                )
                .bind(TeammateTask::new_id())
                .bind(&id)
                .bind(a)
                .bind(section)
                .bind(&rec.workspace_id)
                .fetch_one(&mut *conn)
                .await?,
            );
        } else {
            t = sqlx::query_as("UPDATE tasks SET assignee_id = NULL WHERE id = $1 RETURNING *")
                .bind(&id)
                .fetch_one(&mut *conn)
                .await?;
        }
    }

    // The series moves on.
    let next_run = match RepeatMode::parse(&rec.mode) {
        Some(RepeatMode::Schedule) => {
            Some(next_run_at(conn, &rule, rec.anchor_date, &t, tz_name).await?)
        }
        _ => None,
    };
    sqlx::query(
        r#"INSERT INTO task_recurrence_occurrences (id, recurrence_id, source_task_id, task_id)
           VALUES ($1, $2, $3, $4)"#,
    )
    .bind(new_id(OCCURRENCE_PREFIX))
    .bind(&rec.id)
    .bind(&src.id)
    .bind(&id)
    .execute(&mut *conn)
    .await?;
    let moved: Recurrence = sqlx::query_as(
        r#"UPDATE task_recurrences SET task_id = $2, occurrences = occurrences + 1,
                  next_run_at = $3, updated_at = now()
           WHERE id = $1 RETURNING *"#,
    )
    .bind(&rec.id)
    .bind(&id)
    .bind(next_run)
    .fetch_one(&mut *conn)
    .await?;

    // Task history of the new occurrence.
    crate::repo::notify::history::record(
        conn,
        &id,
        "recurrence",
        None,
        Some(serde_json::json!({ "from": src.id, "occurrence": moved.occurrences })),
    )
    .await?;

    // Broadcast like the create paths do.
    let ws = rec.workspace_id.as_str();
    out.push("taskUpdated", ws, "", &t);
    for s in &subtasks {
        out.push("taskUpdated", ws, "", s);
    }
    for pt in &project_tasks {
        out.push("projectTaskCreated", ws, "", pt);
    }
    if let Some(tt) = assigned {
        out.push(
            "taskAssigned",
            ws,
            "",
            &AssignTaskResult {
                task: t.clone(),
                teammate_task: tt,
            },
        );
    }
    let tags = crate::repo::social::task_tags::of_task(conn, &id).await?;
    if !tags.is_empty() {
        out.push("taskTagsUpdated", ws, &id, &tags);
    }
    out.push(
        TOPIC,
        ws,
        &src.id,
        &RecurrenceChange {
            task_id: src.id.clone(),
            recurrence: None,
        },
    );
    out.push(
        TOPIC,
        ws,
        &id,
        &RecurrenceChange {
            task_id: id.clone(),
            recurrence: Some(moved),
        },
    );
    Ok(Some(t))
}
