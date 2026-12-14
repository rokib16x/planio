//! Planning GraphQL documents (see `crates/api/src/domains/planning`).

macro_rules! timeline_task_fields {
    () => {
        "id projectTaskId projectTaskSectionId name startDate dueDate completed assigneeId taskKind position"
    };
}

macro_rules! status_update_fields {
    () => {
        "id projectId authorId status title note createdAt"
    };
}

/// Sections, tasks, dependencies and the latest status of a project.
pub const PROJECT_TIMELINE: &str = concat!(
    "query ProjectTimeline($projectId: ID!) { projectTimeline(projectId: $projectId) {
  projectId
  sections { id name position }
  tasks { ",
    timeline_task_fields!(),
    " }
  dependencies { id taskId dependsOnTaskId createdBy createdAt }
  statusUpdate { ",
    status_update_fields!(),
    " }
} }"
);

pub const PROJECT_DASHBOARD: &str = "query ProjectDashboard($projectId: ID!, $today: String) {
  projectDashboard(projectId: $projectId, today: $today) {
    projectId today total completed incomplete overdue milestones
    bySection { key label incomplete completed }
    byAssignee { key label incomplete completed }
    burnup { date total completed }
    upcoming { id name dueDate assigneeId }
  }
}";

pub const PROJECT_STATUS_UPDATES: &str = concat!(
    "query ProjectStatusUpdates($projectId: ID!) { projectStatusUpdates(projectId: $projectId) { ",
    status_update_fields!(),
    " } }"
);

pub const CREATE_PROJECT_STATUS_UPDATE: &str = concat!(
    "mutation CreateProjectStatusUpdate($input: CreateProjectStatusUpdateInput!) { createProjectStatusUpdate(input: $input) { ",
    status_update_fields!(),
    " } }"
);

pub const DELETE_PROJECT_STATUS_UPDATE: &str = "mutation DeleteProjectStatusUpdate($input: DeleteProjectStatusUpdateInput!) { deleteProjectStatusUpdate(input: $input) { id } }";

pub const PROJECT_KEY_RESOURCES: &str =
    "query ProjectKeyResources($projectId: ID!) { projectKeyResources(projectId: $projectId) {
  projectId brief briefUpdatedBy briefUpdatedAt links { id projectId title url createdBy createdAt }
} }";

pub const SET_PROJECT_BRIEF: &str = "mutation SetProjectBrief($input: SetProjectBriefInput!) { setProjectBrief(input: $input) { brief } }";
pub const CREATE_PROJECT_LINK: &str = "mutation CreateProjectLink($input: CreateProjectLinkInput!) { createProjectLink(input: $input) { id projectId title url createdBy createdAt } }";
pub const DELETE_PROJECT_LINK: &str = "mutation DeleteProjectLink($input: DeleteProjectLinkInput!) { deleteProjectLink(input: $input) { id } }";

pub const SET_TASK_DATES: &str = "mutation SetTaskDates($input: SetTaskDatesInput!) { setTaskDates(input: $input) { id startDate dueDate } }";
pub const SET_TASK_KIND: &str = "mutation SetTaskKind($input: SetTaskKindInput!) { setTaskKind(input: $input) { id taskKind startDate dueDate } }";

pub const CREATE_TIMELINE_TASK: &str = concat!(
    "mutation CreateTimelineTask($input: CreateTimelineTaskInput!) { createTimelineTask(input: $input) { ",
    timeline_task_fields!(),
    " } }"
);

pub const CREATE_TASK_DEPENDENCY: &str = "mutation CreateTaskDependency($input: CreateTaskDependencyInput!) { createTaskDependency(input: $input) { id taskId dependsOnTaskId createdBy createdAt } }";
pub const DELETE_TASK_DEPENDENCY: &str = "mutation DeleteTaskDependency($input: DeleteTaskDependencyInput!) { deleteTaskDependency(input: $input) { id } }";
pub const TASK_DEPENDENCIES: &str =
    "query TaskDependencies($taskId: ID!) { taskDependencies(taskId: $taskId) {
  taskId
  blockedBy { dependencyId id name completed dueDate }
  blocking { dependencyId id name completed dueDate }
} }";

pub const DUPLICATE_TASK: &str = "mutation DuplicateTask($input: DuplicateTaskInput!) { duplicateTask(input: $input) { id name } }";
pub const CREATE_FOLLOW_UP_TASK: &str = "mutation CreateFollowUpTask($input: CreateFollowUpTaskInput!) { createFollowUpTask(input: $input) { id name } }";
pub const MAKE_SUBTASK: &str = "mutation MakeSubtask($input: MakeSubtaskInput!) { makeSubtask(input: $input) { id taskParentId } }";
pub const CONVERT_TASK_TO_PROJECT: &str = "mutation ConvertTaskToProject($input: ConvertTaskToProjectInput!) { convertTaskToProject(input: $input) { id name } }";
pub const MERGE_TASKS: &str =
    "mutation MergeTasks($input: MergeTasksInput!) { mergeTasks(input: $input) { id name } }";
pub const TASK_PRINT: &str = "query TaskPrint($taskId: ID!) { taskPrint(taskId: $taskId) {
  id name completed taskKind description assigneeName startDate dueDate createdAt projectNames tagNames
  subtasks { id name completed dueDate assigneeName }
  comments { authorName createdAt text }
} }";

/// Project fields the planning views read (on top of the shell's project).
pub const PROJECT_BY_ID: &str = "query PlanningProject($id: ID!) { project(where: { id: $id }) {
  id name description descriptionTitle dueDate isPrivate archivedAt createdAt projectBaseColorId projectIconId
  projectTeammates { id teammateId isOwner role teammate { id name email image } }
} }";

pub const ARCHIVE_PROJECT: &str = "mutation ArchiveProject($input: ProjectActionInput!) { archiveProject(input: $input) { id archivedAt } }";
pub const UNARCHIVE_PROJECT: &str = "mutation UnarchiveProject($input: ProjectActionInput!) { unarchiveProject(input: $input) { id archivedAt } }";
pub const DELETE_PROJECT: &str = "mutation DeleteProject($input: ProjectActionInput!) { deleteProject(input: $input) { id deletedAt purgeAt } }";
pub const UNDELETE_PROJECT: &str = "mutation UndeleteProject($input: ProjectActionInput!) { undeleteProject(input: $input) { id } }";
pub const SET_PROJECT_PRIVACY: &str = "mutation SetProjectPrivacy($input: SetProjectPrivacyInput!) { setProjectPrivacy(input: $input) { id isPrivate projectTeammates { id isOwner role projectId teammateId teammate { id name image email createdAt updatedAt } createdAt updatedAt } } }";
pub const DELETE_PROJECT_TEAMMATE: &str = "mutation DeleteProjectTeammate($input: DeleteProjectTeammateInput!) { deleteProjectTeammate(input: $input) { id } }";
pub const DUPLICATE_PROJECT: &str = "mutation DuplicateProject($input: DuplicateProjectInput!) { duplicateProject(input: $input) { id name } }";
pub const EXPORT_PROJECT: &str = "query ExportProject($projectId: ID!, $format: ProjectExportFormat!) { exportProject(projectId: $projectId, format: $format) { filename mimeType content } }";
pub const IMPORT_PROJECT_CSV: &str = "mutation ImportProjectCsv($input: ImportProjectCsvInput!) { importProjectCsv(input: $input) { tasksCreated sectionsCreated } }";
pub const PROJECT_CALENDAR_FEED: &str = "query ProjectCalendarFeed($projectId: ID!) { projectCalendarFeed(projectId: $projectId) { id path createdAt } }";
pub const REGENERATE_PROJECT_CALENDAR_FEED: &str = "mutation RegenerateProjectCalendarFeed($input: ProjectCalendarFeedInput!) { regenerateProjectCalendarFeed(input: $input) { id path createdAt } }";
pub const REVOKE_PROJECT_CALENDAR_FEED: &str = "mutation RevokeProjectCalendarFeed($input: ProjectCalendarFeedInput!) { revokeProjectCalendarFeed(input: $input) }";
pub const ARCHIVED_PROJECTS: &str = "query ArchivedProjects($workspaceId: ID!) { archivedProjects(workspaceId: $workspaceId) { id name archivedAt isPrivate projectBaseColorId projectIconId } }";
pub const TRASHED_PROJECTS: &str = "query TrashedProjects($workspaceId: ID!) { trashedProjects(workspaceId: $workspaceId) { id name isPrivate deletedAt purgeAt projectBaseColorId projectIconId } }";

/// "Something in this project changed" (any tab, any user but this one).
pub const PROJECT_CHANGED: &str = "subscription ProjectChanged($projectId: ID!, $requestId: String!) { projectChanged(projectId: $projectId, requestId: $requestId) { projectId topic } }";
/// A project's visibility may have changed (trash, privacy, archive, members).
pub const PROJECT_ACCESS_CHANGED: &str = "subscription ProjectAccessChanged($workspaceId: ID!, $requestId: String!) { projectAccessChanged(workspaceId: $workspaceId, requestId: $requestId) { targetProjectId change } }";

/// A project with the shell's `ProjectFragment` fields (`state::global::Project`).
pub const PROJECT_FULL: &str = "query ProjectFull($id: ID!) { project(where: { id: $id }) {
  id name projectBaseColorId projectLightColorId projectIconId description descriptionTitle
  projectTeammates { id isOwner role projectId teammateId teammate { id name image email createdAt updatedAt } createdAt updatedAt }
  dueDate isPrivate archivedAt isTemplate defaultView createdBy createdAt updatedAt
} }";

pub const SET_PROJECT_TEMPLATE: &str = "mutation SetProjectTemplate($input: SetProjectTemplateInput!) { setProjectTemplate(input: $input) { id isTemplate } }";
pub const SET_PROJECT_DEFAULT_VIEW: &str = "mutation SetProjectDefaultView($input: SetProjectDefaultViewInput!) { setProjectDefaultView(input: $input) { id defaultView } }";

// My Tasks actions (the `/my_tasks` title menu).
pub const EXPORT_MY_TASKS: &str = "query ExportMyTasks($workspaceId: ID!, $format: ProjectExportFormat!) { exportMyTasks(workspaceId: $workspaceId, format: $format) { filename mimeType content } }";
pub const IMPORT_MY_TASKS_CSV: &str = "mutation ImportMyTasksCsv($input: ImportMyTasksCsvInput!) { importMyTasksCsv(input: $input) { tasksCreated taskIds } }";
pub const MY_TASKS_CALENDAR_FEED: &str = "query MyTasksCalendarFeed($workspaceId: ID!) { myTasksCalendarFeed(workspaceId: $workspaceId) { id path createdAt } }";
pub const REGENERATE_MY_TASKS_CALENDAR_FEED: &str = "mutation RegenerateMyTasksCalendarFeed($input: MyTasksCalendarFeedInput!) { regenerateMyTasksCalendarFeed(input: $input) { id path createdAt } }";
pub const REVOKE_MY_TASKS_CALENDAR_FEED: &str = "mutation RevokeMyTasksCalendarFeed($input: MyTasksCalendarFeedInput!) { revokeMyTasksCalendarFeed(input: $input) }";
