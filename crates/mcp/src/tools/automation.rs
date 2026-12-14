//! Work-management tools: repeating tasks, project rules, time tracking and
//! the workload summary.

use rmcp::{
    handler::server::{common::Extension, wrapper::Parameters},
    schemars::{self, JsonSchema},
    tool, tool_router,
};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{ToolResult, done, request_id, s};
use crate::{PlanioMcp, Principal};

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SetRepeatParams {
    /// Task id.
    pub task_id: String,
    /// `daily`, `weekdays`, `weekly`, `monthly` or `yearly`.
    pub frequency: String,
    /// Every N days/weeks/months/years (default 1).
    pub interval: Option<u32>,
    /// Weekly: days like `["mon", "thu"]` (default: the due date's weekday).
    pub weekdays: Option<Vec<String>>,
    /// Monthly/yearly: day of the month (1-31; short months use their last day).
    pub day_of_month: Option<u32>,
    /// Monthly/yearly: `1`-`4` or `-1` (last) with `nth_weekday`, e.g. 2 + `tue` = the 2nd Tuesday.
    pub nth: Option<i32>,
    /// Weekday for `nth`, e.g. `tue`.
    pub nth_weekday: Option<String>,
    /// Yearly: month 1-12 (default: the due date's month).
    pub month: Option<u32>,
    /// `on_complete` (default: the next one is created when this one is completed)
    /// or `schedule` (created on this one's due day, completed or not).
    pub mode: Option<String>,
    /// Last possible date, YYYY-MM-DD.
    pub until_date: Option<String>,
    /// Total number of occurrences, this one included.
    pub count: Option<i32>,
    /// Copy subtasks to each occurrence (default true).
    pub copy_subtasks: Option<bool>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct TaskIdParams {
    /// Task id.
    pub task_id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ProjectIdParams {
    /// Project id.
    pub project_id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CreateRuleParams {
    /// Project id.
    pub project_id: String,
    /// A template key from `list_rules` (e.g. `completed_to_done`); the other
    /// fields are then ignored.
    pub template: Option<String>,
    /// Rule name, e.g. "When completed, move to Done".
    pub name: Option<String>,
    /// Trigger object, e.g. `{"type":"COMPLETED"}`, `{"type":"MOVED_TO_SECTION","sectionId":"…"}`,
    /// `{"type":"DUE_SOON","hours":24}`. Types: TASK_ADDED, MOVED_TO_SECTION, COMPLETED,
    /// UNCOMPLETED, ASSIGNEE_CHANGED, DUE_SOON, OVERDUE, TAG_ADDED, PRIORITY_CHANGED, COMMENT_ADDED.
    pub trigger: Option<Value>,
    /// Conditions (all must hold): SECTION_IS {sectionId}, ASSIGNEE_IS {teammateId|null},
    /// HAS_TAG {tagId}, PRIORITY_IS {priorityId|null}, DUE_DATE_SET, DUE_DATE_UNSET.
    pub conditions: Option<Vec<Value>>,
    /// Actions: MOVE_TO_SECTION {sectionId}, MARK_COMPLETE, MARK_INCOMPLETE, ASSIGN {teammateId},
    /// UNASSIGN, SET_DUE_DATE {days|null}, SET_PRIORITY {priorityId|null}, ADD_TAG / REMOVE_TAG
    /// {tagId}, ADD_COLLABORATOR {teammateId}, ADD_COMMENT {text}, CREATE_SUBTASKS {names},
    /// ADD_TO_PROJECT {projectId, sectionId?}.
    pub actions: Option<Vec<Value>>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ToggleRuleParams {
    /// Rule id (from `list_rules`).
    pub rule_id: String,
    /// `true` to enable, `false` to disable.
    pub enabled: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct LogTimeParams {
    /// Task id.
    pub task_id: String,
    /// Duration like `1h 30m`, `45m`, `1.5h` or `1:30`.
    pub duration: String,
    /// Day worked, YYYY-MM-DD (default today, UTC).
    pub date: Option<String>,
    /// What was done.
    pub note: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct WorkloadParams {
    /// Workspace (needed when you belong to several).
    pub workspace_id: Option<String>,
    /// First day, YYYY-MM-DD (default: this week's Monday, UTC).
    pub from: Option<String>,
    /// Number of weeks (1-8, default 2).
    pub weeks: Option<u32>,
    /// Only tasks of these projects.
    pub project_ids: Option<Vec<String>>,
}

fn weekday(s: &str) -> Result<u8, String> {
    let t = s.trim().to_ascii_lowercase();
    if let Ok(n) = t.parse::<u8>()
        && n <= 6
    {
        return Ok(n);
    }
    let days = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"];
    days.iter()
        .position(|d| t.starts_with(d))
        .map(|i| i as u8)
        .ok_or_else(|| format!("unknown weekday `{s}` (use mon … sun)"))
}

/// The tool parameters as a `RepeatRule` JSON.
fn repeat_rule(p: &SetRepeatParams) -> Result<Value, String> {
    let f = p.frequency.trim().to_ascii_lowercase();
    let mut rule = json!({ "interval": p.interval.unwrap_or(1).max(1) });
    match f.as_str() {
        "daily" => rule["frequency"] = json!("DAILY"),
        "weekdays" => {
            rule["frequency"] = json!("WEEKLY");
            rule["weekdays"] = json!([0, 1, 2, 3, 4]);
            rule["preset"] = json!("WEEKDAYS");
        }
        "weekly" => {
            rule["frequency"] = json!("WEEKLY");
            if let Some(ds) = &p.weekdays {
                let ds: Result<Vec<u8>, String> = ds.iter().map(|d| weekday(d)).collect();
                rule["weekdays"] = json!(ds?);
            }
        }
        "monthly" | "yearly" => {
            rule["frequency"] = json!(if f == "monthly" { "MONTHLY" } else { "YEARLY" });
            match (p.nth, &p.nth_weekday, p.day_of_month) {
                (Some(n), Some(w), _) => {
                    rule["monthly"] =
                        json!({ "by": "NTH_WEEKDAY", "nth": n, "weekday": weekday(w)? })
                }
                (_, _, Some(d)) => rule["monthly"] = json!({ "by": "DAY_OF_MONTH", "day": d }),
                _ => {}
            }
            if let Some(m) = p.month {
                rule["month"] = json!(m);
            }
        }
        other => {
            return Err(format!(
                "unknown frequency `{other}` (daily, weekdays, weekly, monthly, yearly)"
            ));
        }
    }
    Ok(rule)
}

fn today() -> chrono::NaiveDate {
    chrono::Utc::now().date_naive()
}

#[tool_router(router = automation_tools, vis = "pub(crate)")]
impl PlanioMcp {
    /// Make a task repeat (daily, weekdays, weekly on chosen days, every N
    /// days/weeks, monthly by date or by "2nd Tuesday", yearly), optionally
    /// until a date or for N occurrences. The next occurrence copies the task
    /// and moves its dates.
    #[tool(annotations(title = "Set repeat", read_only_hint = false, destructive_hint = false))]
    async fn set_repeat(
        &self,
        Extension(c): Extension<Principal>,
        Parameters(p): Parameters<SetRepeatParams>,
    ) -> ToolResult {
        done(
            async {
                let ws = self.task_workspace(&c, &p.task_id).await?;
                let rule = repeat_rule(&p)?;
                let mode = match p.mode.as_deref().map(|m| m.trim().to_ascii_lowercase()) {
                    None => "ON_COMPLETE",
                    Some(m) if m == "on_complete" || m.is_empty() => "ON_COMPLETE",
                    Some(m) if m == "schedule" => "SCHEDULE",
                    Some(m) => return Err(format!("mode is on_complete or schedule, got `{m}`")),
                };
                let d = self
                    .gql(
                        &c,
                        "mutation($i: SetTaskRepeatInput!) { setTaskRepeat(input: $i) { taskId mode summary timeZone untilDate maxCount upcoming } }",
                        json!({ "i": {
                            "taskId": p.task_id, "workspaceId": ws, "mode": mode, "rule": rule,
                            "untilDate": p.until_date, "maxCount": p.count,
                            "copySubtasks": p.copy_subtasks.unwrap_or(true), "requestId": request_id(),
                        } }),
                    )
                    .await?;
                Ok(d["setTaskRepeat"].clone())
            }
            .await,
        )
    }

    /// Stop a task from repeating.
    #[tool(annotations(
        title = "Clear repeat",
        read_only_hint = false,
        destructive_hint = true
    ))]
    async fn clear_repeat(
        &self,
        Extension(c): Extension<Principal>,
        Parameters(p): Parameters<TaskIdParams>,
    ) -> ToolResult {
        done(
            async {
                let ws = self.task_workspace(&c, &p.task_id).await?;
                let d = self
                    .gql(
                        &c,
                        "mutation($i: ClearTaskRepeatInput!) { clearTaskRepeat(input: $i) }",
                        json!({ "i": { "taskId": p.task_id, "workspaceId": ws, "requestId": request_id() } }),
                    )
                    .await?;
                Ok(json!({ "taskId": p.task_id, "wasRepeating": d["clearTaskRepeat"] }))
            }
            .await,
        )
    }

    /// A project's rules (trigger, conditions, actions, enabled, run counts,
    /// last runs) and the ready-made templates.
    #[tool(annotations(title = "List rules", read_only_hint = true))]
    async fn list_rules(
        &self,
        Extension(c): Extension<Principal>,
        Parameters(p): Parameters<ProjectIdParams>,
    ) -> ToolResult {
        done(
            async {
                self.project(&c, &p.project_id).await?;
                let d = self
                    .gql(
                        &c,
                        "query($p: ID!) {
                           automationRules(projectId: $p) { id name enabled trigger conditions actions runCount errorCount lastRunAt }
                           automationRuleTemplates { key name description }
                         }",
                        json!({ "p": p.project_id }),
                    )
                    .await?;
                let mut rules = Vec::new();
                for r in d["automationRules"].as_array().cloned().unwrap_or_default() {
                    let runs = self
                        .gql(
                            &c,
                            "query($r: ID!) { automationRuleRuns(ruleId: $r, first: 5) { status event message changes taskId createdAt } }",
                            json!({ "r": s(&r, "id") }),
                        )
                        .await?;
                    let mut r = r.clone();
                    r["lastRuns"] = runs["automationRuleRuns"].clone();
                    rules.push(r);
                }
                Ok(json!({ "rules": rules, "templates": d["automationRuleTemplates"] }))
            }
            .await,
        )
    }

    /// Create a project rule ("when … (and …) then …"), from a template or
    /// from a trigger, conditions and actions.
    #[tool(annotations(
        title = "Create rule",
        read_only_hint = false,
        destructive_hint = false
    ))]
    async fn create_rule(
        &self,
        Extension(c): Extension<Principal>,
        Parameters(p): Parameters<CreateRuleParams>,
    ) -> ToolResult {
        done(
            async {
                self.project(&c, &p.project_id).await?;
                if let Some(t) = p.template.as_deref().filter(|t| !t.trim().is_empty()) {
                    let d = self
                        .gql(
                            &c,
                            "mutation($i: CreateAutomationRuleFromTemplateInput!) { createAutomationRuleFromTemplate(input: $i) { id name enabled trigger actions } }",
                            json!({ "i": { "projectId": p.project_id, "templateKey": t, "requestId": request_id() } }),
                        )
                        .await?;
                    return Ok(d["createAutomationRuleFromTemplate"].clone());
                }
                let name = p.name.ok_or("give the rule a name (or a template)")?;
                let trigger = p.trigger.ok_or("give a trigger (or a template)")?;
                let actions = p.actions.ok_or("give at least one action")?;
                let d = self
                    .gql(
                        &c,
                        "mutation($i: CreateAutomationRuleInput!) { createAutomationRule(input: $i) { id name enabled trigger conditions actions } }",
                        json!({ "i": { "projectId": p.project_id, "name": name, "trigger": trigger,
                                       "conditions": p.conditions.unwrap_or_default(), "actions": actions,
                                       "requestId": request_id() } }),
                    )
                    .await?;
                Ok(d["createAutomationRule"].clone())
            }
            .await,
        )
    }

    /// Enable or disable a rule.
    #[tool(annotations(
        title = "Toggle rule",
        read_only_hint = false,
        destructive_hint = false
    ))]
    async fn toggle_rule(
        &self,
        Extension(c): Extension<Principal>,
        Parameters(p): Parameters<ToggleRuleParams>,
    ) -> ToolResult {
        done(
            async {
                let d = self
                    .gql(
                        &c,
                        "mutation($i: SetAutomationRuleEnabledInput!) { setAutomationRuleEnabled(input: $i) { id name enabled } }",
                        json!({ "i": { "id": p.rule_id, "enabled": p.enabled, "requestId": request_id() } }),
                    )
                    .await?;
                Ok(d["setAutomationRuleEnabled"].clone())
            }
            .await,
        )
    }

    /// Start a timer on a task (your running timer, if any, stops first).
    #[tool(annotations(
        title = "Start timer",
        read_only_hint = false,
        destructive_hint = false
    ))]
    async fn start_timer(
        &self,
        Extension(c): Extension<Principal>,
        Parameters(p): Parameters<TaskIdParams>,
    ) -> ToolResult {
        done(
            async {
                let ws = self.task_workspace(&c, &p.task_id).await?;
                let d = self
                    .gql(
                        &c,
                        "mutation($i: StartTimerInput!) { startTimer(input: $i) { id taskId startedAt running } }",
                        json!({ "i": { "taskId": p.task_id, "workspaceId": ws, "requestId": request_id() } }),
                    )
                    .await?;
                Ok(d["startTimer"].clone())
            }
            .await,
        )
    }

    /// Stop your running timer and log the time.
    #[tool(annotations(title = "Stop timer", read_only_hint = false, destructive_hint = false))]
    async fn stop_timer(&self, Extension(c): Extension<Principal>) -> ToolResult {
        done(
            async {
                let d = self
                    .gql(
                        &c,
                        "mutation($i: StopTimerInput!) { stopTimer(input: $i) { id taskId durationSeconds entryDate } }",
                        json!({ "i": { "requestId": request_id() } }),
                    )
                    .await?;
                if d["stopTimer"].is_null() {
                    return Ok(json!({ "stopped": false, "message": "no timer was running" }));
                }
                let mut v = d["stopTimer"].clone();
                let secs = v["durationSeconds"].as_i64().unwrap_or(0);
                v["duration"] = json!(planio_core::models::automation::format_duration(secs));
                Ok(v)
            }
            .await,
        )
    }

    /// Log time on a task manually.
    #[tool(annotations(title = "Log time", read_only_hint = false, destructive_hint = false))]
    async fn log_time(
        &self,
        Extension(c): Extension<Principal>,
        Parameters(p): Parameters<LogTimeParams>,
    ) -> ToolResult {
        done(
            async {
                let ws = self.task_workspace(&c, &p.task_id).await?;
                let minutes = planio_core::models::automation::parse_duration_minutes(&p.duration)
                    .ok_or_else(|| format!("couldn't read the duration `{}` (e.g. 1h 30m)", p.duration))?;
                let date = p
                    .date
                    .filter(|d| !d.trim().is_empty())
                    .unwrap_or_else(|| today().format("%Y-%m-%d").to_string());
                let d = self
                    .gql(
                        &c,
                        "mutation($i: LogTimeInput!) { logTime(input: $i) { id taskId entryDate durationSeconds note } }",
                        json!({ "i": { "taskId": p.task_id, "workspaceId": ws, "date": date, "minutes": minutes,
                                       "note": p.note.unwrap_or_default(), "requestId": request_id() } }),
                    )
                    .await?;
                let totals = self
                    .gql(
                        &c,
                        "query($t: ID!) { taskTimeTotals(taskId: $t) { estimateMinutes trackedSeconds } }",
                        json!({ "t": p.task_id }),
                    )
                    .await?;
                Ok(json!({ "entry": d["logTime"], "taskTotals": totals["taskTimeTotals"] }))
            }
            .await,
        )
    }

    /// Who has how much work per week (assigned incomplete tasks from start /
    /// due dates) against their capacity, with overloaded weeks flagged.
    #[tool(annotations(title = "Workload summary", read_only_hint = true))]
    async fn workload_summary(
        &self,
        Extension(c): Extension<Principal>,
        Parameters(p): Parameters<WorkloadParams>,
    ) -> ToolResult {
        done(
            async {
                use chrono::Datelike;
                let ws = self.workspace(&c, p.workspace_id.as_deref()).await?;
                let from = match p.from.as_deref().filter(|f| !f.trim().is_empty()) {
                    Some(f) => chrono::NaiveDate::parse_from_str(f.trim(), "%Y-%m-%d")
                        .map_err(|_| format!("from must be YYYY-MM-DD, got `{f}`"))?,
                    None => {
                        let t = today();
                        t - chrono::Duration::days(t.weekday().num_days_from_monday() as i64)
                    }
                };
                let weeks = p.weeks.unwrap_or(2).clamp(1, 8) as i64;
                let to = from + chrono::Duration::days(weeks * 7 - 1);
                let d = self
                    .gql(
                        &c,
                        "query($w: ID!, $f: String!, $t: String!, $p: [ID!]!) {
                           workload(workspaceId: $w, from: $f, to: $t, projectIds: $p) {
                             people { teammateId name unit perWeek unscheduled }
                             weeks { teammateId weekStart tasks minutes overloaded }
                             tasks { taskId name assigneeId start due estimateMinutes }
                           } }",
                        json!({ "w": ws, "f": from.format("%Y-%m-%d").to_string(), "t": to.format("%Y-%m-%d").to_string(),
                                "p": p.project_ids.unwrap_or_default() }),
                    )
                    .await?;
                let w = &d["workload"];
                let people: Vec<Value> = w["people"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default()
                    .into_iter()
                    .map(|person| {
                        let id = s(&person, "teammateId");
                        let weeks: Vec<Value> = w["weeks"]
                            .as_array()
                            .map(|a| {
                                a.iter()
                                    .filter(|x| s(x, "teammateId") == id)
                                    .map(|x| json!({ "weekStart": x["weekStart"], "tasks": x["tasks"],
                                                     "hours": (x["minutes"].as_f64().unwrap_or(0.0) / 6.0).round() / 10.0,
                                                     "overloaded": x["overloaded"] }))
                                    .collect()
                            })
                            .unwrap_or_default();
                        let tasks: Vec<Value> = w["tasks"]
                            .as_array()
                            .map(|a| {
                                a.iter()
                                    .filter(|x| s(x, "assigneeId") == id)
                                    .map(|x| json!({ "id": x["taskId"], "name": x["name"], "start": x["start"], "due": x["due"] }))
                                    .collect()
                            })
                            .unwrap_or_default();
                        json!({
                            "teammateId": id, "name": person["name"],
                            "capacity": { "unit": person["unit"], "perWeek": person["perWeek"] },
                            "unscheduledTasks": person["unscheduled"], "weeks": weeks, "tasks": tasks,
                        })
                    })
                    .collect();
                Ok(json!({ "workspaceId": ws, "from": w["from"], "to": w["to"], "people": people }))
            }
            .await,
        )
    }
}
