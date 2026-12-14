//! Output types of the work-management domain.

use async_graphql::{Enum, ID, SimpleObject};
use planio_core::{
    models::automation::{RepeatRule, RuleTemplate},
    repo::automation::{
        recurrence::Recurrence,
        rules::{Rule, RuleRun, TaskRuleRun},
        time::{MyTimeTotals, ReportRow, RunningTimer, TaskTimeTotals, TimeEntry},
        workload::{Capacity, DayLoad, WeekLoad, Workload, WorkloadPerson, WorkloadTask},
    },
};

use crate::scalars::{Any, Time};

fn day(d: chrono::NaiveDate) -> String {
    d.format("%Y-%m-%d").to_string()
}

#[derive(Enum, Copy, Clone, Eq, PartialEq, Debug)]
pub enum RepeatMode {
    /// Create the next occurrence when this one is completed.
    OnComplete,
    /// Create it on this one's due day, completed or not.
    Schedule,
}

impl From<RepeatMode> for planio_core::models::automation::RepeatMode {
    fn from(m: RepeatMode) -> Self {
        match m {
            RepeatMode::OnComplete => Self::OnComplete,
            RepeatMode::Schedule => Self::Schedule,
        }
    }
}

/// How a task repeats.
#[derive(SimpleObject, Clone)]
pub struct TaskRepeat {
    pub id: ID,
    pub task_id: ID,
    pub mode: String,
    /// A `RepeatRule` (`{ frequency, interval, weekdays, monthly, month, preset }`).
    pub rule: Any,
    /// "Every 2 weeks on Mon, Wed".
    pub summary: String,
    pub time_zone: String,
    pub anchor_date: String,
    pub copy_subtasks: bool,
    pub until_date: Option<String>,
    pub max_count: Option<i32>,
    pub occurrences: i32,
    pub next_run_at: Option<Time>,
    /// The next few dates after the task's due date.
    pub upcoming: Vec<String>,
}

impl From<Recurrence> for TaskRepeat {
    fn from(r: Recurrence) -> Self {
        let rule: Option<RepeatRule> = serde_json::from_value(r.rule.clone()).ok();
        let summary = rule
            .as_ref()
            .map(|x| x.summary(r.anchor_date))
            .unwrap_or_default();
        Self {
            id: ID(r.id),
            task_id: ID(r.task_id),
            mode: r.mode,
            rule: Any(r.rule),
            summary,
            time_zone: r.time_zone,
            anchor_date: day(r.anchor_date),
            copy_subtasks: r.copy_subtasks,
            until_date: r.until_date.map(day),
            max_count: r.max_count,
            occurrences: r.occurrences,
            next_run_at: r.next_run_at.map(Time),
            upcoming: Vec::new(),
        }
    }
}

#[derive(SimpleObject, Clone)]
pub struct TaskRepeatChange {
    pub task_id: ID,
    pub repeat: Option<TaskRepeat>,
}

#[derive(SimpleObject, Clone)]
pub struct AutomationRule {
    pub id: ID,
    pub project_id: ID,
    pub workspace_id: ID,
    pub name: String,
    pub enabled: bool,
    /// `{ type, … }`, see `planio_core::models::automation::Trigger`.
    pub trigger: Any,
    pub conditions: Any,
    pub actions: Any,
    /// The author; actions run with their access.
    pub created_by: ID,
    pub run_count: i32,
    pub error_count: i32,
    pub last_run_at: Option<Time>,
    pub position: f64,
    pub created_at: Time,
    pub updated_at: Time,
}

impl From<Rule> for AutomationRule {
    fn from(r: Rule) -> Self {
        Self {
            id: ID(r.id),
            project_id: ID(r.project_id),
            workspace_id: ID(r.workspace_id),
            name: r.name,
            enabled: r.enabled,
            trigger: Any(r.trigger),
            conditions: Any(r.conditions),
            actions: Any(r.actions),
            created_by: ID(r.created_by),
            run_count: r.run_count,
            error_count: r.error_count,
            last_run_at: r.last_run_at.map(Time),
            position: r.position,
            created_at: Time(r.created_at),
            updated_at: Time(r.updated_at),
        }
    }
}

#[derive(SimpleObject, Clone)]
pub struct AutomationRuleRun {
    pub id: ID,
    pub rule_id: ID,
    pub task_id: Option<ID>,
    /// SUCCESS, ERROR or SKIPPED.
    pub status: String,
    /// The trigger kind (COMPLETED, TASK_ADDED…).
    pub event: String,
    pub message: String,
    /// What the run changed ("Moved to Done").
    pub changes: Vec<String>,
    pub depth: i32,
    pub created_at: Time,
}

fn strings(v: &serde_json::Value) -> Vec<String> {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

impl From<RuleRun> for AutomationRuleRun {
    fn from(r: RuleRun) -> Self {
        Self {
            id: ID(r.id),
            rule_id: ID(r.rule_id),
            task_id: r.task_id.map(ID),
            status: r.status,
            event: r.event,
            message: r.message,
            changes: strings(&r.changes),
            depth: r.depth,
            created_at: Time(r.created_at),
        }
    }
}

/// A rule's run on a task ("Rule: When completed, move to Done · Moved to Done").
#[derive(SimpleObject, Clone)]
pub struct TaskRuleActivity {
    pub id: ID,
    pub rule_id: ID,
    pub rule_name: String,
    pub project_id: ID,
    pub event: String,
    pub changes: Vec<String>,
    pub created_at: Time,
}

impl From<TaskRuleRun> for TaskRuleActivity {
    fn from(r: TaskRuleRun) -> Self {
        Self {
            id: ID(r.id),
            rule_id: ID(r.rule_id),
            rule_name: r.rule_name,
            project_id: ID(r.project_id),
            event: r.event,
            changes: strings(&r.changes),
            created_at: Time(r.created_at),
        }
    }
}

/// A comment posted by a rule.
#[derive(SimpleObject, Clone)]
pub struct RuleCommentAttribution {
    pub task_feed_id: ID,
    pub rule_name: String,
}

#[derive(SimpleObject, Clone)]
pub struct AutomationRuleTemplate {
    pub key: String,
    pub name: String,
    pub description: String,
    pub trigger: Any,
    pub actions: Any,
    /// Sections the template uses (created when missing).
    pub needs_sections: Vec<String>,
}

impl From<RuleTemplate> for AutomationRuleTemplate {
    fn from(t: RuleTemplate) -> Self {
        Self {
            key: t.key,
            name: t.name,
            description: t.description,
            trigger: Any(serde_json::to_value(&t.trigger).unwrap_or_default()),
            actions: Any(serde_json::to_value(&t.actions).unwrap_or_default()),
            needs_sections: t.needs_sections,
        }
    }
}

#[derive(SimpleObject, Clone)]
pub struct AutomationRulesChange {
    pub project_id: ID,
    pub rule_id: ID,
    /// `null` when the rule was deleted.
    pub rule: Option<AutomationRule>,
}

#[derive(SimpleObject, Clone)]
pub struct AutomationRuleRan {
    pub project_id: ID,
    pub rule_name: String,
    pub run: AutomationRuleRun,
}

#[derive(SimpleObject, Clone)]
#[graphql(name = "TimeEntry")]
pub struct TimeEntryObject {
    pub id: ID,
    pub task_id: ID,
    pub teammate_id: ID,
    pub workspace_id: ID,
    /// YYYY-MM-DD.
    pub entry_date: String,
    pub duration_seconds: i32,
    pub started_at: Option<Time>,
    pub running: bool,
    pub note: String,
    pub created_at: Time,
}

impl From<TimeEntry> for TimeEntryObject {
    fn from(e: TimeEntry) -> Self {
        Self {
            id: ID(e.id),
            task_id: ID(e.task_id),
            teammate_id: ID(e.teammate_id),
            workspace_id: ID(e.workspace_id),
            entry_date: day(e.entry_date),
            duration_seconds: e.duration_seconds,
            started_at: e.started_at.map(Time),
            running: e.running,
            note: e.note,
            created_at: Time(e.created_at),
        }
    }
}

#[derive(SimpleObject, Clone)]
#[graphql(name = "TaskTimeTotals")]
pub struct TaskTimeTotalsObject {
    pub task_id: ID,
    pub estimate_minutes: Option<i32>,
    /// Stopped entries only; add running timers' elapsed time on the client.
    pub tracked_seconds: i64,
    pub running_count: i64,
}

impl From<TaskTimeTotals> for TaskTimeTotalsObject {
    fn from(t: TaskTimeTotals) -> Self {
        Self {
            task_id: ID(t.task_id),
            estimate_minutes: t.estimate_minutes,
            tracked_seconds: t.tracked_seconds,
            running_count: t.running_count,
        }
    }
}

#[derive(SimpleObject, Clone)]
pub struct TimeTrackingChange {
    pub task_id: ID,
    pub totals: TaskTimeTotalsObject,
}

#[derive(SimpleObject, Clone)]
#[graphql(name = "RunningTimer")]
pub struct RunningTimerObject {
    pub entry: TimeEntryObject,
    pub task_name: String,
}

impl From<RunningTimer> for RunningTimerObject {
    fn from(r: RunningTimer) -> Self {
        Self {
            entry: r.entry.into(),
            task_name: r.task_name,
        }
    }
}

#[derive(SimpleObject, Clone)]
pub struct MyTimerChange {
    pub running: Option<RunningTimerObject>,
}

#[derive(SimpleObject, Clone)]
#[graphql(name = "MyTimeTotals")]
pub struct MyTimeTotalsObject {
    pub estimate_minutes: i64,
    pub tracked_seconds: i64,
    pub week_seconds: i64,
}

impl From<MyTimeTotals> for MyTimeTotalsObject {
    fn from(t: MyTimeTotals) -> Self {
        Self {
            estimate_minutes: t.estimate_minutes,
            tracked_seconds: t.tracked_seconds,
            week_seconds: t.week_seconds,
        }
    }
}

#[derive(SimpleObject, Clone)]
pub struct TimeReportRow {
    pub teammate_id: ID,
    pub teammate_name: String,
    /// Monday of the week (YYYY-MM-DD).
    pub week_start: String,
    pub seconds: i64,
    pub entries: i64,
}

impl From<ReportRow> for TimeReportRow {
    fn from(r: ReportRow) -> Self {
        Self {
            teammate_id: ID(r.teammate_id),
            teammate_name: r.teammate_name,
            week_start: day(r.week_start),
            seconds: r.seconds,
            entries: r.entries,
        }
    }
}

#[derive(Enum, Copy, Clone, Eq, PartialEq, Debug)]
pub enum CapacityUnit {
    Tasks,
    Hours,
}

impl CapacityUnit {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Tasks => "TASKS",
            Self::Hours => "HOURS",
        }
    }
}

#[derive(SimpleObject, Clone)]
pub struct WorkloadCapacity {
    pub workspace_id: ID,
    pub teammate_id: ID,
    /// TASKS or HOURS.
    pub unit: String,
    pub per_week: f64,
}

impl From<Capacity> for WorkloadCapacity {
    fn from(c: Capacity) -> Self {
        Self {
            workspace_id: ID(c.workspace_id),
            teammate_id: ID(c.teammate_id),
            unit: c.unit,
            per_week: c.per_week,
        }
    }
}

#[derive(SimpleObject, Clone)]
#[graphql(name = "WorkloadPerson")]
pub struct WorkloadPersonObject {
    pub teammate_id: ID,
    pub name: String,
    pub image: String,
    pub unit: String,
    pub per_week: f64,
    pub unscheduled: i64,
}

impl From<WorkloadPerson> for WorkloadPersonObject {
    fn from(p: WorkloadPerson) -> Self {
        Self {
            teammate_id: ID(p.teammate_id),
            name: p.name,
            image: p.image,
            unit: p.unit,
            per_week: p.per_week,
            unscheduled: p.unscheduled,
        }
    }
}

#[derive(SimpleObject, Clone)]
#[graphql(name = "WorkloadTask")]
pub struct WorkloadTaskObject {
    pub task_id: ID,
    pub name: String,
    pub assignee_id: ID,
    pub start: Option<String>,
    pub due: String,
    pub estimate_minutes: Option<i32>,
    pub project_ids: Vec<ID>,
}

impl From<WorkloadTask> for WorkloadTaskObject {
    fn from(t: WorkloadTask) -> Self {
        Self {
            task_id: ID(t.task_id),
            name: t.name,
            assignee_id: ID(t.assignee_id),
            start: t.start.map(day),
            due: day(t.due),
            estimate_minutes: t.estimate_minutes,
            project_ids: t.project_ids.into_iter().map(ID).collect(),
        }
    }
}

#[derive(SimpleObject, Clone)]
#[graphql(name = "WorkloadDay")]
pub struct WorkloadDayObject {
    pub teammate_id: ID,
    pub date: String,
    pub tasks: i64,
    pub minutes: f64,
}

impl From<DayLoad> for WorkloadDayObject {
    fn from(d: DayLoad) -> Self {
        Self {
            teammate_id: ID(d.teammate_id),
            date: day(d.date),
            tasks: d.tasks,
            minutes: d.minutes,
        }
    }
}

#[derive(SimpleObject, Clone)]
#[graphql(name = "WorkloadWeek")]
pub struct WorkloadWeekObject {
    pub teammate_id: ID,
    pub week_start: String,
    pub tasks: i64,
    pub minutes: f64,
    pub overloaded: bool,
}

impl From<WeekLoad> for WorkloadWeekObject {
    fn from(w: WeekLoad) -> Self {
        Self {
            teammate_id: ID(w.teammate_id),
            week_start: day(w.week_start),
            tasks: w.tasks,
            minutes: w.minutes,
            overloaded: w.overloaded,
        }
    }
}

#[derive(SimpleObject, Clone)]
#[graphql(name = "Workload")]
pub struct WorkloadObject {
    pub from: String,
    pub to: String,
    pub people: Vec<WorkloadPersonObject>,
    pub tasks: Vec<WorkloadTaskObject>,
    pub days: Vec<WorkloadDayObject>,
    pub weeks: Vec<WorkloadWeekObject>,
}

impl From<Workload> for WorkloadObject {
    fn from(w: Workload) -> Self {
        Self {
            from: day(w.from),
            to: day(w.to),
            people: w.people.into_iter().map(Into::into).collect(),
            tasks: w.tasks.into_iter().map(Into::into).collect(),
            days: w.days.into_iter().map(Into::into).collect(),
            weeks: w.weeks.into_iter().map(Into::into).collect(),
        }
    }
}
