//! Workload: who has how much on which day, from the start / due dates of
//! the incomplete tasks assigned to them, against a weekly capacity (tasks or
//! hours). Computed on the server per viewer: tasks hidden from the viewer
//! (private projects, the trash) are left out entirely.
//!
//! A task counts on every day from its start date to its due date (only its
//! due day without a start date). For hour capacities its estimate is spread
//! evenly over those days (weekends included when the task spans them).

use std::collections::BTreeMap;

use chrono::{Datelike, Duration, NaiveDate};
use serde::{Deserialize, Serialize};

use super::{Outbox, tz};
use crate::{
    Error, Result,
    db::Db,
    models::Task,
    repo::tasks::{AssignTaskResult, UnassignTaskResult},
};

/// Capacity of teammates without a saved one.
pub const DEFAULT_UNIT: &str = "TASKS";
pub const DEFAULT_PER_WEEK: f64 = 10.0;
/// Longest range one query covers.
pub const MAX_DAYS: i64 = 120;

pub const CAPACITY_TOPIC: &str = "workloadCapacityChanged";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Capacity {
    pub workspace_id: String,
    pub teammate_id: String,
    pub unit: String,
    pub per_week: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkloadPerson {
    pub teammate_id: String,
    pub name: String,
    pub image: String,
    pub unit: String,
    pub per_week: f64,
    /// Assigned incomplete tasks without a due date (not on the grid).
    pub unscheduled: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct WorkloadTask {
    pub task_id: String,
    pub name: String,
    pub assignee_id: String,
    pub start: Option<NaiveDate>,
    pub due: NaiveDate,
    pub estimate_minutes: Option<i32>,
    pub project_ids: Vec<String>,
}

/// One person's load on one day.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DayLoad {
    pub teammate_id: String,
    pub date: NaiveDate,
    pub tasks: i64,
    pub minutes: f64,
}

/// One person's load in one week (Monday start).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WeekLoad {
    pub teammate_id: String,
    pub week_start: NaiveDate,
    /// Distinct tasks active in the week.
    pub tasks: i64,
    pub minutes: f64,
    pub overloaded: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Workload {
    pub from: NaiveDate,
    pub to: NaiveDate,
    pub people: Vec<WorkloadPerson>,
    pub tasks: Vec<WorkloadTask>,
    pub days: Vec<DayLoad>,
    pub weeks: Vec<WeekLoad>,
}

/// What to show.
#[derive(Debug, Clone, Default)]
pub struct WorkloadFilter {
    pub project_ids: Vec<String>,
    pub teammate_ids: Vec<String>,
}

fn monday(d: NaiveDate) -> NaiveDate {
    d - Duration::days(d.weekday().num_days_from_monday() as i64)
}

/// Whether a week's load exceeds the capacity.
pub fn overloaded(unit: &str, per_week: f64, tasks: i64, minutes: f64) -> bool {
    if unit == "HOURS" {
        minutes / 60.0 > per_week + 1e-9
    } else {
        (tasks as f64) > per_week + 1e-9
    }
}

/// Spread tasks over days and weeks (pure; see the module docs).
pub fn aggregate(
    people: &[WorkloadPerson],
    tasks: &[WorkloadTask],
    from: NaiveDate,
    to: NaiveDate,
) -> (Vec<DayLoad>, Vec<WeekLoad>) {
    let mut days: BTreeMap<(String, NaiveDate), (i64, f64)> = BTreeMap::new();
    let mut weeks: BTreeMap<(String, NaiveDate), (std::collections::BTreeSet<String>, f64)> =
        BTreeMap::new();
    for t in tasks {
        let start = t.start.filter(|s| *s <= t.due).unwrap_or(t.due);
        let span = (t.due - start).num_days() + 1;
        let per_day = t.estimate_minutes.unwrap_or(0) as f64 / span as f64;
        let mut d = start.max(from);
        let end = t.due.min(to);
        while d <= end {
            let e = days.entry((t.assignee_id.clone(), d)).or_default();
            e.0 += 1;
            e.1 += per_day;
            let w = weeks.entry((t.assignee_id.clone(), monday(d))).or_default();
            w.0.insert(t.task_id.clone());
            w.1 += per_day;
            d += Duration::days(1);
        }
    }
    let cap = |id: &str| {
        people
            .iter()
            .find(|p| p.teammate_id == id)
            .map(|p| (p.unit.clone(), p.per_week))
            .unwrap_or((DEFAULT_UNIT.into(), DEFAULT_PER_WEEK))
    };
    let days = days
        .into_iter()
        .map(|((teammate_id, date), (tasks, minutes))| DayLoad {
            teammate_id,
            date,
            tasks,
            minutes,
        })
        .collect();
    let weeks = weeks
        .into_iter()
        .map(|((teammate_id, week_start), (set, minutes))| {
            let (unit, per_week) = cap(&teammate_id);
            let tasks = set.len() as i64;
            WeekLoad {
                overloaded: overloaded(&unit, per_week, tasks, minutes),
                teammate_id,
                week_start,
                tasks,
                minutes,
            }
        })
        .collect();
    (days, weeks)
}

/// The workload grid of a workspace between `from` and `to` (local dates of
/// the viewer's time zone).
pub async fn workload(
    db: &Db,
    viewer: &str,
    workspace_id: &str,
    from: NaiveDate,
    to: NaiveDate,
    filter: WorkloadFilter,
) -> Result<Workload> {
    if to < from || (to - from).num_days() > MAX_DAYS {
        return Err(Error::Invalid(format!(
            "pick a range of at most {MAX_DAYS} days"
        )));
    }
    let mut c = db.acquire().await?;
    let tz_name = tz::of_teammate(&mut c, viewer).await?;
    let mut people: Vec<WorkloadPerson> = sqlx::query_as::<_, (String, String, String, Option<String>, Option<f64>)>(
        r#"SELECT t.id, t.name, t.image, c.unit, c.per_week
           FROM workspace_teammates wt JOIN teammates t ON t.id = wt.teammate_id
           LEFT JOIN workload_capacities c ON c.workspace_id = wt.workspace_id AND c.teammate_id = t.id
           WHERE wt.workspace_id = $1 AND (cardinality($2::varchar[]) = 0 OR t.id = ANY($2))
           ORDER BY lower(t.name), t.id"#,
    )
    .bind(workspace_id)
    .bind(&filter.teammate_ids)
    .fetch_all(&mut *c)
    .await?
    .into_iter()
    .map(|(id, name, image, unit, per_week)| WorkloadPerson {
        teammate_id: id,
        name,
        image,
        unit: unit.unwrap_or_else(|| DEFAULT_UNIT.into()),
        per_week: per_week.unwrap_or(DEFAULT_PER_WEEK),
        unscheduled: 0,
    })
    .collect();
    let ids: Vec<String> = people.iter().map(|p| p.teammate_id.clone()).collect();
    // Tasks of the workspace: in its projects (directly or as a subtask) or in My Tasks.
    let base = r#"
        FROM tasks t
        WHERE t.assignee_id = ANY($1) AND NOT t.completed
          AND (EXISTS (SELECT 1 FROM teammate_tasks tt WHERE tt.task_id = t.id AND tt.workspace_id = $2)
               OR EXISTS (SELECT 1 FROM project_tasks pt JOIN projects p ON p.id = pt.project_id
                          WHERE pt.task_id IN (t.id, t.task_parent_id) AND p.workspace_id = $2))
          AND NOT EXISTS (SELECT 1 FROM deleted_tasks d WHERE d.task_id = t.id)
          AND planio_task_visible(t.id, $3)
          AND (cardinality($4::varchar[]) = 0 OR EXISTS (
                SELECT 1 FROM project_tasks pt WHERE pt.task_id IN (t.id, t.task_parent_id) AND pt.project_id = ANY($4)))"#;
    let tasks: Vec<WorkloadTask> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        r#"SELECT t.id AS task_id, t.name, t.assignee_id,
                  (t.start_date AT TIME ZONE $5)::date AS start,
                  (COALESCE(t.due_time, t.due_date) AT TIME ZONE $5)::date AS due,
                  (SELECT minutes FROM task_time_estimates e WHERE e.task_id = t.id) AS estimate_minutes,
                  ARRAY(SELECT pt.project_id FROM project_tasks pt
                        WHERE pt.task_id IN (t.id, t.task_parent_id)
                          AND planio_project_visible(pt.project_id, $3) ORDER BY pt.project_id)::varchar[] AS project_ids
           {base}
             AND t.due_date IS NOT NULL
             AND (COALESCE(t.due_time, t.due_date) AT TIME ZONE $5)::date >= $6
             AND COALESCE((t.start_date AT TIME ZONE $5)::date, (COALESCE(t.due_time, t.due_date) AT TIME ZONE $5)::date) <= $7
           ORDER BY due, lower(t.name), t.id
           LIMIT 2000"#
    )))
    .bind(&ids)
    .bind(workspace_id)
    .bind(viewer)
    .bind(&filter.project_ids)
    .bind(&tz_name)
    .bind(from)
    .bind(to)
    .fetch_all(&mut *c)
    .await?;
    let unscheduled: Vec<(String, i64)> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT t.assignee_id, COUNT(*) {base} AND t.due_date IS NULL GROUP BY t.assignee_id"
    )))
    .bind(&ids)
    .bind(workspace_id)
    .bind(viewer)
    .bind(&filter.project_ids)
    .fetch_all(&mut *c)
    .await?;
    for (id, n) in unscheduled {
        if let Some(p) = people.iter_mut().find(|p| p.teammate_id == id) {
            p.unscheduled = n;
        }
    }
    let (days, weeks) = aggregate(&people, &tasks, from, to);
    Ok(Workload {
        from,
        to,
        people,
        tasks,
        days,
        weeks,
    })
}

/// `setWorkloadCapacity`. The caller checks membership (admins or the
/// teammate themselves).
pub async fn set_capacity(
    db: &Db,
    workspace_id: &str,
    teammate_id: &str,
    unit: &str,
    per_week: f64,
) -> Result<(Capacity, Outbox)> {
    if unit != "TASKS" && unit != "HOURS" {
        return Err(Error::Invalid("the unit is TASKS or HOURS".into()));
    }
    if !(0.0..=1000.0).contains(&per_week) || per_week.is_nan() {
        return Err(Error::Invalid(
            "the capacity must be between 0 and 1000".into(),
        ));
    }
    sqlx::query(
        r#"INSERT INTO workload_capacities (workspace_id, teammate_id, unit, per_week) VALUES ($1, $2, $3, $4)
           ON CONFLICT (workspace_id, teammate_id) DO UPDATE SET unit = EXCLUDED.unit,
             per_week = EXCLUDED.per_week, updated_at = now()"#,
    )
    .bind(workspace_id)
    .bind(teammate_id)
    .bind(unit)
    .bind(per_week)
    .execute(db)
    .await?;
    let cap = Capacity {
        workspace_id: workspace_id.into(),
        teammate_id: teammate_id.into(),
        unit: unit.into(),
        per_week,
    };
    let mut out = Outbox::default();
    out.push(CAPACITY_TOPIC, workspace_id, "", &cap);
    Ok((cap, out))
}

/// Drag on the workload grid: reassign and / or move the task so it is due
/// on `due` (its start date moves by the same number of days; local times of
/// day are kept). The caller checks the viewer may change the task.
pub async fn reschedule(
    db: &Db,
    viewer: &str,
    task_id: &str,
    workspace_id: &str,
    due: Option<NaiveDate>,
    assignee_id: Option<Option<String>>,
) -> Result<(Task, Outbox)> {
    let mut tx = db.begin().await?;
    let mut t: Task = sqlx::query_as("SELECT * FROM tasks WHERE id = $1 FOR UPDATE")
        .bind(task_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| Error::NotFound(format!("tasks {task_id}")))?;
    let mut out = Outbox::default();
    if let Some(day) = due {
        let tz_name = tz::of_teammate(&mut tx, viewer).await?;
        let cur = match t.due_time.or(t.due_date) {
            Some(at) => Some(tz::to_local(&mut tx, at, &tz_name).await?.date()),
            None => None,
        };
        let (due_date, due_time, start) = match cur {
            Some(cur) => {
                let delta = (day - cur).num_days();
                let mut shifted = Vec::new();
                for at in [t.due_date, t.due_time, t.start_date] {
                    shifted.push(match at {
                        Some(at) => Some(tz::shift_days(&mut tx, at, delta, &tz_name).await?),
                        None => None,
                    });
                }
                (shifted[0], shifted[1], shifted[2])
            }
            None => (
                Some(tz::end_of_day(&mut tx, day, &tz_name).await?),
                None,
                None,
            ),
        };
        t = sqlx::query_as(
            "UPDATE tasks SET due_date = $2, due_time = $3, start_date = $4, updated_at = now() WHERE id = $1 RETURNING *",
        )
        .bind(task_id)
        .bind(due_date)
        .bind(due_time)
        .bind(start)
        .fetch_one(&mut *tx)
        .await?;
        out.push("taskUpdated", workspace_id, "", &t);
    }
    if let Some(assignee) = assignee_id
        && assignee != t.assignee_id
    {
        match assignee {
            Some(a) => {
                let member: bool = sqlx::query_scalar(
                    "SELECT EXISTS (SELECT 1 FROM workspace_teammates WHERE teammate_id = $1 AND workspace_id = $2)",
                )
                .bind(&a)
                .bind(workspace_id)
                .fetch_one(&mut *tx)
                .await?;
                if !member {
                    return Err(Error::Invalid(
                        "the assignee is not in this workspace".into(),
                    ));
                }
                t = sqlx::query_as(
                    "UPDATE tasks SET assignee_id = $2, updated_at = now() WHERE id = $1 RETURNING *",
                )
                .bind(task_id)
                .bind(&a)
                .fetch_one(&mut *tx)
                .await?;
                sqlx::query("DELETE FROM teammate_tasks WHERE task_id = $1")
                    .bind(task_id)
                    .execute(&mut *tx)
                    .await?;
                let section: String = sqlx::query_scalar(
                    r#"SELECT id FROM teammate_task_sections
                       WHERE teammate_id = $1 AND workspace_id = $2 AND assigned ORDER BY created_at, id LIMIT 1"#,
                )
                .bind(&a)
                .bind(workspace_id)
                .fetch_optional(&mut *tx)
                .await?
                .ok_or_else(|| Error::Invalid("the assignee has no My Tasks here".into()))?;
                let tt = sqlx::query_as(
                    r#"INSERT INTO teammate_tasks (id, task_id, teammate_id, teammate_task_section_id, workspace_id)
                       VALUES ($1, $2, $3, $4, $5) RETURNING *"#,
                )
                .bind(<crate::models::TeammateTask as crate::id::Prefixed>::new_id())
                .bind(task_id)
                .bind(&a)
                .bind(section)
                .bind(workspace_id)
                .fetch_one(&mut *tx)
                .await?;
                out.push(
                    "taskAssigned",
                    workspace_id,
                    "",
                    &AssignTaskResult {
                        task: t.clone(),
                        teammate_task: tt,
                    },
                );
            }
            None => {
                t = sqlx::query_as(
                    "UPDATE tasks SET assignee_id = NULL, updated_at = now() WHERE id = $1 RETURNING *",
                )
                .bind(task_id)
                .fetch_one(&mut *tx)
                .await?;
                let removed: Option<String> = sqlx::query_scalar(
                    "DELETE FROM teammate_tasks WHERE id = (SELECT id FROM teammate_tasks WHERE task_id = $1 ORDER BY id LIMIT 1) RETURNING id",
                )
                .bind(task_id)
                .fetch_optional(&mut *tx)
                .await?;
                if let Some(tt) = removed {
                    out.push(
                        "taskUnassigned",
                        workspace_id,
                        "",
                        &UnassignTaskResult {
                            task: t.clone(),
                            teammate_task_id: tt,
                        },
                    );
                }
            }
        }
        out.push("taskUpdated", workspace_id, "", &t);
    }
    tx.commit().await?;
    Ok((t, out))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> NaiveDate {
        NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
    }

    #[test]
    fn spreads_tasks_over_days_and_weeks() {
        let people = vec![WorkloadPerson {
            teammate_id: "a".into(),
            name: "A".into(),
            image: String::new(),
            unit: "HOURS".into(),
            per_week: 2.0,
            unscheduled: 0,
        }];
        let tasks = vec![
            WorkloadTask {
                task_id: "t1".into(),
                name: "x".into(),
                assignee_id: "a".into(),
                start: Some(d("2026-11-16")),
                due: d("2026-11-19"),
                estimate_minutes: Some(240),
                project_ids: vec![],
            },
            WorkloadTask {
                task_id: "t2".into(),
                name: "y".into(),
                assignee_id: "a".into(),
                start: None,
                due: d("2026-11-23"),
                estimate_minutes: None,
                project_ids: vec![],
            },
        ];
        let (days, weeks) = aggregate(&people, &tasks, d("2026-11-16"), d("2026-11-29"));
        assert_eq!(days.len(), 5);
        assert!((days[0].minutes - 60.0).abs() < 1e-9);
        assert_eq!(weeks.len(), 2);
        assert!(weeks[0].overloaded, "4h > 2h");
        assert!(!weeks[1].overloaded);
    }
}
