//! GraphQL documents of the work-management area.

pub const REPEAT_FIELDS: &str = "id taskId mode rule summary timeZone anchorDate copySubtasks untilDate maxCount occurrences nextRunAt upcoming";

pub const TASK_REPEAT: &str = "query($t: ID!) { taskRepeat(taskId: $t) { id taskId mode rule summary timeZone anchorDate copySubtasks untilDate maxCount occurrences nextRunAt upcoming } }";
pub const REPEATING_TASK_IDS: &str = "query($w: ID!) { repeatingTaskIds(workspaceId: $w) }";
pub const REPEAT_PREVIEW: &str = "query($rule: Any!, $from: String!, $untilDate: String, $maxCount: Int) { repeatPreview(rule: $rule, from: $from, untilDate: $untilDate, maxCount: $maxCount, count: 4) }";
pub const SET_TASK_REPEAT: &str = "mutation($i: SetTaskRepeatInput!) { setTaskRepeat(input: $i) { id taskId mode rule summary timeZone anchorDate copySubtasks untilDate maxCount occurrences nextRunAt upcoming } }";
pub const CLEAR_TASK_REPEAT: &str =
    "mutation($i: ClearTaskRepeatInput!) { clearTaskRepeat(input: $i) }";
pub const TASK_REPEAT_CHANGED: &str = "subscription($workspaceId: ID!, $requestId: String!) { taskRepeatChanged(workspaceId: $workspaceId, requestId: $requestId) { taskId repeat { id taskId summary } } }";

pub const MY_TIME_ZONE: &str = "query { myPreferences { timeZone } }";
pub const SET_TIME_ZONE: &str =
    "mutation($i: UpdateMyPreferencesInput!) { updateMyPreferences(input: $i) { timeZone } }";

pub const RULE_FIELDS_QUERY: &str = "query($p: ID!) { automationRules(projectId: $p) { id projectId name enabled trigger conditions actions createdBy runCount errorCount lastRunAt position } automationRuleTemplates { key name description needsSections } }";
pub const RULE_OPTIONS: &str = "query($p: ID!, $w: ID!) {
  projectTaskSections(where: { projectID: $p }, first: 200) { edges { node { id name position } } }
  tags(where: { workspaceID: $w }, first: 500) { edges { node { id name } } }
  taskPriorities { edges { node { id name priorityType } } }
}";
pub const RULE_RUNS: &str = "query($r: ID!) { automationRuleRuns(ruleId: $r, first: 20) { id status event message changes taskId depth createdAt } }";
pub const CREATE_RULE: &str = "mutation($i: CreateAutomationRuleInput!) { createAutomationRule(input: $i) { id projectId name enabled trigger conditions actions createdBy runCount errorCount lastRunAt position } }";
pub const UPDATE_RULE: &str = "mutation($i: UpdateAutomationRuleInput!) { updateAutomationRule(input: $i) { id projectId name enabled trigger conditions actions createdBy runCount errorCount lastRunAt position } }";
pub const SET_RULE_ENABLED: &str = "mutation($i: SetAutomationRuleEnabledInput!) { setAutomationRuleEnabled(input: $i) { id projectId name enabled trigger conditions actions createdBy runCount errorCount lastRunAt position } }";
pub const DELETE_RULE: &str =
    "mutation($i: DeleteAutomationRuleInput!) { deleteAutomationRule(input: $i) { id } }";
pub const RULE_FROM_TEMPLATE: &str = "mutation($i: CreateAutomationRuleFromTemplateInput!) { createAutomationRuleFromTemplate(input: $i) { id projectId name enabled trigger conditions actions createdBy runCount errorCount lastRunAt position } }";
pub const RULES_CHANGED: &str = "subscription($projectId: ID!, $requestId: String!) { automationRulesChanged(projectId: $projectId, requestId: $requestId) { projectId ruleId rule { id projectId name enabled trigger conditions actions createdBy runCount errorCount lastRunAt position } } }";
pub const RULE_RAN: &str = "subscription($projectId: ID!, $requestId: String!) { automationRuleRan(projectId: $projectId, requestId: $requestId) { projectId ruleName run { id ruleId status event message changes taskId depth createdAt } } }";

pub const TASK_RULE_ACTIVITY: &str = "query($t: ID!) { taskRuleActivity(taskId: $t) { id ruleId ruleName changes createdAt } ruleCommentAttributions(taskId: $t) { taskFeedId ruleName } }";

pub const TIME_ENTRY_FIELDS: &str =
    "id taskId teammateId entryDate durationSeconds startedAt running note createdAt";
pub const TASK_TIME: &str = "query($t: ID!) { taskTimeEntries(taskId: $t) { id taskId teammateId entryDate durationSeconds startedAt running note createdAt } taskTimeTotals(taskId: $t) { taskId estimateMinutes trackedSeconds runningCount } }";
pub const WORKSPACE_TIME_TOTALS: &str = "query($w: ID!) { workspaceTimeTotals(workspaceId: $w) { taskId estimateMinutes trackedSeconds runningCount } }";
pub const MY_RUNNING_TIMER: &str = "query { myRunningTimer { taskName entry { id taskId teammateId entryDate durationSeconds startedAt running note createdAt } } }";
pub const MY_TIME_TOTALS: &str = "query($w: ID!) { myTimeTotals(workspaceId: $w) { estimateMinutes trackedSeconds weekSeconds } }";
pub const SET_ESTIMATE: &str = "mutation($i: SetTaskEstimateInput!) { setTaskEstimate(input: $i) { taskId estimateMinutes trackedSeconds runningCount } }";
pub const START_TIMER: &str = "mutation($i: StartTimerInput!) { startTimer(input: $i) { id taskId teammateId entryDate durationSeconds startedAt running note createdAt } }";
pub const STOP_TIMER: &str = "mutation($i: StopTimerInput!) { stopTimer(input: $i) { id taskId teammateId entryDate durationSeconds startedAt running note createdAt } }";
pub const LOG_TIME: &str = "mutation($i: LogTimeInput!) { logTime(input: $i) { id taskId teammateId entryDate durationSeconds startedAt running note createdAt } }";
pub const DELETE_TIME_ENTRY: &str =
    "mutation($i: DeleteTimeEntryInput!) { deleteTimeEntry(input: $i) { id } }";
pub const TIME_CHANGED: &str = "subscription($workspaceId: ID!, $requestId: String!) { timeTrackingChanged(workspaceId: $workspaceId, requestId: $requestId) { taskId totals { taskId estimateMinutes trackedSeconds runningCount } } }";
pub const MY_TIMER_CHANGED: &str = "subscription($requestId: String!) { myTimerChanged(requestId: $requestId) { running { taskName entry { id taskId teammateId entryDate durationSeconds startedAt running note createdAt } } } }";
pub const TIME_REPORT: &str = "query($p: ID!, $from: String!, $to: String!) { projectTimeReport(projectId: $p, from: $from, to: $to) { teammateId teammateName weekStart seconds entries } }";
pub const TIME_REPORT_CSV: &str = "query($p: ID!, $from: String!, $to: String!) { projectTimeReportCsv(projectId: $p, from: $from, to: $to) }";

pub const WORKLOAD: &str = "query($w: ID!, $from: String!, $to: String!, $p: [ID!]!, $t: [ID!]!) {
  workload(workspaceId: $w, from: $from, to: $to, projectIds: $p, teammateIds: $t) {
    from to
    people { teammateId name image unit perWeek unscheduled }
    tasks { taskId name assigneeId start due estimateMinutes projectIds }
    days { teammateId date tasks minutes }
    weeks { teammateId weekStart tasks minutes overloaded }
  }
}";
pub const SET_CAPACITY: &str = "mutation($i: SetWorkloadCapacityInput!) { setWorkloadCapacity(input: $i) { teammateId unit perWeek } }";
pub const RESCHEDULE: &str = "mutation($i: RescheduleWorkloadTaskInput!) { rescheduleWorkloadTask(input: $i) { id assigneeId dueDate startDate } }";
pub const CAPACITY_CHANGED: &str = "subscription($workspaceId: ID!, $requestId: String!) { workloadCapacityChanged(workspaceId: $workspaceId, requestId: $requestId) { teammateId unit perWeek } }";
/// Task changes that move work around (re-read the workload grid).
pub const WORKLOAD_TASK_UPDATED: &str = "subscription($workspaceId: ID!, $requestId: String!) { taskUpdated(workspaceId: $workspaceId, requestId: $requestId) { id } }";
