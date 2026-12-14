//! Work-management value types shared by the server and the Leptos app (they
//! compile to WebAssembly): repeat rules and their date math, rule triggers,
//! conditions and actions (stored as JSON), and rule templates.
//!
//! Dates here are calendar dates (`NaiveDate`) in the teammate's time zone;
//! turning them into instants is the server's job (`repo::automation::tz`).

use chrono::{Datelike, Duration, NaiveDate, Weekday};
use serde::{Deserialize, Serialize};

// ---------------------------------------------------------------------------
// Repeat rules
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Frequency {
    Daily,
    Weekly,
    Monthly,
    Yearly,
}

/// Which day of the month a monthly (or yearly) rule falls on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "by", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum MonthlyBy {
    /// The given day; months that are shorter use their last day.
    DayOfMonth { day: u32 },
    /// The `nth` (1–4, or -1 for the last) `weekday` (0 = Monday … 6 = Sunday).
    NthWeekday { nth: i32, weekday: u8 },
}

/// How a task repeats. `preset` only remembers which choice of the Repeat
/// menu produced the rule (DAILY, WEEKDAYS, WEEKLY, MONTHLY, YEARLY, CUSTOM).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RepeatRule {
    pub frequency: Frequency,
    #[serde(default = "one")]
    pub interval: u32,
    /// Weekly rules: the days (0 = Monday … 6 = Sunday); empty = the anchor's day.
    #[serde(default)]
    pub weekdays: Vec<u8>,
    /// Monthly and yearly rules; `None` = the anchor's day of the month.
    #[serde(default)]
    pub monthly: Option<MonthlyBy>,
    /// Yearly rules: the month (1–12); `None` = the anchor's month.
    #[serde(default)]
    pub month: Option<u32>,
    #[serde(default)]
    pub preset: Option<String>,
}

fn one() -> u32 {
    1
}

pub const WEEKDAY_SHORT: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
pub const WEEKDAY_LONG: [&str; 7] = [
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
    "Sunday",
];
pub const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

fn weekday_index(d: NaiveDate) -> u8 {
    d.weekday().num_days_from_monday() as u8
}

fn weekday_of(i: u8) -> Weekday {
    match i % 7 {
        0 => Weekday::Mon,
        1 => Weekday::Tue,
        2 => Weekday::Wed,
        3 => Weekday::Thu,
        4 => Weekday::Fri,
        5 => Weekday::Sat,
        _ => Weekday::Sun,
    }
}

pub fn days_in_month(year: i32, month: u32) -> u32 {
    let (ny, nm) = if month == 12 {
        (year + 1, 1)
    } else {
        (year, month + 1)
    };
    NaiveDate::from_ymd_opt(ny, nm, 1)
        .and_then(|d| d.pred_opt())
        .map(|d| d.day())
        .unwrap_or(28)
}

fn ordinal(n: i32) -> String {
    match n {
        -1 => "last".into(),
        1 => "1st".into(),
        2 => "2nd".into(),
        3 => "3rd".into(),
        n => format!("{n}th"),
    }
}

/// The `nth` `weekday` of a month (-1 = the last one).
pub fn nth_weekday(year: i32, month: u32, nth: i32, weekday: u8) -> Option<NaiveDate> {
    let wd = weekday_of(weekday);
    if nth == -1 {
        let last = NaiveDate::from_ymd_opt(year, month, days_in_month(year, month))?;
        let back = (last.weekday().num_days_from_monday() + 7 - wd.num_days_from_monday()) % 7;
        return Some(last - Duration::days(back as i64));
    }
    if !(1..=5).contains(&nth) {
        return None;
    }
    NaiveDate::from_weekday_of_month_opt(year, month, wd, nth as u8)
}

impl RepeatRule {
    pub fn daily() -> Self {
        Self::of(Frequency::Daily)
    }

    pub fn of(frequency: Frequency) -> Self {
        Self {
            frequency,
            interval: 1,
            weekdays: Vec::new(),
            monthly: None,
            month: None,
            preset: None,
        }
    }

    /// Clamp and check the fields; errors are user-facing.
    pub fn validate(&mut self) -> Result<(), String> {
        if self.interval == 0 || self.interval > 365 {
            return Err("the interval must be between 1 and 365".into());
        }
        if self.weekdays.iter().any(|d| *d > 6) {
            return Err("weekdays are 0 (Monday) to 6 (Sunday)".into());
        }
        self.weekdays.sort_unstable();
        self.weekdays.dedup();
        match self.monthly {
            Some(MonthlyBy::DayOfMonth { day }) if !(1..=31).contains(&day) => {
                return Err("the day of the month must be between 1 and 31".into());
            }
            Some(MonthlyBy::NthWeekday { nth, weekday })
                if weekday > 6 || !(nth == -1 || (1..=4).contains(&nth)) =>
            {
                return Err("use the 1st to 4th or the last weekday of the month".into());
            }
            _ => {}
        }
        if let Some(m) = self.month
            && !(1..=12).contains(&m)
        {
            return Err("the month must be between 1 and 12".into());
        }
        Ok(())
    }

    /// The candidate in a given month (monthly and yearly rules).
    fn in_month(&self, anchor: NaiveDate, year: i32, month: u32) -> Option<NaiveDate> {
        match self
            .monthly
            .unwrap_or(MonthlyBy::DayOfMonth { day: anchor.day() })
        {
            MonthlyBy::DayOfMonth { day } => {
                NaiveDate::from_ymd_opt(year, month, day.min(days_in_month(year, month)))
            }
            MonthlyBy::NthWeekday { nth, weekday } => nth_weekday(year, month, nth, weekday),
        }
    }

    /// The first date strictly after `after` that matches the rule; `anchor`
    /// (the first date of the series) sets the phase of "every N" intervals
    /// and the defaults (weekday, day of month, month).
    pub fn next_after(&self, anchor: NaiveDate, after: NaiveDate) -> Option<NaiveDate> {
        let n = self.interval.max(1) as i64;
        match self.frequency {
            Frequency::Daily => {
                let diff = (after - anchor).num_days();
                let k = diff.div_euclid(n) + 1;
                Some(anchor + Duration::days(k * n))
            }
            Frequency::Weekly => {
                let days: Vec<u8> = if self.weekdays.is_empty() {
                    vec![weekday_index(anchor)]
                } else {
                    self.weekdays.clone()
                };
                let anchor_week =
                    anchor - Duration::days(anchor.weekday().num_days_from_monday() as i64);
                let mut d = after + Duration::days(1);
                for _ in 0..(7 * n + 14) * 2 {
                    let week = (d - anchor_week).num_days().div_euclid(7);
                    if week.rem_euclid(n) == 0 && days.contains(&weekday_index(d)) {
                        return Some(d);
                    }
                    d += Duration::days(1);
                }
                None
            }
            Frequency::Monthly => {
                let base = anchor.year() as i64 * 12 + anchor.month0() as i64;
                let first = after.year() as i64 * 12 + after.month0() as i64;
                for idx in first..first + n * 3 + 24 {
                    if (idx - base).rem_euclid(n) == 0 {
                        let (y, m) = (idx.div_euclid(12) as i32, idx.rem_euclid(12) as u32 + 1);
                        if let Some(c) = self.in_month(anchor, y, m)
                            && c > after
                        {
                            return Some(c);
                        }
                    }
                }
                None
            }
            Frequency::Yearly => {
                let month = self.month.unwrap_or(anchor.month());
                let first = after.year();
                for y in first..first + (n * 3 + 8) as i32 {
                    if ((y - anchor.year()) as i64).rem_euclid(n) == 0
                        && let Some(c) = self.in_month(anchor, y, month)
                        && c > after
                    {
                        return Some(c);
                    }
                }
                None
            }
        }
    }

    /// "Daily", "Weekdays", "Every 2 weeks on Mon, Wed", "Monthly on the 2nd Tuesday"…
    pub fn summary(&self, anchor: NaiveDate) -> String {
        let n = self.interval.max(1);
        let every = |one: &str, many: &str| {
            if n == 1 {
                one.to_owned()
            } else {
                format!("Every {n} {many}")
            }
        };
        match self.frequency {
            Frequency::Daily => every("Daily", "days"),
            Frequency::Weekly => {
                let days: Vec<u8> = if self.weekdays.is_empty() {
                    vec![weekday_index(anchor)]
                } else {
                    self.weekdays.clone()
                };
                if n == 1 && days == [0, 1, 2, 3, 4] {
                    return "Weekdays".into();
                }
                let names: Vec<&str> = days.iter().map(|d| WEEKDAY_SHORT[*d as usize]).collect();
                format!("{} on {}", every("Weekly", "weeks"), names.join(", "))
            }
            Frequency::Monthly | Frequency::Yearly => {
                let on = match self
                    .monthly
                    .unwrap_or(MonthlyBy::DayOfMonth { day: anchor.day() })
                {
                    MonthlyBy::DayOfMonth { day } if self.frequency == Frequency::Yearly => {
                        let m = self.month.unwrap_or(anchor.month());
                        format!("{} {day}", MONTHS[(m - 1) as usize])
                    }
                    MonthlyBy::DayOfMonth { day } => format!("day {day}"),
                    MonthlyBy::NthWeekday { nth, weekday } => {
                        let s = format!(
                            "the {} {}",
                            ordinal(nth),
                            WEEKDAY_LONG[(weekday % 7) as usize]
                        );
                        if self.frequency == Frequency::Yearly {
                            let m = self.month.unwrap_or(anchor.month());
                            format!("{s} of {}", MONTHS[(m - 1) as usize])
                        } else {
                            s
                        }
                    }
                };
                if self.frequency == Frequency::Monthly {
                    format!("{} on {on}", every("Monthly", "months"))
                } else {
                    format!("{} on {on}", every("Yearly", "years"))
                }
            }
        }
    }
}

/// When the next occurrence of a repeating task is created.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RepeatMode {
    /// When the current one is completed.
    OnComplete,
    /// On the current one's due day, completed or not.
    Schedule,
}

impl RepeatMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::OnComplete => "ON_COMPLETE",
            Self::Schedule => "SCHEDULE",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "ON_COMPLETE" => Some(Self::OnComplete),
            "SCHEDULE" => Some(Self::Schedule),
            _ => None,
        }
    }
}

/// The dates of the series after `last` (at most `limit`), stopping at
/// `until` / after `max_count` occurrences when `done` have happened.
pub fn upcoming(
    rule: &RepeatRule,
    anchor: NaiveDate,
    last: NaiveDate,
    until: Option<NaiveDate>,
    max_count: Option<i32>,
    done: i32,
    limit: usize,
) -> Vec<NaiveDate> {
    let mut out = Vec::new();
    let mut cur = last;
    let mut count = done;
    while out.len() < limit {
        if max_count.is_some_and(|m| count >= m) {
            break;
        }
        let Some(next) = rule.next_after(anchor, cur) else {
            break;
        };
        if until.is_some_and(|u| next > u) {
            break;
        }
        out.push(next);
        count += 1;
        cur = next;
    }
    out
}

// ---------------------------------------------------------------------------
// Rules
// ---------------------------------------------------------------------------

/// What starts a rule. Optional ids narrow it ("moved to *Done*").
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Trigger {
    TaskAdded {
        #[serde(default, rename = "sectionId")]
        section_id: Option<String>,
    },
    MovedToSection {
        #[serde(default, rename = "sectionId")]
        section_id: Option<String>,
    },
    Completed,
    Uncompleted,
    AssigneeChanged {
        /// The new assignee; `None` = any change.
        #[serde(default, rename = "teammateId")]
        teammate_id: Option<String>,
    },
    DueSoon {
        #[serde(default = "default_hours")]
        hours: u32,
    },
    Overdue,
    TagAdded {
        #[serde(default, rename = "tagId")]
        tag_id: Option<String>,
    },
    PriorityChanged {
        #[serde(default, rename = "priorityId")]
        priority_id: Option<String>,
    },
    CommentAdded,
}

fn default_hours() -> u32 {
    24
}

impl Trigger {
    /// The queue event kind (`automation_events.kind`) it reacts to.
    pub fn kind(&self) -> &'static str {
        match self {
            Self::TaskAdded { .. } => "TASK_ADDED",
            Self::MovedToSection { .. } => "MOVED_TO_SECTION",
            Self::Completed => "COMPLETED",
            Self::Uncompleted => "UNCOMPLETED",
            Self::AssigneeChanged { .. } => "ASSIGNEE_CHANGED",
            Self::DueSoon { .. } => "DUE_SOON",
            Self::Overdue => "OVERDUE",
            Self::TagAdded { .. } => "TAG_ADDED",
            Self::PriorityChanged { .. } => "PRIORITY_CHANGED",
            Self::CommentAdded => "COMMENT_ADDED",
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            Self::TaskAdded { .. } => "Task added to this project",
            Self::MovedToSection { .. } => "Task moved to a section",
            Self::Completed => "Task completed",
            Self::Uncompleted => "Task marked incomplete",
            Self::AssigneeChanged { .. } => "Assignee changed",
            Self::DueSoon { .. } => "Due date approaching",
            Self::Overdue => "Task overdue",
            Self::TagAdded { .. } => "Tag added",
            Self::PriorityChanged { .. } => "Priority changed",
            Self::CommentAdded => "Comment added",
        }
    }

    /// One of each, for pickers.
    pub fn all() -> Vec<Trigger> {
        vec![
            Self::TaskAdded { section_id: None },
            Self::MovedToSection { section_id: None },
            Self::Completed,
            Self::Uncompleted,
            Self::AssigneeChanged { teammate_id: None },
            Self::DueSoon { hours: 24 },
            Self::Overdue,
            Self::TagAdded { tag_id: None },
            Self::PriorityChanged { priority_id: None },
            Self::CommentAdded,
        ]
    }
}

/// A check on the task when the rule fires; all of a rule's conditions must hold.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Condition {
    SectionIs {
        #[serde(rename = "sectionId")]
        section_id: String,
    },
    /// `None` = unassigned.
    AssigneeIs {
        #[serde(default, rename = "teammateId")]
        teammate_id: Option<String>,
    },
    HasTag {
        #[serde(rename = "tagId")]
        tag_id: String,
    },
    /// `None` = no priority.
    PriorityIs {
        #[serde(default, rename = "priorityId")]
        priority_id: Option<String>,
    },
    DueDateSet,
    DueDateUnset,
    /// Extension point for custom fields (`repo::automation::extensions`).
    CustomField {
        #[serde(rename = "fieldId")]
        field_id: String,
        #[serde(default)]
        value: serde_json::Value,
    },
}

impl Condition {
    pub fn label(&self) -> &'static str {
        match self {
            Self::SectionIs { .. } => "Section is",
            Self::AssigneeIs { .. } => "Assignee is",
            Self::HasTag { .. } => "Has tag",
            Self::PriorityIs { .. } => "Priority is",
            Self::DueDateSet => "Due date is set",
            Self::DueDateUnset => "Due date is not set",
            Self::CustomField { .. } => "Custom field is",
        }
    }
}

/// What a rule does.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Action {
    MoveToSection {
        #[serde(rename = "sectionId")]
        section_id: String,
    },
    MarkComplete,
    MarkIncomplete,
    Assign {
        #[serde(rename = "teammateId")]
        teammate_id: String,
    },
    Unassign,
    /// Due `days` after the day the rule runs (0 = today); `None` clears it.
    SetDueDate {
        #[serde(default)]
        days: Option<i32>,
    },
    /// `None` clears the priority.
    SetPriority {
        #[serde(default, rename = "priorityId")]
        priority_id: Option<String>,
    },
    AddTag {
        #[serde(rename = "tagId")]
        tag_id: String,
    },
    RemoveTag {
        #[serde(rename = "tagId")]
        tag_id: String,
    },
    AddCollaborator {
        #[serde(rename = "teammateId")]
        teammate_id: String,
    },
    AddComment {
        text: String,
    },
    CreateSubtasks {
        names: Vec<String>,
    },
    AddToProject {
        #[serde(rename = "projectId")]
        project_id: String,
        #[serde(default, rename = "sectionId")]
        section_id: Option<String>,
    },
}

impl Action {
    pub fn label(&self) -> &'static str {
        match self {
            Self::MoveToSection { .. } => "Move to section",
            Self::MarkComplete => "Mark complete",
            Self::MarkIncomplete => "Mark incomplete",
            Self::Assign { .. } => "Assign to",
            Self::Unassign => "Unassign",
            Self::SetDueDate { .. } => "Set due date",
            Self::SetPriority { .. } => "Set priority",
            Self::AddTag { .. } => "Add tag",
            Self::RemoveTag { .. } => "Remove tag",
            Self::AddCollaborator { .. } => "Add collaborator",
            Self::AddComment { .. } => "Add comment",
            Self::CreateSubtasks { .. } => "Create subtasks",
            Self::AddToProject { .. } => "Add to another project",
        }
    }
}

/// Limits of a rule definition.
pub const MAX_CONDITIONS: usize = 10;
pub const MAX_ACTIONS: usize = 10;
pub const MAX_SUBTASKS: usize = 20;

/// Structural checks (ids are checked against the project on the server).
pub fn validate_rule(
    name: &str,
    trigger: &Trigger,
    conditions: &[Condition],
    actions: &[Action],
) -> Result<(), String> {
    if name.trim().is_empty() {
        return Err("the rule needs a name".into());
    }
    if name.chars().count() > 255 {
        return Err("the rule name is too long".into());
    }
    if conditions.len() > MAX_CONDITIONS {
        return Err(format!("at most {MAX_CONDITIONS} conditions"));
    }
    if actions.is_empty() {
        return Err("add at least one action".into());
    }
    if actions.len() > MAX_ACTIONS {
        return Err(format!("at most {MAX_ACTIONS} actions"));
    }
    if let Trigger::DueSoon { hours } = trigger
        && (*hours == 0 || *hours > 24 * 30)
    {
        return Err("due-soon hours must be between 1 and 720".into());
    }
    for a in actions {
        match a {
            Action::AddComment { text } if text.trim().is_empty() => {
                return Err("the comment is empty".into());
            }
            Action::AddComment { text } if text.chars().count() > 5000 => {
                return Err("the comment is too long".into());
            }
            Action::CreateSubtasks { names }
                if names.iter().all(|n| n.trim().is_empty()) || names.len() > MAX_SUBTASKS =>
            {
                return Err(format!("give 1 to {MAX_SUBTASKS} subtask names"));
            }
            Action::SetDueDate { days: Some(d) } if d.abs() > 3650 => {
                return Err("the due date offset is too large".into());
            }
            _ => {}
        }
    }
    Ok(())
}

/// A ready-made rule ("When completed, move to Done"). Section placeholders
/// (`section: Some(name)`) are resolved against the project's sections by name.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuleTemplate {
    pub key: String,
    pub name: String,
    pub description: String,
    pub trigger: Trigger,
    pub conditions: Vec<Condition>,
    pub actions: Vec<Action>,
    /// Section names (case-insensitive) that `"{section:Name}"` ids refer to.
    pub needs_sections: Vec<String>,
}

/// Placeholder id for a section by name in templates.
pub fn section_placeholder(name: &str) -> String {
    format!("{{section:{name}}}")
}

pub fn rule_templates() -> Vec<RuleTemplate> {
    let t = |key: &str,
             name: &str,
             description: &str,
             trigger: Trigger,
             actions: Vec<Action>,
             needs: &[&str]| RuleTemplate {
        key: key.into(),
        name: name.into(),
        description: description.into(),
        trigger,
        conditions: Vec::new(),
        actions,
        needs_sections: needs.iter().map(|s| s.to_string()).collect(),
    };
    vec![
        t(
            "completed_to_done",
            "When completed, move to Done",
            "Completed tasks move to the Done section.",
            Trigger::Completed,
            vec![Action::MoveToSection {
                section_id: section_placeholder("Done"),
            }],
            &["Done"],
        ),
        t(
            "done_completes",
            "When moved to Done, mark complete",
            "Tasks moved to the Done section are marked complete.",
            Trigger::MovedToSection {
                section_id: Some(section_placeholder("Done")),
            },
            vec![Action::MarkComplete],
            &["Done"],
        ),
        t(
            "uncompleted_to_doing",
            "When marked incomplete, move to In progress",
            "Reopened tasks go back to In progress.",
            Trigger::Uncompleted,
            vec![Action::MoveToSection {
                section_id: section_placeholder("In progress"),
            }],
            &["In progress"],
        ),
        t(
            "overdue_high",
            "When overdue, set priority to High",
            "Overdue tasks get the High priority.",
            Trigger::Overdue,
            vec![Action::SetPriority {
                priority_id: Some("{priority:HIGH}".into()),
            }],
            &[],
        ),
        t(
            "added_due_week",
            "When added, due in a week",
            "New tasks are due 7 days after they are added.",
            Trigger::TaskAdded { section_id: None },
            vec![Action::SetDueDate { days: Some(7) }],
            &[],
        ),
        t(
            "comment_reopen",
            "When someone comments, mark incomplete",
            "A comment on a completed task reopens it.",
            Trigger::CommentAdded,
            vec![Action::MarkIncomplete],
            &[],
        ),
    ]
}

/// "1h 30m", "45m", "0m" for a number of seconds.
pub fn format_duration(seconds: i64) -> String {
    let m = seconds.max(0) / 60;
    let (h, m) = (m / 60, m % 60);
    match (h, m) {
        (0, m) => format!("{m}m"),
        (h, 0) => format!("{h}h"),
        (h, m) => format!("{h}h {m}m"),
    }
}

/// "1:05:09" (timer display).
pub fn format_clock(seconds: i64) -> String {
    let s = seconds.max(0);
    format!("{}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60)
}

/// Parse "1h 30m", "1.5h", "90m", "90", "1:30" into minutes.
pub fn parse_duration_minutes(input: &str) -> Option<i64> {
    let s = input.trim().to_lowercase();
    if s.is_empty() {
        return None;
    }
    if let Some((h, m)) = s.split_once(':') {
        let h: i64 = h.trim().parse().ok()?;
        let m: i64 = m.trim().parse().ok()?;
        return (h >= 0 && (0..60).contains(&m)).then_some(h * 60 + m);
    }
    if let Ok(n) = s.parse::<f64>() {
        return (n >= 0.0).then_some(n.round() as i64);
    }
    let mut total = 0f64;
    let mut num = String::new();
    let mut any = false;
    for c in s.chars() {
        if c.is_ascii_digit() || c == '.' {
            num.push(c);
        } else if c == 'h' || c == 'm' || c == 'd' {
            let v: f64 = num.parse().ok()?;
            total += match c {
                'd' => v * 8.0 * 60.0,
                'h' => v * 60.0,
                _ => v,
            };
            num.clear();
            any = true;
        } else if c.is_whitespace() {
            continue;
        } else if c.is_alphabetic() {
            // "hrs", "min": skip the rest of the unit word.
            continue;
        } else {
            return None;
        }
    }
    if !num.is_empty() {
        return None;
    }
    (any && total >= 0.0).then_some(total.round() as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> NaiveDate {
        NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
    }

    #[test]
    fn durations() {
        assert_eq!(parse_duration_minutes("1h 30m"), Some(90));
        assert_eq!(parse_duration_minutes("1.5h"), Some(90));
        assert_eq!(parse_duration_minutes("90"), Some(90));
        assert_eq!(parse_duration_minutes("1:05"), Some(65));
        assert_eq!(parse_duration_minutes("2 hrs"), Some(120));
        assert_eq!(parse_duration_minutes("x"), None);
        assert_eq!(format_duration(5400), "1h 30m");
        assert_eq!(format_clock(3725), "1:02:05");
    }

    #[test]
    fn summaries() {
        let a = d("2026-11-17"); // Tuesday
        assert_eq!(RepeatRule::daily().summary(a), "Daily");
        let mut w = RepeatRule::of(Frequency::Weekly);
        w.weekdays = vec![0, 1, 2, 3, 4];
        assert_eq!(w.summary(a), "Weekdays");
        w.interval = 2;
        w.weekdays = vec![0, 2];
        assert_eq!(w.summary(a), "Every 2 weeks on Mon, Wed");
        let mut m = RepeatRule::of(Frequency::Monthly);
        m.monthly = Some(MonthlyBy::NthWeekday { nth: 2, weekday: 1 });
        assert_eq!(m.summary(a), "Monthly on the 2nd Tuesday");
    }
}
